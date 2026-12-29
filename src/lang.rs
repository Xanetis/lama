// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! Every text of the interface, in Polish and in English side by side (SPEC
//! section 10). Fixed texts are in the table below; those with a number or a
//! name inside are functions further down.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::audio::Problem;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Lang {
    #[default]
    Pl,
    En,
}

static ENGLISH: AtomicBool = AtomicBool::new(false);

/// The language in use, in all windows and threads.
pub fn current() -> Lang {
    if ENGLISH.load(Ordering::Relaxed) {
        Lang::En
    } else {
        Lang::Pl
    }
}

pub fn set(lang: Lang) {
    ENGLISH.store(lang == Lang::En, Ordering::Relaxed);
}

/// The fixed texts in the language in use.
pub fn t() -> &'static Texts {
    current().texts()
}

macro_rules! texts {
    ($($name:ident: $pl:literal, $en:literal;)*) => {
        pub struct Texts {
            $(pub $name: &'static str,)*
        }
        static PL: Texts = Texts { $($name: $pl,)* };
        static EN: Texts = Texts { $($name: $en,)* };
        #[cfg(test)]
        const ALL: &[(&str, &str, &str)] = &[$((stringify!($name), $pl, $en),)*];
    };
}

texts! {
    // Windows
    win_eq: "KOREKTOR", "EQUALIZER";
    win_playlist: "PLAYLISTA", "PLAYLIST";
    win_library: "BIBLIOTEKA", "LIBRARY";

    // Player
    drop_here: "Przeciągnij tu pliki lub foldery z muzyką", "Drop music files or folders here";
    visualizer: "Wizualizer: słupki / oscyloskop (kliknij)", "Visualizer: bars / oscilloscope (click)";
    previous: "Poprzedni (Z)", "Previous (Z)";
    play_button: "Graj (X)", "Play (X)";
    pause: "Pauza (C)", "Pause (C)";
    stop: "Stop (V)", "Stop (V)";
    next: "Następny (B)", "Next (B)";
    repeat: "Powtarzanie", "Repeat";
    repeat_hint: "Powtarzanie: wyłączone / cała lista / jeden utwór", "Repeat: off / whole list / one track";
    shuffle: "Losowa kolejność", "Shuffle";
    volume: "Głośność", "Volume";
    live: "NA ŻYWO", "LIVE";
    connecting: "łączenie…", "connecting…";
    library_short: "BIB", "LIB";

    // Main menu
    menu: "Ustawienia", "Settings";
    device: "Urządzenie odtwarzania", "Playback device";
    default_device: "(domyślne)", "(default)";
    scale: "Rozmiar okien", "Window size";
    snapping: "Przyklejanie okien", "Window snapping";
    snapping_off: "wyłączone", "off";
    language: "Język / Language", "Język / Language";
    library_folders: "Foldery biblioteki…", "Library folders…";
    more: "Więcej", "More";
    reset_layout: "Domyślny układ okien", "Default window layout";
    save_backup: "Zapisz kopię ustawień…", "Back up settings…";
    restore_backup: "Przywróć ustawienia z kopii…", "Restore settings from a backup…";
    show_logs: "Pokaż logi", "Show logs";
    about: "O programie…", "About…";
    license_texts: "Pełne teksty licencji", "Full license texts";

    // Settings backup
    save_backup_dialog: "Zapisz kopię ustawień", "Back up settings";
    restore_backup_dialog: "Przywróć ustawienia z kopii", "Restore settings from a backup";
    backup_files: "Kopia ustawień Lamy", "Lama settings backup";
    backup_name: "Lama ustawienia", "Lama settings";
    not_a_backup: "To nie jest kopia ustawień Lamy albo plik jest uszkodzony.", "This is not a Lama settings backup, or the file is damaged.";
    restore_question: "Przywrócić ustawienia z tej kopii?\n\nZastąpi ona obecne ustawienia, presety korektora, foldery biblioteki, stacje i kolejkę. Lama uruchomi się ponownie.", "Restore settings from this backup?\n\nIt replaces the current settings, equalizer presets, library folders, stations and queue. Lama will start again.";

    // Equalizer
    eq: "Korektor", "Equalizer";
    eq_hint: "Korektor włączony / wyłączony", "Equalizer on / off";
    preset_name: "nazwa presetu", "preset name";
    cancel: "Anuluj", "Cancel";
    own_settings: "(własne ustawienia)", "(own settings)";
    save_preset: "Zapisz…", "Save…";
    save_preset_hint: "Zapisz obecne ustawienia jako preset", "Save the current settings as a preset";
    delete: "Usuń", "Delete";
    delete_preset_hint: "Usuń własny preset", "Delete your own preset";
    preamp: "Przedwzmacniacz", "Preamp";

    // Playlist
    list: "Lista", "List";
    list_hint: "Otwieranie i zapisywanie playlist", "Open and save playlists";
    remove_from_queue: "Usuń z kolejki", "Remove from the queue";
    clear_queue: "Wyczyść kolejkę", "Clear the queue";
    queue_empty: "Pusto. Przeciągnij tu pliki, foldery lub linki.", "Empty. Drop files, folders or links here.";
    add_to_playlist: "Dodaj do playlisty", "Add to playlist";
    other_playlist: "Inna lub nowa…", "Another or new…";
    other_playlist_hint: "Wskaż plik playlisty albo wpisz nazwę nowej", "Pick a playlist file or type a new name";
    open_playlist: "Otwórz playlistę…", "Open playlist…";
    add_address: "Dodaj adres…", "Add address…";
    add_address_hint: "Radio albo plik z sieci. Skopiowany adres dodasz też klawiszami Ctrl+V, a link możesz przeciągnąć z przeglądarki", "Radio or a file from the network. Ctrl+V also adds a copied address, and links can be dragged from the browser";
    address_hint: "adres stacji, pliku lub listy", "address of a station, file or list";
    append_playlist: "Dołącz playlistę na koniec…", "Append playlist…";
    save_playlist: "Zapisz jako playlistę…", "Save as playlist…";
    recent: "Ostatnie", "Recent";
    open_dialog: "Otwórz playlistę", "Open playlist";
    append_dialog: "Dołącz playlistę na koniec kolejki", "Append a playlist to the queue";
    save_dialog: "Zapisz jako playlistę", "Save as playlist";
    add_dialog: "Dodaj do playlisty (wybierz plik albo wpisz nazwę nowej)", "Add to playlist (pick a file or type a new name)";
    playlist_files: "Playlisty", "Playlists";
    cannot_save: "Nie udało się zapisać", "Could not save";
    cannot_add: "Nie udało się dodać do", "Could not add to";
    cannot_open: "Nie udało się otworzyć", "Could not open";
    no_such_file: "nie ma takiego pliku", "there is no such file";
    no_access: "brak dostępu", "access denied";
    not_a_playlist: "to nie jest playlista", "this is not a playlist";
    old_encoding: "stary format zapisu. Otwórz ją i zapisz jako .m3u8, wtedy się uda", "old text format. Open it and save it as .m3u8, then it will work";

    // Library
    search: "Szukaj…", "Search…";
    clear_search: "Wyczyść wyszukiwanie", "Clear the search";
    tracks_view: "Utwory", "Tracks";
    folders_view: "Foldery", "Folders";
    radio_view: "Radio", "Radio";
    add_station: "Dodaj stację…", "Add station…";
    add_station_hint: "Skopiowany adres dodasz też klawiszami Ctrl+V, a link możesz tu przeciągnąć", "Ctrl+V also adds a copied address, and links can be dropped here";
    station_address: "adres stacji", "address of the station";
    station_name: "nazwa (pusta: stacja poda ją sama)", "name (empty: the station will tell it)";
    save: "Zapisz", "Save";
    change_station: "Zmień nazwę lub adres…", "Change name or address…";
    remove_station: "Usuń stację", "Remove station";
    station_exists: "Ta stacja już jest na liście", "This station is already in the list";
    add_to_radio: "Dodaj do radia", "Add to the radio";
    open_in_suno: "Otwórz w Suno", "Open in Suno";
    radio_empty: "Nie ma tu jeszcze żadnej stacji.\n\nKliknij „Dodaj stację…”, wklej skopiowany adres (Ctrl+V) albo przeciągnij tu link lub plik .pls.", "No stations here yet.\n\nClick “Add station…”, paste a copied address (Ctrl+V), or drop a link or a .pls file here.";
    options: "Opcje", "Options";
    options_name: "Opcje biblioteki", "Library options";
    options_hint: "Foldery z muzyką, pomijanie krótkich plików", "Music folders, skipping short files";
    sorting: "Sortowanie", "Sort by";
    sort_title: "tytuł", "title";
    sort_artist: "wykonawca", "artist";
    sort_album: "album", "album";
    sort_file: "nazwa pliku", "file name";
    library_empty: "Biblioteka jest pusta.\n\nPrzeciągnij tu folder z muzyką (albo cały dysk) z Eksploratora albo kliknij „Opcje” → „Dodaj folder…”.", "The library is empty.\n\nDrop a music folder (or a whole drive) here from Explorer, or click “Options” → “Add folder…”.";
    nothing_yet: "Nic tu jeszcze nie ma.", "Nothing here yet.";
    no_match: "Nic nie pasuje.", "Nothing matches.";
    play: "Graj", "Play";
    add_at_end: "Dodaj na koniec kolejki", "Add to the end of the queue";
    play_next: "Graj następny", "Play next";
    show_in_explorer: "Pokaż w Eksploratorze", "Show in Explorer";
    remove_folder: "Usuń folder z biblioteki", "Remove folder from the library";
    skip_folder: "Pomijaj ten folder", "Skip this folder";
    skip_folder_hint: "Znika z biblioteki; przywrócisz go w „Opcjach”", "Leaves the library; bring it back in “Options”";
    unreachable: "Dysk lub folder jest teraz niedostępny.", "The drive or folder is not available now.";
    unreadable: "Nie da się odczytać tego pliku.", "This file cannot be read.";
    music_folders: "Foldery z muzyką:", "Music folders:";
    remove: "Usuń", "Remove";
    none: "(żadnego)", "(none)";
    add_folder: "Dodaj folder…", "Add folder…";
    or_drop_it: "albo przeciągnij go tutaj", "or drop it here";
    skip_shorter: "Pomijaj utwory krótsze niż", "Skip tracks shorter than";
    skipped_folders: "Pomijane foldery:", "Skipped folders:";
    bring_back: "Przywróć", "Bring back";
    rescan: "Skanuj ponownie", "Scan again";
    rescan_hint: "Sprawdź foldery jeszcze raz", "Look through the folders once more";
    done: "Gotowe", "Done";
    pick_folder: "Wybierz folder z muzyką (albo cały dysk)", "Choose a music folder (or a whole drive)";
    loading: "Wczytuję…", "Loading…";

    // Sound
    device_gone: "urządzenie zniknęło", "the device is gone";
    no_output: "brak urządzenia wyjściowego dźwięku", "no sound output device";
}

impl Lang {
    pub const ALL: [Lang; 2] = [Lang::Pl, Lang::En];

    /// Its own name, the same in every language.
    pub fn name(self) -> &'static str {
        match self {
            Lang::Pl => "Polski",
            Lang::En => "English",
        }
    }

    pub fn texts(self) -> &'static Texts {
        match self {
            Lang::Pl => &PL,
            Lang::En => &EN,
        }
    }

    /// For the first start: Polish if Windows, or its regional format, is.
    pub fn of_system() -> Self {
        #[cfg(windows)]
        if !crate::win32::system_is_polish() {
            return Lang::En;
        }
        Lang::Pl
    }

    /// "1 utwór", "3 utwory", "5 utworów".
    pub fn tracks(self, n: usize) -> String {
        let word = match self {
            Lang::Pl if n == 1 => "utwór",
            Lang::Pl if (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100)) => "utwory",
            Lang::Pl => "utworów",
            Lang::En if n == 1 => "track",
            Lang::En => "tracks",
        };
        format!("{n} {word}")
    }

    /// The message about a playlist just read.
    pub fn playlist_read(self, name: &str, tracks: usize, skipped_urls: usize) -> String {
        let mut text = match self {
            Lang::Pl if tracks == 0 => format!("W „{name}” nie ma utworów"),
            Lang::En if tracks == 0 => format!("There are no tracks in “{name}”"),
            _ => format!("{}: {}", self.quoted(name), self.tracks(tracks)),
        };
        if skipped_urls > 0 {
            text += &match self {
                Lang::Pl => format!(", pominięte nieobsługiwane adresy: {skipped_urls}"),
                Lang::En => format!(", unsupported addresses skipped: {skipped_urls}"),
            };
        }
        text
    }

    fn quoted(self, name: &str) -> String {
        match self {
            Lang::Pl => format!("„{name}”"),
            Lang::En => format!("“{name}”"),
        }
    }

    /// Built-in equalizer presets are known (and saved) by their Polish names.
    pub fn preset(self, name: &str) -> &str {
        if self == Lang::Pl {
            return name;
        }
        match name {
            "Płasko" => "Flat",
            "Klasyka" => "Classical",
            "Dużo basu" => "More bass",
            "Dużo góry" => "More treble",
            "Wokal" => "Vocal",
            "Słuchawki" => "Headphones",
            other => other,
        }
    }
}

// --- Texts with something inside, in the language in use ------------------------

pub fn tracks(n: usize) -> String {
    current().tracks(n)
}

pub fn quoted(name: &str) -> String {
    current().quoted(name)
}

/// "1 stacja", "3 stacje", "5 stacji".
pub fn stations(n: usize) -> String {
    let word = match current() {
        Lang::Pl if n == 1 => "stacja",
        Lang::Pl if (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100)) => "stacje",
        Lang::Pl => "stacji",
        Lang::En if n == 1 => "station",
        Lang::En => "stations",
    };
    format!("{n} {word}")
}

pub fn station_added(name: &str) -> String {
    match current() {
        Lang::Pl => format!("Dodano stację {}", quoted(name)),
        Lang::En => format!("Station added: {}", quoted(name)),
    }
}

pub fn stations_added(n: usize) -> String {
    match current() {
        Lang::Pl => format!("Dodano do radia: {}", stations(n)),
        Lang::En => format!("Added to the radio: {}", stations(n)),
    }
}

pub fn addresses_added(n: usize) -> String {
    match (current(), n) {
        (Lang::Pl, 1) => "Dodano adres. Dwuklik = graj".to_owned(),
        (Lang::Pl, _) => format!("Dodane adresy: {n}. Dwuklik = graj"),
        (Lang::En, 1) => "Address added. Double click to play".to_owned(),
        (Lang::En, _) => format!("Addresses added: {n}. Double click to play"),
    }
}

/// Why an address does not play.
pub fn unreachable(name: &str, problem: Problem) -> String {
    let (pl, en) = match problem {
        Problem::NotFound => ("nie ma takiego adresu", "no such address"),
        Problem::Refused => ("serwer odmawia dostępu", "the server refuses access"),
        Problem::NotMusic => (
            "pod tym adresem nie ma muzyki",
            "there is no music at this address",
        ),
        Problem::NoAnswer => ("serwer nie odpowiada", "the server does not answer"),
        Problem::Unreachable => (
            "brak połączenia albo to nie jest adres muzyki",
            "no connection, or not an address of music",
        ),
        Problem::Lost => ("połączenie zerwane", "connection lost"),
        Problem::NoPlayer => (
            "linki Suno wymagają WebView2 i nowszego Windows",
            "Suno links need WebView2 and a newer Windows",
        ),
    };
    let why = match current() {
        Lang::Pl => pl,
        Lang::En => en,
    };
    format!("{name}: {why}")
}

pub fn skipped_urls(n: usize) -> String {
    match current() {
        Lang::Pl => format!("Pominięte nieobsługiwane adresy: {n}"),
        Lang::En => format!("Unsupported addresses skipped: {n}"),
    }
}

pub fn sound_error(e: &str) -> String {
    match current() {
        Lang::Pl => format!("Dźwięk: {e}"),
        Lang::En => format!("Sound: {e}"),
    }
}

pub fn device_missing(name: &str) -> String {
    match current() {
        Lang::Pl => format!("brak {}", quoted(name)),
        Lang::En => format!("missing {}", quoted(name)),
    }
}

/// How to get the sound back, for the tooltip of a sound error.
pub fn sound_help() -> &'static str {
    match current() {
        Lang::Pl => {
            "Podłącz urządzenie i wciśnij Graj albo wybierz inne: ≡ → „Urządzenie odtwarzania”."
        }
        Lang::En => "Plug the device in and press Play, or pick another: ≡ → “Playback device”.",
    }
}

pub fn dlls_missing(names: &[&str]) -> String {
    let names = names.join("\n");
    match current() {
        Lang::Pl => format!(
            "Lama nie może się uruchomić, bo brakuje plików (albo są uszkodzone):\n\n{names}\n\n\
             Powinny leżeć w tym samym folderze co lama.exe. Skopiuj cały folder Lamy jeszcze raz."
        ),
        Lang::En => format!(
            "Lama cannot start because these files are missing or damaged:\n\n{names}\n\n\
             They belong in the same folder as lama.exe. Copy the whole Lama folder again."
        ),
    }
}

fn details_in(file: Option<&Path>) -> String {
    let Some(file) = file else {
        return String::new();
    };
    match current() {
        Lang::Pl => format!("\n\nSzczegóły są w pliku:\n{}", file.display()),
        Lang::En => format!("\n\nDetails are in the file:\n{}", file.display()),
    }
}

pub fn cannot_start(e: &str, file: Option<&Path>) -> String {
    let details = details_in(file);
    match current() {
        Lang::Pl => format!("Lama nie może otworzyć okna:\n{e}{details}"),
        Lang::En => format!("Lama cannot open its window:\n{e}{details}"),
    }
}

pub fn crashed(file: Option<&Path>) -> String {
    let details = details_in(file);
    match current() {
        Lang::Pl => format!("Lama się wywróciła i musi się zamknąć. Przepraszam!{details}"),
        Lang::En => format!("Lama has crashed and has to close. Sorry!{details}"),
    }
}

pub fn backup_saved(name: &str) -> String {
    match current() {
        Lang::Pl => format!("Zapisano kopię ustawień {}", quoted(name)),
        Lang::En => format!("Settings backed up to {}", quoted(name)),
    }
}

pub fn backup_failed(e: &str) -> String {
    match current() {
        Lang::Pl => format!("Nie udało się zapisać kopii ustawień:\n{e}"),
        Lang::En => format!("Could not back up the settings:\n{e}"),
    }
}

pub fn restore_failed(e: &str) -> String {
    match current() {
        Lang::Pl => format!("Nie udało się przywrócić ustawień:\n{e}"),
        Lang::En => format!("Could not restore the settings:\n{e}"),
    }
}

pub fn unsupported_samples(format: &str) -> String {
    match current() {
        Lang::Pl => format!("urządzenie chce próbek {format}, obsługiwane jest tylko f32"),
        Lang::En => format!("the device wants {format} samples, only f32 is supported"),
    }
}

/// Added to the name of the user's preset that a built-in one already has.
pub fn my_preset(name: &str) -> String {
    match current() {
        Lang::Pl => format!("{name} (mój)"),
        Lang::En => format!("{name} (mine)"),
    }
}

pub fn eq_slider(what: &str, db: f32) -> String {
    match current() {
        Lang::Pl => format!("{what}: {db:+.1} dB (dwuklik = 0)"),
        Lang::En => format!("{what}: {db:+.1} dB (double click = 0)"),
    }
}

pub fn remove_selected(n: usize) -> String {
    match current() {
        Lang::Pl => format!("Usuń zaznaczone ({n})"),
        Lang::En => format!("Remove selected ({n})"),
    }
}

pub fn playlist_exists(name: &str) -> String {
    let name = quoted(name);
    match current() {
        Lang::Pl => format!("{name} już istnieje, nic nie zapisano"),
        Lang::En => format!("{name} already exists, nothing was saved"),
    }
}

pub fn playlist_saved(name: &str, n: usize) -> String {
    let (name, tracks) = (quoted(name), tracks(n));
    match current() {
        Lang::Pl => format!("Zapisano {name} ({tracks})"),
        Lang::En => format!("Saved {name} ({tracks})"),
    }
}

pub fn added_to_playlist(name: &str, n: usize) -> String {
    let (name, tracks) = (quoted(name), tracks(n));
    match current() {
        Lang::Pl => format!("Dodano {tracks} do {name}"),
        Lang::En => format!("Added {tracks} to {name}"),
    }
}

pub fn album(name: &str) -> String {
    // The same word in both.
    format!("Album: {name}")
}

pub fn scanning(files: usize) -> String {
    match current() {
        Lang::Pl => format!("Szukam plików… {files}"),
        Lang::En => format!("Looking for files… {files}"),
    }
}

pub fn reading_tags(done: usize, total: usize) -> String {
    match current() {
        Lang::Pl => format!("Czytam tagi: {done} z {total}"),
        Lang::En => format!("Reading tags: {done} of {total}"),
    }
}

pub fn found(n: usize) -> String {
    match current() {
        Lang::Pl => format!("Znaleziono: {}", tracks(n)),
        Lang::En => format!("Found: {}", tracks(n)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The language in use is shared by all tests: none of them changes it.

    #[test]
    fn plurals() {
        for (n, text) in [
            (0, "0 utworów"),
            (1, "1 utwór"),
            (2, "2 utwory"),
            (5, "5 utworów"),
            (12, "12 utworów"),
            (14, "14 utworów"),
            (21, "21 utworów"),
            (22, "22 utwory"),
            (112, "112 utworów"),
            (122, "122 utwory"),
        ] {
            assert_eq!(Lang::Pl.tracks(n), text);
        }
        assert_eq!(Lang::En.tracks(1), "1 track");
        assert_eq!(Lang::En.tracks(21), "21 tracks");
    }

    #[test]
    fn english_is_english_and_nothing_is_empty() {
        let polish = |s: &str| s.chars().any(|c| "ąćęłńóśźżĄĆĘŁŃÓŚŹŻ„".contains(c));
        for (name, pl, en) in ALL {
            assert!(!pl.is_empty() && !en.is_empty(), "{name}");
            assert!(*name == "language" || !polish(en), "{name}: {en}");
        }
    }

    #[test]
    fn every_preset_has_an_english_name() {
        let mut names = std::collections::HashSet::new();
        for p in crate::audio::eq::built_in_presets() {
            assert_eq!(Lang::Pl.preset(&p.name), p.name);
            let en = Lang::En.preset(&p.name).to_owned();
            assert!(en.is_ascii(), "{en}");
            assert!(names.insert(en));
        }
    }

    #[test]
    fn messages_about_a_read_playlist() {
        let (pl, en) = (Lang::Pl, Lang::En);
        assert_eq!(pl.playlist_read("X", 0, 0), "W „X” nie ma utworów");
        assert_eq!(en.playlist_read("X", 1, 0), "“X”: 1 track");
        assert_eq!(
            pl.playlist_read("X", 2, 3),
            "„X”: 2 utwory, pominięte nieobsługiwane adresy: 3"
        );
    }
}
