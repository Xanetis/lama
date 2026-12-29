# Lama: zbuduj ją sam i przerabiaj

*(In English: [BUILDING.md](BUILDING.md))*

Lama to nasz lekki odtwarzacz muzyki na Windowsa, w duchu Winampa 2.x.
Zrobili go **Xan & Claude**. Tu jest cały kod źródłowy: w Ruście,
z oknami, które nie są stroną WWW. Baw się dobrze. :)

Najszybsza droga, jeśli masz asystenta AI, który pracuje na plikach (np.
Claude Code): pobierz kod, otwórz w nim jego folder i napisz:

> Przeczytaj AGENTS.md, zainstaluj, czego brakuje (pytaj przed każdą
> instalacją), i zbuduj Lamę. Potem uruchom testy.

Dalej już po swojemu, na przykład:

> Dodaj do korektora preset „Lo-fi” i zakres suwaków ±15 dB zamiast ±12.

## Budowanie samemu

Potrzebny jest 64-bitowy Windows 10 albo 11, kilka GB miejsca i internet.
Polecenia wpisuj w PowerShellu.

**1. Narzędzia (raz).** Rust, LLVM i kompilator Microsoftu:

    winget install Rustlang.Rustup
    winget install LLVM.LLVM
    winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"

Jeśli masz Visual Studio z obsługą C++, trzecie polecenie pomiń. Potem
**zamknij PowerShella i otwórz go od nowa**, już w folderze z kodem
(w Eksploratorze: prawy przycisk na pustym miejscu > „Otwórz w Terminalu”).

**2. FFmpeg (raz).** To on dekoduje dźwięk. Nie ma go w repozytorium, pobierz go do
folderu `third_party`:

    mkdir third_party
    curl.exe -L -o third_party\ffmpeg.zip https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-n8.1-latest-win64-lgpl-shared-8.1.zip
    tar.exe -xf third_party\ffmpeg.zip -C third_party
    .\tools\ffmpeg-import-libs.cmd

Musi to być wersja **8.1, lgpl, shared**. Gdyby link przestał działać, poszukaj
jej na https://github.com/BtbN/FFmpeg-Builds/releases, a jeśli nazwa folderu
będzie inna, popraw ją w `.cargo\config.toml` i w dwóch plikach `.cmd`
w folderze `tools`.

**3. Budowanie.** Pierwsze trwa kilka minut, następne kilkanaście sekund:

    cargo build

Gotowy program: `target\debug\lama.exe`. Uruchamiasz go dwuklikiem. Ma czerwony
znaczek „DEV” i osobne ustawienia (`%APPDATA%\Lama DEV`), więc nie popsuje Ci
zwykłej Lamy. Przed kolejnym budowaniem zamknij Lamę, bo Windows nie pozwala
podmienić działającego programu.

Szybsza wersja do normalnego używania: `cargo build --release`, wynik jest
w `target\release`. Komplet do przeniesienia na inny komputer robi
`python tools\package.py` (trzeba mieć Pythona).

## Gdzie co jest

| Chcę zmienić | Plik |
|---|---|
| korektor: filtry, częstotliwości, presety, limiter | `src/audio/eq.rs` |
| okno korektora, suwaki, skróty klawiszowe | `src/app.rs` |
| wizualizer | `src/ui/visualizer.rs` |
| kolory, czcionka, wymiary | `src/ui/theme.rs` |
| rysunki na przyciskach | `src/ui/icons.rs` |
| wszystkie napisy, po polsku i po angielsku | `src/lang.rs` |
| biblioteka i radio | `src/library.rs`, `src/ui/library_view.rs`, `src/ui/radio_view.rs` |
| linki Suno | `src/audio/suno.rs`, `src/audio/suno.js` |
| odtwarzanie i dekodowanie | `src/audio/engine.rs`, `src/audio/decode.rs` |

Jak to wszystko się łączy i dlaczego jest zrobione tak, a nie inaczej, opisuje
`NOTES.md`. Czym Lama ma być, opisuje `SPEC.md`.

## Korektor na początek

Wszystko jest w `src/audio/eq.rs`:

- `built_in_presets()` – presety: nazwa, przedwzmacniacz i dziesięć pasm w dB.
  Najłatwiejsza pierwsza zmiana: skopiuj jeden wpis i wpisz swoje liczby.
- `BANDS_HZ` i `BAND_LABELS` – częstotliwości pasm i podpisy pod suwakami.
- `PEAK_Q` – szerokość pasma: mniejsza liczba = szersze, łagodniejsze.
- `MAX_DB` – zakres suwaków.
- `LIMIT_KNEE` – od jakiej głośności limiter zaczyna zaokrąglać szczyty.
- `Biquad::new` – same filtry (wzory RBJ „Audio EQ Cookbook”).

Liczba pasm (10) jest wpisana w typy i w zapisane ustawienia, więc jej zmiana to
już większa robota. **Przy próbach z korektorem ścisz dźwięk**: pomyłka w filtrze
potrafi dać bardzo głośny pisk.

Po zmianach sprawdź, czy nic się nie popsuło:

    cargo test --lib

## Licencja, czyli co wolno

Kod jest na licencji Apache 2.0: możesz go zmieniać, używać i dawać dalej.
Dając dalej, dołącz `LICENSE` i `NOTICE`, zostaw podpisy w plikach i zaznacz, że
pliki są zmienione. FFmpeg, czcionka Arimo i biblioteki Rusta mają własne licencje,
są w folderze `licenses`.
