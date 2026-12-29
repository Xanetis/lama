// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! Music from the network: internet radio and files behind a web address
//! (SPEC section 11). One thread per connection opens, reads and decodes and
//! keeps some seconds in store; the decoder thread of the engine takes from
//! the store and never waits for the network itself.
//!
//! Connects only when asked to play (NOTES, decision 49). What was measured
//! before: `examples/spike_radio.rs`, decision 50.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use ffmpeg_next::Error;

use super::decode::{Decoder, OutFormat, TrackInfo, fetch};
use super::suno;
use crate::log;
use crate::playlist::{self, Fetched};

/// Decoded audio kept at most (stereo at 48 kHz: 5.5 MB). Stations send 3 to
/// 16 seconds at once and then in real time.
const STORE: Duration = Duration::from_secs(15);
/// In store before the first sound.
const FILL: Duration = Duration::from_millis(1000);
/// In store before going on after the store ran empty.
const REFILL: Duration = Duration::from_secs(3);
/// A silent server counts as a broken connection after this.
const SILENCE: Duration = Duration::from_secs(10);
/// For connecting as a whole (slow servers were seen to need 10 s), and for
/// one step of reading (HLS waits for its next piece of a few seconds).
const DEADLINE: Duration = Duration::from_secs(30);
/// Pauses between attempts; the last one repeats.
const PAUSES: [u64; 5] = [1, 2, 4, 8, 15];
/// Attempts at an address that never played.
const FIRST_ATTEMPTS: usize = 3;
/// How long to try to get a broken connection back.
const GIVE_UP: Duration = Duration::from_secs(5 * 60);
/// Enough for any list of a station's addresses.
const LIST_BYTES: usize = 64 * 1024;
/// A list may lead to another one, but not forever.
const LISTS: usize = 3;
/// `next` waits at most this long, so that commands are answered at once.
const NAP: Duration = Duration::from_millis(20);

/// Whether a queue entry is a network address, not a file.
pub fn is_address(path: &Path) -> bool {
    let Some(s) = path.to_str() else {
        return false;
    };
    let web = |scheme: &str| {
        s.get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
            && s.len() > scheme.len()
    };
    (web("http://") || web("https://")) && !s.contains(char::is_control)
}

/// An address fit for a log: without passwords and access keys.
pub fn without_secrets(address: &str) -> String {
    let end = address.find(['?', '#']).unwrap_or(address.len());
    let address = &address[..end];
    let Some((scheme, rest)) = address.split_once("://") else {
        return address.to_owned();
    };
    let host_end = rest.find('/').unwrap_or(rest.len());
    let host = rest[..host_end].rfind('@').map_or(0, |i| i + 1);
    format!("{scheme}://{}", &rest[host..])
}

/// Whether the address names a playlist rather than the music itself.
fn names_a_list(address: &str) -> bool {
    let path = &address[..address.find(['?', '#']).unwrap_or(address.len())];
    playlist::is_readable(Path::new(path))
}

/// Why an address does not play.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    /// The server knows no such address.
    NotFound,
    /// The server wants a login or refuses.
    Refused,
    /// Something is there, but no audio FFmpeg knows.
    NotMusic,
    /// Nobody answers in time.
    NoAnswer,
    /// No connection, or nothing playable: FFmpeg does not say which.
    Unreachable,
    /// It played, broke off and did not come back.
    Lost,
    /// A Suno link, and this Windows lacks what it takes to play one.
    NoPlayer,
}

impl Problem {
    fn from(e: Error) -> Self {
        // FFmpeg reports its own timeouts with the C runtime's number.
        const ETIMEDOUT: [i32; 3] = [110, 138, 10060];
        match e {
            Error::HttpNotFound => Self::NotFound,
            Error::HttpUnauthorized | Error::HttpForbidden => Self::Refused,
            Error::InvalidData
            | Error::StreamNotFound
            | Error::DecoderNotFound
            | Error::DemuxerNotFound => Self::NotMusic,
            Error::Exit => Self::NoAnswer,
            Error::Other { errno } if ETIMEDOUT.contains(&errno) => Self::NoAnswer,
            _ => Self::Unreachable,
        }
    }

    /// Trying again would not help.
    fn is_final(self) -> bool {
        matches!(self, Self::NotFound | Self::Refused | Self::NotMusic)
    }
}

/// What the store hands out.
#[derive(Debug)]
pub enum Step {
    /// Samples were appended.
    Audio,
    /// Holds for the audio that comes next: the first thing after
    /// connecting, then with every new title.
    Info(TrackInfo),
    /// Nothing yet: connecting, or waiting for more in store.
    Wait,
    /// The file is over.
    End,
    Failed(Problem),
}

pub(super) enum Item {
    Audio(Vec<f32>),
    Info(TrackInfo),
}

struct Store {
    items: VecDeque<Item>,
    /// Samples in `items`.
    samples: usize,
    end: Option<Result<(), Problem>>,
    /// Handing out only once this many samples are there.
    fill: Option<usize>,
    /// How often it ran empty.
    dry: u32,
}

/// Between whoever fetches the music and the engine that plays it.
pub(super) struct Link {
    store: Mutex<Store>,
    /// Something was put into the store or taken from it, or it is over.
    changed: Condvar,
    cancelled: AtomicBool,
}

impl Link {
    fn new(fill: usize) -> Arc<Self> {
        Arc::new(Self {
            store: Mutex::new(Store {
                items: VecDeque::new(),
                samples: 0,
                end: None,
                fill: Some(fill),
                dry: 0,
            }),
            changed: Condvar::new(),
            cancelled: AtomicBool::new(false),
        })
    }

    /// Nobody listens any more.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    /// How much audio waits to be taken.
    pub fn stored(&self, out: OutFormat) -> Duration {
        let samples = self.store.lock().unwrap().samples;
        let frames = samples / usize::from(out.channels);
        Duration::from_secs_f64(frames as f64 / f64::from(out.rate))
    }

    /// How often the listener had to wait after the music had begun.
    pub fn ran_dry(&self) -> u32 {
        self.store.lock().unwrap().dry
    }

    pub fn push(&self, item: Item) {
        let mut s = self.store.lock().unwrap();
        if let Item::Audio(a) = &item {
            s.samples += a.len();
        }
        s.items.push_back(item);
        drop(s);
        self.changed.notify_all();
    }

    /// Nothing more will come.
    pub fn finish(&self, how: Result<(), Problem>) {
        self.store.lock().unwrap().end = Some(how);
        self.changed.notify_all();
    }
}

/// A connection. Dropping it hangs up without waiting for the thread.
pub struct Remote {
    link: Arc<Link>,
    refill: usize,
}

impl Drop for Remote {
    fn drop(&mut self) {
        self.link.cancelled.store(true, Ordering::Relaxed);
        self.link.changed.notify_all();
    }
}

fn samples(d: Duration, out: OutFormat) -> usize {
    (d.as_secs_f64() * f64::from(out.rate)) as usize * usize::from(out.channels)
}

impl Remote {
    /// Starts connecting. `start` is where to begin in a file; live streams
    /// have no such place and ignore it.
    pub fn open(address: &str, start: Duration, out: OutFormat) -> Self {
        #[cfg(windows)]
        if let Some(song) = suno::song(address) {
            let link = Link::new(samples(suno::FILL, out));
            suno::play(song, start, out, link.clone());
            return Self {
                link,
                refill: samples(suno::REFILL, out),
            };
        }
        let link = Link::new(samples(FILL, out));
        let reader = Reader {
            targets: vec![address.to_owned()],
            turn: 0,
            looked: false,
            link: link.clone(),
            out,
            capacity: samples(STORE, out),
            start,
            passed: 0,
            live: false,
            told: None,
        };
        let spawned = thread::Builder::new()
            .name("lama-net".into())
            .spawn(move || reader.run());
        if spawned.is_err() {
            link.finish(Err(Problem::Unreachable));
        }
        Self {
            link,
            refill: samples(REFILL, out),
        }
    }

    /// The next piece; audio is appended to `out`. Waits a moment at most.
    pub fn next(&mut self, out: &mut Vec<f32>) -> Step {
        let mut s = self.link.store.lock().unwrap();
        if let Some(needed) = s.fill {
            // What is known about the audio does not wait for the audio.
            if matches!(s.items.front(), Some(Item::Info(_)))
                && let Some(Item::Info(info)) = s.items.pop_front()
            {
                return Step::Info(info);
            }
            if s.samples < needed && s.end.is_none() {
                drop(self.link.changed.wait_timeout(s, NAP).unwrap());
                return Step::Wait;
            }
            s.fill = None;
        }
        match s.items.pop_front() {
            Some(Item::Audio(a)) => {
                s.samples -= a.len();
                drop(s);
                self.link.changed.notify_all();
                out.extend_from_slice(&a);
                Step::Audio
            }
            Some(Item::Info(info)) => Step::Info(info),
            None => match s.end {
                Some(Ok(())) => Step::End,
                Some(Err(p)) => Step::Failed(p),
                None => {
                    s.fill = Some(self.refill);
                    s.dry += 1;
                    Step::Wait
                }
            },
        }
    }
}

/// Why reading stopped.
enum Stop {
    /// Nobody listens any more.
    Cancelled,
    /// The file is over.
    End,
    Broken(Error),
}

/// The thread's side.
struct Reader {
    /// Where the music is: the address itself, or what the playlist found
    /// there lists. They are tried in turn.
    targets: Vec<String>,
    turn: usize,
    /// The address has been looked into: it is a playlist, or it is not.
    looked: bool,
    link: Arc<Link>,
    out: OutFormat,
    capacity: usize,
    start: Duration,
    /// Frames decoded so far, over all connections.
    passed: u64,
    live: bool,
    /// Last info put into the store.
    told: Option<TrackInfo>,
}

impl Reader {
    fn run(mut self) {
        let mut attempt = 0;
        // Since when there has been no connection that gave any audio.
        let mut broken = Instant::now();
        let end = loop {
            let before = self.passed;
            let error = match self.connection() {
                Stop::Cancelled => return,
                Stop::End => break Ok(()),
                Stop::Broken(e) => e,
            };
            if self.passed > before {
                attempt = 0;
                broken = Instant::now();
            }
            let problem = Problem::from(error);
            let played = self.passed > 0;
            let name = without_secrets(self.target());
            log::line(&format!("{name}: {error} (attempt {})", attempt + 1));
            self.turn += 1;
            // Other addresses of the same station come first, at once.
            if !played && self.turn < self.targets.len() {
                continue;
            }
            let enough = if played {
                broken.elapsed() > GIVE_UP
            } else {
                problem.is_final() || attempt + 1 >= FIRST_ATTEMPTS
            };
            if enough {
                break Err(if played { Problem::Lost } else { problem });
            }
            let pause = PAUSES[attempt.min(PAUSES.len() - 1)];
            attempt += 1;
            if !self.sleep(Duration::from_secs(pause)) {
                return;
            }
        };
        self.link.finish(end);
    }

    /// One connection, from opening to its end.
    fn connection(&mut self) -> Stop {
        // The clock FFmpeg's waiting is measured by: it asks `interrupt`
        // several times a second.
        let deadline = Arc::new(Mutex::new(Instant::now() + DEADLINE));
        let interrupt = {
            let (link, deadline) = (self.link.clone(), deadline.clone());
            move || {
                link.cancelled.load(Ordering::Relaxed) || Instant::now() > *deadline.lock().unwrap()
            }
        };
        if !self.looked
            && names_a_list(self.target())
            && let Err(e) = self.look_inside(interrupt.clone())
        {
            return if self.link.cancelled.load(Ordering::Relaxed) {
                Stop::Cancelled
            } else {
                Stop::Broken(e)
            };
        }
        let cancelled = |link: &Link| link.cancelled.load(Ordering::Relaxed);
        let stop = |link: &Link, e: Error| {
            if cancelled(link) {
                Stop::Cancelled
            } else {
                Stop::Broken(e)
            }
        };
        let out = self.out;
        let open = |target: &str| Decoder::open_address(target, out, SILENCE, interrupt.clone());
        let mut opened = open(self.target());
        // Playlists do not always look like ones ("…/listen?id=3"), and
        // FFmpeg does not say what it found instead of music.
        let unclear = opened.as_ref().err().is_some_and(|&e| {
            matches!(e, Error::InvalidData | Error::Other { .. })
                && Problem::from(e) != Problem::NoAnswer
        });
        if unclear && !self.looked && self.passed == 0 && !cancelled(&self.link) {
            opened = match self.look_inside(interrupt.clone()) {
                Ok(()) => open(self.target()),
                Err(e) => Err(e),
            };
        }
        let mut decoder = match opened {
            Ok(d) => d,
            Err(e) => return stop(&self.link, e),
        };
        self.live = decoder.info().live;
        if !self.live {
            // After a break: on from where the audio ended.
            let done = Duration::from_secs_f64(self.passed as f64 / f64::from(self.out.rate));
            if let Err(e) = decoder.seek(self.start + done) {
                return stop(&self.link, e);
            }
        }
        loop {
            *deadline.lock().unwrap() = Instant::now() + DEADLINE;
            let mut audio = Vec::new();
            let more = decoder.decode_more(&mut audio);
            if cancelled(&self.link) {
                return Stop::Cancelled;
            }
            if self.told.as_ref() != Some(decoder.info()) {
                let info = decoder.info().clone();
                self.told = Some(info.clone());
                self.put(Item::Info(info));
            }
            self.passed += (audio.len() / usize::from(self.out.channels)) as u64;
            if !audio.is_empty() && !self.put(Item::Audio(audio)) {
                return Stop::Cancelled;
            }
            match more {
                Ok(true) => {}
                // A station does not end, it breaks off.
                Ok(false) if self.live => return Stop::Broken(Error::Eof),
                Ok(false) => return Stop::End,
                Err(e) => return stop(&self.link, e),
            }
        }
    }

    fn target(&self) -> &str {
        &self.targets[self.turn % self.targets.len()]
    }

    /// Reads the playlist at the address and takes over what it lists.
    fn look_inside(&mut self, interrupt: impl FnMut() -> bool + Clone) -> Result<(), Error> {
        for _ in 0..LISTS {
            let address = self.target().to_owned();
            let bytes = fetch(&address, LIST_BYTES, SILENCE, interrupt.clone())?;
            self.looked = true;
            match playlist::fetched(bytes, &address) {
                Fetched::List(targets) => {
                    self.targets = targets;
                    self.turn = 0;
                    if !names_a_list(self.target()) {
                        return Ok(());
                    }
                }
                Fetched::Stream | Fetched::Sound => return Ok(()),
                Fetched::Other => return Err(Error::InvalidData),
            }
        }
        Err(Error::InvalidData)
    }

    /// Waits for room in the store. `false`: nobody listens any more.
    fn put(&self, item: Item) -> bool {
        let mut s = self.link.store.lock().unwrap();
        while s.samples >= self.capacity {
            if self.link.cancelled.load(Ordering::Relaxed) {
                return false;
            }
            s = self.link.changed.wait_timeout(s, SILENCE).unwrap().0;
        }
        drop(s);
        self.link.push(item);
        !self.link.cancelled.load(Ordering::Relaxed)
    }

    fn sleep(&self, time: Duration) -> bool {
        let until = Instant::now() + time;
        let mut s = self.link.store.lock().unwrap();
        loop {
            if self.link.cancelled.load(Ordering::Relaxed) {
                return false;
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return true;
            }
            s = self.link.changed.wait_timeout(s, left).unwrap().0;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};

    use super::*;

    #[test]
    fn addresses() {
        for a in ["http://a", "https://a.b/c?d=e", "HTTPS://A.B"] {
            assert!(is_address(Path::new(a)), "{a}");
        }
        for f in ["http://", "http", r"D:\http\a.mp3", "ftp://a/b", "", "żó"] {
            assert!(!is_address(Path::new(f)), "{f}");
        }
        assert_eq!(
            without_secrets("https://me:pass@radio.pl:8000/live.mp3?key=1#x"),
            "https://radio.pl:8000/live.mp3"
        );
        assert_eq!(without_secrets("http://radio.pl"), "http://radio.pl");
        assert_eq!(without_secrets("http://a.pl/x@y"), "http://a.pl/x@y");
    }

    const OUT: OutFormat = OutFormat {
        rate: 48_000,
        channels: 2,
    };

    /// A server on this computer; `answer` gets the number of the connection
    /// (from 0), the request and the socket.
    fn server(answer: impl Fn(usize, &str, &mut TcpStream) + Send + 'static) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/x", listener.local_addr().unwrap());
        thread::spawn(move || {
            for (n, socket) in listener.incoming().enumerate() {
                let mut socket = socket.unwrap();
                let mut request = Vec::new();
                let mut byte = [0];
                while !request.ends_with(b"\r\n\r\n") && socket.read(&mut byte).unwrap_or(0) > 0 {
                    request.push(byte[0]);
                }
                answer(n, &String::from_utf8_lossy(&request), &mut socket);
            }
        });
        address
    }

    /// Seconds of a tone, 48 kHz stereo; `endless` leaves the length open,
    /// as a stream does.
    fn wav(secs: u32, endless: bool) -> Vec<u8> {
        let bytes = secs * 48_000 * 4;
        let (riff, data) = if endless {
            (u32::MAX, u32::MAX)
        } else {
            (36 + bytes, bytes)
        };
        let mut w = Vec::new();
        w.extend(b"RIFF");
        w.extend(riff.to_le_bytes());
        w.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
        w.extend(48_000u32.to_le_bytes());
        w.extend((48_000u32 * 4).to_le_bytes());
        w.extend(b"\x04\0\x10\0data");
        w.extend(data.to_le_bytes());
        for i in 0..secs * 48_000 {
            let v = ((i as f32 * 0.05).sin() * 8000.0) as i16;
            w.extend(v.to_le_bytes());
            w.extend(v.to_le_bytes());
        }
        w
    }

    /// Takes everything until the end or `enough` frames.
    fn listen(remote: &mut Remote, enough: usize) -> (usize, Vec<TrackInfo>, Option<Problem>) {
        let (mut audio, mut infos) = (Vec::new(), Vec::new());
        let start = Instant::now();
        while audio.len() / 2 < enough {
            assert!(start.elapsed() < Duration::from_secs(20), "hangs");
            match remote.next(&mut audio) {
                Step::Info(i) => infos.push(i),
                Step::End => break,
                Step::Failed(p) => return (audio.len() / 2, infos, Some(p)),
                Step::Audio | Step::Wait => {}
            }
        }
        (audio.len() / 2, infos, None)
    }

    #[test]
    fn a_remote_file_plays_to_its_end() {
        // Longer than the store: the reader has to wait for room.
        let body = wav(20, false);
        let address = server(move |_, _, socket| {
            let head = format!("HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n", body.len());
            let _ = socket.write_all(head.as_bytes());
            let _ = socket.write_all(&body);
        });
        let mut remote = Remote::open(&address, Duration::ZERO, OUT);
        let (frames, infos, problem) = listen(&mut remote, usize::MAX);
        assert_eq!((frames, problem), (20 * 48_000, None));
        assert_eq!(infos.len(), 1);
        assert!(!infos[0].live);
        assert_eq!(infos[0].duration, Some(Duration::from_secs(20)));
    }

    #[test]
    fn a_station_that_breaks_off_comes_back() {
        const METAINT: usize = 16_000;
        let body = wav(3, true);
        let address = server(move |n, request, socket| {
            assert!(request.contains("Icy-MetaData: 1"), "{request}");
            // The second connection finds the station off the air.
            if n == 1 {
                let _ = socket.write_all(b"HTTP/1.0 404 Not Found\r\n\r\n");
                return;
            }
            let head = format!(
                "HTTP/1.0 200 OK\r\nicy-name: Radio Żółw\r\nicy-metaint: {METAINT}\r\n\r\n"
            );
            let _ = socket.write_all(head.as_bytes());
            for (i, part) in body.as_chunks::<METAINT>().0.iter().enumerate() {
                let title = format!("StreamTitle='Zażółć - {}';", n * 10 + i / 20);
                let blocks = title.len().div_ceil(16);
                let mut meta = title.into_bytes();
                meta.resize(blocks * 16, 0);
                let _ = socket.write_all(part);
                let _ = socket.write_all(&[blocks as u8]);
                let _ = socket.write_all(&meta);
            }
        });
        let mut remote = Remote::open(&address, Duration::ZERO, OUT);
        // More than one connection gives.
        let (frames, infos, problem) = listen(&mut remote, 5 * 48_000);
        assert_eq!(problem, None);
        assert!(frames >= 5 * 48_000);
        assert!(infos.iter().all(|i| i.live && i.duration.is_none()));
        assert_eq!(infos[0].station.as_deref(), Some("Radio Żółw"));
        let titles: Vec<_> = infos.iter().filter_map(|i| i.title.as_deref()).collect();
        // FFmpeg reads ahead when it connects, so the very first may be missed.
        let from = |n: &str| titles.iter().any(|t| t.starts_with(n));
        assert!(from("Zażółć - 1") && from("Zażółć - 2"), "{titles:?}");
    }

    #[test]
    fn what_is_not_there_is_told_at_once() {
        let address = server(|_, _, socket| {
            let _ = socket.write_all(b"HTTP/1.0 404 Not Found\r\n\r\n");
        });
        let start = Instant::now();
        let mut remote = Remote::open(&address, Duration::ZERO, OUT);
        assert_eq!(listen(&mut remote, 1).2, Some(Problem::NotFound));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_playlist_leads_to_the_music() {
        let body = wav(1, false);
        let address = server(move |_, request, socket| {
            let path = request.split(' ').nth(1).unwrap_or("");
            let ok = "HTTP/1.0 200 OK\r\n";
            // The first address of the station is gone, the second plays.
            let answer = match path {
                "/x.pls" | "/listen?id=3" => {
                    format!(
                        "{ok}\r\n[playlist]\nFile1=http://{0}/no\nFile2=http://{0}/a.wav\n",
                        socket.local_addr().unwrap()
                    )
                }
                "/page" => format!("{ok}\r\n<html>{}</html>", "Our radio! ".repeat(500)),
                "/a.wav" => format!("{ok}Content-Length: {}\r\n\r\n", body.len()),
                _ => "HTTP/1.0 404 Not Found\r\n\r\n".into(),
            };
            let _ = socket.write_all(answer.as_bytes());
            if path == "/a.wav" {
                let _ = socket.write_all(&body);
            }
        });
        let at = |path: &str| {
            let address = address.replace("/x", path);
            listen(&mut Remote::open(&address, Duration::ZERO, OUT), usize::MAX)
        };
        for path in ["/x.pls", "/listen?id=3"] {
            let (frames, infos, problem) = at(path);
            assert_eq!((frames, infos.len(), problem), (48_000, 1, None), "{path}");
        }
        assert_eq!(at("/page").2, Some(Problem::NotMusic));
        assert_eq!(at("/y.pls").2, Some(Problem::NotFound));
    }

    #[test]
    fn hanging_up_does_not_wait_for_the_server() {
        let (gone_tx, gone) = std::sync::mpsc::channel();
        let address = server(move |_, _, socket| {
            // Says nothing; notices when the other side leaves.
            let left = matches!(socket.read(&mut [0]), Ok(0) | Err(_));
            let _ = gone_tx.send(left);
        });
        let mut remote = Remote::open(&address, Duration::ZERO, OUT);
        let mut none = Vec::new();
        for _ in 0..20 {
            assert!(matches!(remote.next(&mut none), Step::Wait));
        }
        let start = Instant::now();
        drop(remote);
        assert!(start.elapsed() < Duration::from_millis(50));
        assert_eq!(gone.recv_timeout(Duration::from_secs(3)), Ok(true));
    }
}
