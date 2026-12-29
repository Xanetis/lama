// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! Playlist files (SPEC section 7): `.m3u8` written in UTF-8, `.m3u` and
//! `.m3u8` of other players read. No UI here; see `ui::playlists`.

use std::collections::BTreeMap;
use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use crate::audio::is_address;
use crate::persist::write_atomic;
use crate::queue::Entry;

/// No real playlist is this long; something else with the wrong name is.
const MAX_BYTES: u64 = 64 * 1024 * 1024;

pub fn is_playlist(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("m3u8") || e.eq_ignore_ascii_case("m3u"))
}

/// Whether a file can be opened as a playlist. `.pls` (radio stations offer
/// those) is only read: Lama writes `.m3u8`.
pub fn is_readable(path: &Path) -> bool {
    is_playlist(path) || is_pls(path)
}

fn is_pls(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pls"))
}

/// What a playlist is called in menus and messages.
pub fn name(path: &Path) -> String {
    path.file_stem()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

#[derive(Debug, Default)]
pub struct Loaded {
    pub entries: Vec<Entry>,
    /// Network addresses left out: not of a kind Lama plays (mms, rtsp…).
    pub skipped_urls: usize,
}

// --- Writing --------------------------------------------------------------------

/// `#EXTM3U` with `#EXTINF:<seconds>,<display title>` per entry, plus
/// `#EXTART:<artist>` (understood by some players, ignored by the rest) so
/// the title and artist come back separately.
///
/// Files under `folder` get paths relative to it: a playlist kept with its
/// music can then be moved together with it.
pub fn format(entries: &[Entry], folder: Option<&Path>) -> String {
    format!("#EXTM3U\n{}", format_entries(entries, folder))
}

fn format_entries(entries: &[Entry], folder: Option<&Path>) -> String {
    let mut out = String::new();
    for e in entries {
        // Whole seconds as the lists show them, so they look the same after
        // a restart.
        let secs = e.duration.map_or(-1, |d| d.as_secs() as i64);
        let title = e.title.clone().unwrap_or_else(|| e.fallback_title());
        let shown = match &e.artist {
            Some(a) => format!("{a} - {title}"),
            None => title,
        };
        out.push_str(&format!("#EXTINF:{secs},{}\n", one_line(&shown)));
        if let Some(a) = &e.artist {
            out.push_str(&format!("#EXTART:{}\n", one_line(a)));
        }
        match folder.and_then(|f| e.path.strip_prefix(f).ok()) {
            Some(relative) => {
                let relative = relative.to_string_lossy();
                // "#1 hit.mp3" would be read as a comment.
                if relative.starts_with(|c: char| c == '#' || c.is_whitespace()) {
                    out.push_str(".\\");
                }
                out.push_str(&relative);
            }
            None => out.push_str(&e.path.to_string_lossy()),
        }
        out.push('\n');
    }
    out
}

fn one_line(s: &str) -> String {
    s.replace(['\r', '\n'], " ")
}

/// Writes a whole playlist, replacing the file if there is one.
pub fn save(path: &Path, entries: &[Entry]) -> Result<()> {
    write_atomic(path, format(entries, path.parent()).as_bytes())
}

/// Adds entries at the end of a playlist and leaves the rest of the file as
/// it is (other players' notes included). A missing file is made only when
/// `create` is set.
pub fn append(path: &Path, entries: &[Entry], create: bool) -> Result<()> {
    // Two quick additions must not both start from the same old content.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());

    let mut text = match read_bytes(path) {
        Ok(bytes) => {
            String::from_utf8(bytes).map_err(|_| Error::new(ErrorKind::InvalidData, "not UTF-8"))?
        }
        Err(e) if e.kind() == ErrorKind::NotFound && create => String::new(),
        Err(e) => return Err(e),
    };
    if text.trim_start_matches('\u{feff}').trim().is_empty() {
        return save(path, entries);
    }
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&format_entries(entries, path.parent()));
    write_atomic(path, text.as_bytes())
}

// --- Reading --------------------------------------------------------------------

pub fn load(path: &Path) -> Result<Loaded> {
    let text = decode(read_bytes(path)?);
    let folder = path.parent().unwrap_or(Path::new(""));
    Ok(if is_pls(path) {
        parse_pls(&text, folder)
    } else {
        parse(&text, folder)
    })
}

/// The address in an internet shortcut (`.url`), which is what a link
/// becomes on the desktop.
pub fn shortcut(path: &Path) -> Option<PathBuf> {
    if !path.extension()?.eq_ignore_ascii_case("url") {
        return None;
    }
    let text = decode(read_bytes(path).ok()?);
    let (_, url) = settings(&text).find(|(key, _)| key.eq_ignore_ascii_case("url"))?;
    Some(PathBuf::from(url)).filter(|p| is_address(p))
}

/// The `key=value` lines of an ini file.
fn settings(text: &str) -> impl Iterator<Item = (&str, &str)> {
    let lines = text.lines().filter_map(|l| l.split_once('='));
    lines.map(|(k, v)| (k.trim().trim_start_matches('\u{feff}'), v.trim()))
}

/// Reads a `.pls`: `File1=`, `Title1=`, `Length1=` and so on.
pub fn parse_pls(text: &str, base_dir: &Path) -> Loaded {
    let mut items: BTreeMap<u32, [&str; 3]> = BTreeMap::new();
    for (key, value) in settings(text) {
        let key = key.to_ascii_lowercase();
        for (i, name) in ["file", "title", "length"].iter().enumerate() {
            if let Some(n) = key.strip_prefix(name).and_then(|n| n.parse().ok()) {
                items.entry(n).or_default()[i] = value;
            }
        }
    }
    // The rest is the same as in the other format.
    let mut m3u = String::new();
    for [file, title, length] in items.into_values() {
        if !file.is_empty() {
            m3u.push_str(&format!("#EXTINF:{length},{title}\n{file}\n"));
        }
    }
    parse(&m3u, base_dir)
}

/// What came from an address that may be a playlist.
#[derive(Debug, PartialEq, Eq)]
pub enum Fetched {
    /// Addresses to play. Stations list several for the same music, in case
    /// one does not work.
    List(Vec<String>),
    /// HLS: looks like a playlist, but its address is the stream.
    Stream,
    /// Not text: maybe the music itself.
    Sound,
    /// A web page or anything else.
    Other,
}

/// Looks into the text found at `address`.
pub fn fetched(bytes: Vec<u8>, address: &str) -> Fetched {
    if bytes.contains(&0) {
        return Fetched::Sound;
    }
    let text = decode(bytes);
    if text.contains("#EXT-X-") {
        return Fetched::Stream;
    }
    let start = text.trim_start_matches('\u{feff}').trim_start();
    if start.starts_with('<') {
        return Fetched::Other;
    }
    let pls = start
        .get(..10)
        .is_some_and(|s| s.eq_ignore_ascii_case("[playlist]"));
    let lines: Vec<String> = if pls {
        let list = parse_pls(&text, Path::new("")).entries;
        let paths = list.into_iter().map(|e| e.path);
        paths.map(|p| p.to_string_lossy().into_owned()).collect()
    } else {
        let lines = text.lines().map(str::trim);
        lines
            .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.contains('\\'))
            .map(|l| resolve(address, l))
            .collect()
    };
    let list: Vec<String> = lines
        .into_iter()
        .filter(|l| is_address(Path::new(l)) && !l.contains(char::is_whitespace))
        .collect();
    if list.is_empty() {
        Fetched::Other
    } else {
        Fetched::List(list)
    }
}

/// A link as it stands in what was read from `base`.
fn resolve(base: &str, link: &str) -> String {
    let Some((scheme, rest)) = base.split_once("://") else {
        return link.to_owned();
    };
    if link.contains("://") {
        return link.to_owned();
    }
    if link.starts_with("//") {
        return format!("{scheme}:{link}");
    }
    let rest = &rest[..rest.find(['?', '#']).unwrap_or(rest.len())];
    let host = &rest[..rest.find('/').unwrap_or(rest.len())];
    if link.starts_with('/') {
        return format!("{scheme}://{host}{link}");
    }
    let folder = rest.rfind('/').map_or(host, |i| &rest[..i]);
    format!("{scheme}://{folder}/{link}")
}

/// The addresses in typed, pasted or dropped text, one in a line.
pub fn addresses(text: &str) -> Vec<PathBuf> {
    let lines = text.lines().map(str::trim);
    lines
        .filter(|l| !l.contains(char::is_whitespace))
        .map(PathBuf::from)
        .filter(|p| is_address(p))
        .collect()
}

/// An address as people type it: "radio.pl:8000/live" will do.
pub fn typed_address(text: &str) -> Option<PathBuf> {
    let text = text.trim();
    if let Some(a) = addresses(text).into_iter().next() {
        return Some(a);
    }
    let host = text.split(['/', ':', '?']).next().unwrap_or("");
    let plain = !text.contains("://")
        && !text.contains(char::is_whitespace)
        && !text.contains('\\')
        && host.contains('.')
        && !host.starts_with('.')
        && !host.ends_with('.');
    plain
        .then(|| format!("http://{text}").into())
        .filter(|p: &PathBuf| is_address(p))
}

fn read_bytes(path: &Path) -> Result<Vec<u8>> {
    if std::fs::metadata(path)?.len() > MAX_BYTES {
        return Err(Error::new(ErrorKind::FileTooLarge, "not a playlist"));
    }
    std::fs::read(path)
}

/// UTF-8, or else (old `.m3u`) the system's own 8-bit encoding.
fn decode(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|e| {
        #[cfg(windows)]
        return crate::win32::decode_ansi(e.as_bytes());
        #[cfg(not(windows))]
        String::from_utf8_lossy(e.as_bytes()).into_owned()
    })
}

/// Reads an `.m3u8` / `.m3u`. Relative paths are relative to `base_dir`
/// (the playlist's folder). Unknown `#` lines are ignored.
pub fn parse(text: &str, base_dir: &Path) -> Loaded {
    let mut out = Loaded::default();
    let mut info: Option<(Option<Duration>, String)> = None;
    let mut artist: Option<String> = None;
    for line in text.lines() {
        let line = line.trim_start_matches('\u{feff}').trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXTINF:") {
            let (secs, title) = rest.split_once(',').unwrap_or((rest, ""));
            // Some write attributes after the length: `123 logo="…",Title`.
            let duration = secs
                .split_whitespace()
                .next()
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|s| *s > 0.0)
                .and_then(|s| Duration::try_from_secs_f64(s).ok());
            info = Some((duration, title.trim().to_owned()));
            continue;
        }
        if let Some(a) = line.strip_prefix("#EXTART:") {
            artist = Some(a.trim().to_owned()).filter(|a| !a.is_empty());
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        let info = info.take();
        let artist = artist.take();
        let path = match address(line) {
            Address::Play(p) => p,
            Address::Other => {
                out.skipped_urls += 1;
                continue;
            }
        };
        let path = if is_address(&path) {
            path
        } else if path.is_relative() {
            let joined = base_dir.join(path);
            // Without "..", so the same file always has the same path.
            std::path::absolute(&joined).unwrap_or(joined)
        } else {
            path
        };
        let mut e = Entry::new(path);
        if let Some((duration, shown)) = info {
            e.duration = duration;
            let title = match &artist {
                Some(a) => shown
                    .strip_prefix(&format!("{a} - "))
                    .map(str::to_owned)
                    .unwrap_or(shown),
                None => shown,
            };
            if !title.is_empty() && title != e.fallback_title() {
                e.title = Some(title);
            }
            e.artist = artist;
        }
        out.entries.push(e);
    }
    out
}

enum Address {
    /// A file, or an address on the web.
    Play(PathBuf),
    Other,
}

/// A path, a `file://` address (VLC writes those) or a network address.
fn address(line: &str) -> Address {
    let Some((scheme, rest)) = line.split_once("://") else {
        return Address::Play(line.into());
    };
    if !scheme.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Address::Play(line.into());
    }
    if !scheme.eq_ignore_ascii_case("file") {
        let web = is_address(Path::new(line));
        return if web {
            Address::Play(line.into())
        } else {
            Address::Other
        };
    }
    let rest = percent_decode(rest);
    let rest = rest.strip_prefix("localhost").unwrap_or(&rest);
    Address::Play(match rest.strip_prefix('/') {
        // file:///D:/a.mp3
        Some(p) => p.replace('/', "\\").into(),
        // file://server/share/a.mp3
        None => format!("\\\\{}", rest.replace('/', "\\")).into(),
    })
}

pub fn percent_decode(s: &str) -> String {
    let hex = |b: Option<&u8>| b.and_then(|&b| (b as char).to_digit(16));
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let (Some(a), Some(b)) = (hex(bytes.get(i + 1)), hex(bytes.get(i + 2)))
        {
            out.push((a * 16 + b) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, title: Option<&str>, artist: Option<&str>, secs: Option<u64>) -> Entry {
        let mut e = Entry::new(path);
        e.title = title.map(str::to_owned);
        e.artist = artist.map(str::to_owned);
        e.duration = secs.map(Duration::from_secs);
        e
    }

    fn paths(l: &Loaded) -> Vec<String> {
        let p = |e: &Entry| e.path.to_string_lossy().into_owned();
        l.entries.iter().map(p).collect()
    }

    /// A folder of its own for one test, removed at the end.
    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let d = std::env::temp_dir().join(format!("lama-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&d).unwrap();
            Self(d)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    #[test]
    fn round_trip_keeps_paths_titles_artists_durations() {
        let entries = vec![
            entry(
                r"D:\inna muzyka\Utwór\ゼロから全開 - test.mp3",
                Some("ゼロから全開 (test)"),
                Some("Xan & Claude"),
                Some(202),
            ),
            entry(r"D:\muzyka\bez tagów.wav", None, None, Some(95)),
            entry(r"D:\muzyka\nieznana długość.aac", None, None, None),
            entry(
                r"D:\muzyka\tytuł - z myślnikiem.flac",
                Some("A - B"),
                Some("A"),
                Some(60),
            ),
            entry(r"D:\muzyka\#1 hit.mp3", None, None, Some(5)),
        ];
        for folder in [None, Some(Path::new(r"D:\muzyka")), Some(Path::new(r"D:\"))] {
            let text = format(&entries, folder);
            assert!(text.starts_with("#EXTM3U\n"));
            let back = parse(&text, folder.unwrap_or(Path::new(r"C:\"))).entries;
            assert_eq!(back, entries, "{folder:?}");
        }
        // Next to the playlist: relative; elsewhere: the full path.
        let text = format(&entries, Some(Path::new(r"D:\muzyka")));
        assert!(text.contains("\nbez tagów.wav\n"));
        assert!(text.contains("\n.\\#1 hit.mp3\n"));
        assert!(text.contains("\nD:\\inna muzyka\\"));
    }

    #[test]
    fn playlists_of_other_players() {
        let text = "\u{feff}#EXTM3U\r\n#EXTINF:123,Artist - Song\r\nsongs/a.mp3\r\n\r\n\
                    # comment\r\nb.flac\r\n..\\c.mp3\r\n\\Music\\d.mp3\r\n";
        let back = parse(text, Path::new(r"D:\lists\mine"));
        assert_eq!(
            paths(&back),
            [
                r"D:\lists\mine\songs\a.mp3",
                r"D:\lists\mine\b.flac",
                r"D:\lists\c.mp3",
                r"D:\Music\d.mp3",
            ]
        );
        assert_eq!(back.entries[0].duration, Some(Duration::from_secs(123)));
        // Without #EXTART the whole text is the title.
        assert_eq!(back.entries[0].title.as_deref(), Some("Artist - Song"));
        assert_eq!(back.entries[1].title, None);
    }

    #[test]
    fn pls_files() {
        let text = "[playlist]\nNumberOfEntries=3\nFile2=http://b.pl/2\nTitle2=Żółw = 2\n\
                    Length2=-1\nfile1=http://a.pl/1\nTitle1=Jeden\nLength1=-1\n\
                    File10=muzyka\\c.mp3\nLength10=12\nTitle11=bez pliku\nVersion=2\n";
        let back = parse_pls(text, Path::new(r"D:\"));
        assert_eq!(
            paths(&back),
            ["http://a.pl/1", "http://b.pl/2", r"D:\muzyka\c.mp3"]
        );
        assert_eq!(back.entries[1].title.as_deref(), Some("Żółw = 2"));
        assert_eq!(back.entries[2].duration, Some(Duration::from_secs(12)));
    }

    #[test]
    fn what_an_address_may_give() {
        let at = "https://a.pl/x/list.m3u?key=1/2";
        let get = |text: &str| fetched(text.as_bytes().to_vec(), at);
        let list = |l: &[&str]| Fetched::List(l.iter().map(|&s| s.to_owned()).collect());
        assert_eq!(
            get("#EXTM3U\r\n#EXTINF:-1,A\r\nhttp://b.pl/1\r\nlive.mp3\r\n/top\r\n//c.pl/d\r\n"),
            list(&[
                "http://b.pl/1",
                "https://a.pl/x/live.mp3",
                "https://a.pl/top",
                "https://c.pl/d"
            ])
        );
        assert_eq!(
            get("[Playlist]\nFile1=http://b.pl/1\nFile2=file:///C:/secret.mp3\n"),
            list(&["http://b.pl/1"])
        );
        assert_eq!(get("#EXTM3U\n#EXT-X-VERSION:3\nseg1.ts\n"), Fetched::Stream);
        assert_eq!(get("<!doctype html>\nhttp://b.pl/1"), Fetched::Other);
        assert_eq!(get("D:\\a.mp3\nfile:///C:/a.mp3"), Fetched::Other);
        assert_eq!(get(""), Fetched::Other);
        assert_eq!(get("ID3\0\u{1}http://a.pl"), Fetched::Sound);
    }

    #[test]
    fn typed_and_pasted_addresses() {
        let typed = |t: &str| typed_address(t).map(|p| p.to_string_lossy().into_owned());
        for (text, address) in [
            (" https://a.pl/x ", "https://a.pl/x"),
            ("stream.radio357.pl", "http://stream.radio357.pl"),
            ("radio.pl:8000/live?x=1", "http://radio.pl:8000/live?x=1"),
        ] {
            assert_eq!(typed(text).as_deref(), Some(address));
        }
        for text in [
            "",
            "radio",
            "ala ma kota.",
            r"D:\a.mp3",
            "ftp://a.pl/x",
            "http://",
            "...",
        ] {
            assert_eq!(typed(text), None, "{text}");
        }
        assert_eq!(
            addresses("http://a.pl\nala ma kota\r\n https://b.pl/x \nc.pl"),
            [PathBuf::from("http://a.pl"), "https://b.pl/x".into()]
        );
    }

    #[test]
    fn addresses_and_odd_lengths() {
        let text = "#EXTINF:10,Radio\nmms://example.com/stream\n\
                    #EXTINF:-1,Radio\nhttps://example.com/stream?a=1\n\
                    #EXTINF:inf,A\nfile:///D:/Moja%20muzyka/%C5%BB%C3%B3%C5%82w.mp3\n\
                    #EXTINF:1e300,B\nfile://nas/muzyka/100%.mp3\n\
                    #EXTINF:12 logo=\"x\",C\nD:\\c.mp3\n";
        let back = parse(text, Path::new(r"D:\"));
        assert_eq!(back.skipped_urls, 1);
        assert_eq!(
            paths(&back),
            [
                "https://example.com/stream?a=1",
                r"D:\Moja muzyka\Żółw.mp3",
                r"\\nas\muzyka\100%.mp3",
                r"D:\c.mp3"
            ]
        );
        let secs: Vec<_> = back.entries.iter().map(|e| e.duration).collect();
        assert_eq!(secs, [None, None, None, Some(Duration::from_secs(12))]);
        // The radio's title does not stick to the next file.
        assert_eq!(back.entries[0].title.as_deref(), Some("Radio"));
        assert_eq!(back.entries[1].title.as_deref(), Some("A"));
    }

    #[test]
    fn adding_leaves_the_rest_of_the_file_alone() {
        let dir = Dir::new("append");
        let file = dir.0.join("Moja lista.m3u8");
        let song = |n: &str| Entry::new(dir.0.join(n));
        assert!(append(&file, &[song("a.mp3")], false).is_err());
        assert!(!file.exists());

        append(&file, &[song("a.mp3")], true).unwrap();
        let old = "#EXTM3U\n# moja notatka\nhttp://example.com/radio\nx.mp3";
        std::fs::write(&file, old).unwrap();
        append(&file, &[song("b.mp3"), song("c.mp3")], false).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.starts_with(&format!("{old}\n")), "{text}");
        let back = load(&file).unwrap();
        let names: Vec<_> = back.entries.iter().map(Entry::fallback_title).collect();
        assert_eq!(names, ["example.com/radio", "x", "b", "c"]);

        // Nothing but the playlist is left behind.
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1);
    }

    #[test]
    #[cfg(windows)]
    fn old_encodings_are_read_but_never_mixed() {
        let dir = Dir::new("ansi");
        let file = dir.0.join("stara.m3u");
        // "D:\ó.mp3": this byte is the same letter in the Polish and the
        // western European code page.
        let old = b"D:\\\xf3.mp3\r\n";
        std::fs::write(&file, old).unwrap();
        assert_eq!(load(&file).unwrap().entries.len(), 1);
        let e = append(&file, &[Entry::new(r"D:\b.mp3")], false).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidData);
        assert_eq!(std::fs::read(&file).unwrap(), old);
    }
}
