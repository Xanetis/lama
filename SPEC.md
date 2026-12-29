# Lama: player muzyki na Windowsa, specyfikacja

Odtwarzacz audio na stacjonarnego Windowsa, w duchu Winampa 2.x: gra niezawodnie, startuje błyskawicznie, nie zżera CPU ani RAM-u. Wygląd: grafit i zielony tekst, jak w naszym playerze na Androida (osobny projekt, ten SPEC go nie dotyczy).

> **Status:** aktualna na 29.12.2026: 1.0 i 1.1 (radio, zdalne pliki) zrobione, 1.2 = linki Suno, alfa. Numery decyzji odnoszą się do `NOTES.md`; tam są też stan prac i pomiary.
>
> **Dla Claude Code:** od pierwszej sesji zapisuj założenia, decyzje i rozwiązania w `NOTES.md` (nieaktualne wpisy nadpisuj). Zanim dodasz zależność spoza listy w §3, zapytaj. Zanim użyjesz crate'a, sprawdź jego aktualną wersję, API i licencję. Ten SPEC pisano z pamięci i nazwy mogły się zmienić.

---

## 1. Platforma

- Windows 10/11 x64, komputer stacjonarny.
- Linki Suno (v1.2) potrzebują WebView2 (część Windowsa 11) i funkcji Windowsa oddającej dźwięk jednego programu, której starsze wydania Windowsa 10 nie mają; bez nich reszta Lamy działa normalnie, a link daje komunikat.
- Exe + DLL-e FFmpeg obok (§14), bez instalatora, przenośne (folder do skopiowania). Dane w `%APPDATA%\Lama\`.
- Rozmiar exe nie jest kryterium. Liczą się priorytety z §2.

## 2. Priorytety (w tej kolejności)

1. Gra niezawodnie, także przy zminimalizowanym oknie i obciążonym PC (gry, kompilacja).
2. Niskie zużycie CPU w trakcie odtwarzania, prawie zero przy pauzie i zminimalizowanym oknie.
3. Szybki zimny start, natychmiastowa reakcja UI.
4. Niski RAM.

## 3. Stos technologiczny

- **Rust** (stable, edition 2024), `cargo build --release` z LTO.
- **Kod apki: Apache-2.0.** Zależności zostają na swoich licencjach. Lista z akceptowalnymi licencjami (MIT, Apache-2.0, BSD, Zlib, MPL-2.0, OFL dla czcionek, **LGPL wyłącznie przy dynamicznym linkowaniu**, czyli FFmpeg jako DLL) pilnowana przez `cargo-deny`.

| Rola | Crate (propozycja) | Licencja | Uwagi |
|---|---|---|---|
| Okno + GUI | `eframe` / `egui` 0.38 (bez domyślnych czcionek; czcionki systemu jako zapas dla brakujących znaków) | MIT / Apache-2.0 | przerysowanie tylko na zdarzenia, patrz §10 |
| Dekodowanie i demuksowanie | **FFmpeg 8.1** (`libavformat`, `libavcodec`) przez `ffmpeg-next` 9.1, **jedyny dekoder** (decyzja) | FFmpeg: build BtbN „lgpl shared” = LGPL-3.0 (bez części GPL, linkowany dynamicznie); `ffmpeg-next`: WTFPL (dopuszczona, decyzja 22) | „wszystko, co się da”, także Matroska, patrz §4 |
| Wyjście audio | `cpal` (WASAPI, tryb współdzielony) | Apache-2.0 | |
| Resampling | `swresample` z FFmpeg | LGPL | gdy częstotliwość pliku ≠ częstotliwość urządzenia (np. 44,1 → 48 kHz) |
| Funkcje Windowsa, których nie daje eframe | `windows-sys` (decyzja 23) | MIT / Apache-2.0 | kursor, okno-właściciel, obszar roboczy monitora, animacje DWM |
| Zasób wersji i ikona exe (budowanie) | `winresource` | MIT | nazwa „Lama”, autorzy, copyright, ikona |
| Tagi | `lofty` + metadane z FFmpeg jako zapas | MIT / Apache-2.0 | `lofty` szybko czyta ID3, Vorbis, MP4, APE; formaty, których nie zna (np. Matroska), czyta FFmpeg |
| Skanowanie folderów | `walkdir` | MIT / Unlicense | |
| Obserwowanie folderów | `notify` | CC0 / MIT / Apache-2.0 | nowe i zniknięte pliki bez przycisku „odśwież” |
| Nakładka Windowsa + klawisze multimedialne | `souvlaki` | MIT | System Media Transport Controls, potrzebuje HWND okna |
| Sieć (od v1.1) | **FFmpeg** (HTTP/HTTPS, HLS, tytuły ICY) | LGPL | radio i zdalne pliki bez nowej zależności (decyzja 50) |
| Linki Suno (v1.2) | `webview2-com` + `windows` (WebView2, WASAPI process loopback) | MIT; `windows`: MIT / Apache-2.0 | decyzja 54; WebView2 jest częścią Windowsa 11 |
| FFT (wizualizer) | `rustfft` | MIT / Apache-2.0 | |
| Kanały między wątkami | `crossbeam-channel`, `rtrb` | MIT / Apache-2.0 | `rtrb` = bufor pierścieniowy bez blokad dla wątku audio |
| Serializacja ustawień | `serde` + `serde_json` | MIT / Apache-2.0 | |

### Wątki

- **UI:** egui, nic blokującego.
- **Dekoder:** czyta plik lub strumień, dekoduje, robi resampling i EQ, wrzuca PCM do bufora pierścieniowego.
- **Wyjście (callback `cpal`):** tylko kopiuje z bufora, mnoży przez głośność i odkłada próbki dla wizualizera. **Zero alokacji, zero blokad, zero I/O.**
- **Biblioteka:** skanowanie, tagi, obserwowanie folderów.
- **Sieć:** pobieranie, strumienie, Suno.

## 4. Formaty

**Zasada: zagrać lokalnie każdy plik audio, jaki się da.** Codzienność to MP3, AAC (`.m4a` i gołe `.aac`), FLAC i WAV, ale apka ma też łyknąć OGG Vorbis, Opus, WMA, ALAC, APE, WavPack, AIFF, Musepack, AC3/E-AC3, DTS, a także kontenery Matroska/WebM (`.mka`, `.mkv`, `.webm`) i MP4/MOV.

- Silnik: **FFmpeg** (decyzja „każdy plik”). Czysto rustowa symphonia nie obsługuje m.in. AC3, DTS i WMA, więc sama nie wystarczy.
- **Wszystko przez FFmpeg, jedna ścieżka dekodowania** (decyzja). Bez symphonii i bez drugiej ścieżki „na lżejsze pliki”.
- **To odtwarzacz muzyki, nie wideo** (decyzja). Żadnych funkcji wideo, strumień obrazu jest ignorowany, bez wyboru ścieżek. Pliki wideo nie trafiają do biblioteki (filtr rozszerzeń). Jeśli ktoś przeciągnie plik wideo ręcznie, gra pierwsza ścieżka dźwiękowa, bo FFmpeg robi to za darmo. Nic ponadto.
- Plik, którego nie da się zdekodować → wpis wyszarzony jak zniknięty plik, bez okna z błędem, powód w logu.

- **Brak tytułu** (typowe dla WAV-ów z Suno) → nazwa pliku bez rozszerzenia. **Brak wykonawcy** → puste pole, nigdy `<unknown>`.

## 5. Ścieżka audio i przerwy między utworami

- Dekoder tworzy **jeden ciągły strumień PCM**. Zanim bieżący utwór się skończy, otwiera następny i dokleja jego próbki bezpośrednio do bufora.
- Wariant v1 (decyzja 1): ciągły strumień + wcześniejsze otwarcie następnego utworu. Wycinanie ciszy z nagłówków LAME/iTunes (FFmpeg podaje je jako próbki do pominięcia) włączamy, jeśli działa bez problemów. Jeśli sprawia kłopot, odkładamy je na później, ale architektura ma je umożliwiać.
- Bufor pierścieniowy między dekoderem a wyjściem krótki, rzędu **100 ms** (decyzja 20.12). EQ liczony w dekoderze reaguje więc z takim opóźnieniem i to jest akceptowalne. Głośność i pauza działają w callbacku, czyli od razu.
- Zmiana częstotliwości próbkowania między utworami: resampler przestawia się bez trzasku. Dopuszczalne krótkie wyciszenie (kilka ms) tylko w tym przypadku.

### Korektor

- 10 pasm jak w Winampie: **60, 170, 310, 600 Hz, 1, 3, 6, 12, 14, 16 kHz**, **±12 dB**, plus **preamp ±12 dB**.
- Biquady w float (wzory RBJ). Skrajne pasma (60 Hz, 16 kHz) to półki, reszta dzwony (decyzja 31).
- Ochrona przed przesterem: preamp + łagodny limiter od −1 dBFS (decyzja 31).
- Presety wbudowane (w tym **Flat**) plus własne.
- EQ wyłączony lub płaski → filtry pomijane w ogóle, nie liczone na zero.

### Głośność

- **Własna głośność apki** (decyzja 4), stosowana w callbacku wyjścia, krzywa logarytmiczna. Systemowa zostaje pod klawiszami.

## 6. Biblioteka

- Właściciel wskazuje **foldery lub całe dyski**. Apka skanuje je w tle i buduje indeks (decyzja 2).
- Indeks w pliku w `%APPDATA%`. Przy starcie wczytany od razu, potem w tle porównany ze stanem dysku (data modyfikacji i rozmiar, tagi czytane tylko dla zmienionych plików).
- `notify` pilnuje wskazanych folderów: nowe pliki pojawiają się same. Wyjątek: dyski USB (decyzja 39) — tam tylko sprawdzanie, czy dysk jest podłączony, i skan po podłączeniu. Plik **usunięty** z dostępnego folderu znika z biblioteki (w kolejce zostaje wyszarzony, §7); folder lub dysk **niedostępny** (odłączony) — jego utwory zostają wyszarzone i wracają same (decyzja 35).
- Foldery dodaje się przyciskiem „Dodaj folder…” (systemowe okno wyboru folderu, z polem do wpisania ścieżki, np. `D:\`) albo **przeciągając folder z Eksploratora na okno biblioteki** (decyzja 35). Pliki upuszczone na bibliotekę idą do kolejki, jak w innych oknach.
- **Filtr śmieci:** lista wykluczonych folderów (w menu folderu „Pomijaj ten folder”, przywracanie w „Opcjach”). Minimalna długość utworu (domyślnie 30 s, do zmiany). Domyślnie pomijane foldery systemowe (`Windows`, `Program Files`, `ProgramData`, `AppData`, `$RECYCLE.BIN`, `System Volume Information`, nazwy zaczynające się od `$` i `.`) oraz skróty/junction. Pliki nieczytelne — wyszarzone, nie trafiają do kolejki.
- Widoki: **wszystkie utwory** i **foldery**. Sortowanie po tytule, wykonawcy, albumie, nazwie pliku. W widoku folderów domyślnie po nazwie pliku. **Kolejki sortowanie nie dotyka.**
- Lista płynna przy kilkudziesięciu tysiącach pozycji (wirtualizacja wierszy w egui).
- Menu kontekstowe: **Graj** (na koniec kolejki i od razu graj), **Dodaj na koniec kolejki**, **Graj następny**, **Dodaj do playlisty…**, **Pokaż w Eksploratorze**; na folderze dodatkowo „Pomijaj ten folder” / „Usuń folder z biblioteki”. Akcje na folderze obejmują jego utwory z podfolderami (po filtrze).
- **Dwuklik na utworze = dodaj na koniec kolejki i graj** (kolejki nie czyści); dwuklik na folderze = rozwiń/zwiń (decyzja 35).
- **Zaznaczanie** jak w Eksploratorze: klik, Ctrl+klik, Shift+klik, Ctrl+A (decyzja 37).
- **Przeciąganie:** z biblioteki do kolejki/playlisty (zielona linia pokazuje miejsce; upuszczenie na odtwarzacz = na koniec kolejki) oraz pliki i foldery z Eksploratora do okna.
- **Wyszukiwarka w v1** (decyzja): jedno pole nad listą biblioteki, filtruje na bieżąco po tytule, wykonawcy, albumie i nazwie pliku, bez rozróżniania wielkości liter i polskich znaków (wpisanie „zolw” znajduje „Żółw”). Filtrowanie poza wątkiem UI.

## 7. Playlisty i kolejka

Przeniesione z androidowego SPEC-a bez zmian w zachowaniu:

- **Aktualna playlista jest kolejką.** Dodawanie, usuwanie, zmiana kolejności przeciąganiem, czyszczenie.
- Playlisty jako pliki **`.m3u8`** (UTF-8), czytane też stare `.m3u` i `.pls`. Przycisk **„Lista”** na dole okna playlisty: otwórz (zastępuje kolejkę), dołącz na koniec, zapisz, ostatnie. **„Dodaj do playlisty”** dopisuje utwory na koniec wybranego pliku albo tworzy nowy (decyzja 41).
- `last_queue.m3u8` zapisywana sama po każdej zmianie, z krótkim opóźnieniem.
- Po restarcie: przywrócona kolejka, utwór i pozycja. Pozycja zapisywana przy pauzie, stopie, zmianie utworu i zamknięciu okna, a w trakcie grania dodatkowo co 10 s, także przy zminimalizowanym oknie (decyzja 25: po awarii lub zaniku prądu Lama wraca prawie co do sekundy; takie rzadkie budzenie na zapis jest dozwolone, „zero timerów” z §10 dotyczy przerysowywania).
- Shuffle i repeat (wyłączony / cała lista / jeden utwór).
- **Zniknięte pliki:** wpis wyszarzony, przy odtwarzaniu pomijany bez komunikatu. Gdy plik wróci, wpis sam znów jest aktywny (do 5 s). Kiedy Lama zauważa zniknięcie: decyzja 42.
- Wpisy sieciowe (strumienie, Suno, radio) w tym samym `.m3u8`. Format wpisu Suno: §11.

## 8. Przyciski (semantyka Winampa)

| Przycisk | Zachowanie |
|---|---|
| Prev | > 5 s: do 0:00; ≤ 5 s: poprzedni utwór (szczegóły niżej) |
| Play | gdy gra: **od początku utworu**; gdy pauza lub stop: graj |
| Pause | przełącza pauzę |
| Stop | zatrzymuje i przewija do 0:00 |
| Next | następny utwór |

- Kliknięcie w czas przełącza **upłynięty / pozostały**.
- **Skróty klawiaturowe** (decyzja), działają w każdym z okien apki: **Z** = prev, **X** = play, **C** = pause, **V** = stop, **B** = next, **spacja** = pauza/wznów, **strzałki ←/→** = przewijanie ±5 s. Poza oknem działają klawisze multimedialne (§9).

### Logika „poprzedniego” (wszystkie źródła: przycisk, klawisz multimedialny, nakładka Windowsa)

Własna implementacja (nie ma Media3), z testami jednostkowymi dla 5 przypadków:
1. Pozycja > 5 s → 0:00.
2. Pozycja ≤ 5 s → poprzedni utwór.
3. Pierwszy utwór, ≤ 5 s, repeat wyłączony → 0:00.
4. Pierwszy utwór, ≤ 5 s, repeat listy włączony → ostatni utwór.
5. Shuffle włączony → cofa się w kolejności przetasowanej, nie z listy.

## 9. Integracja z Windowsem

- **Nakładka multimediów i klawisze multimedialne** przez System Media Transport Controls (`souvlaki`): tytuł, wykonawca (bez okładki, decyzja 54), prev / play-pause / next. **Sprawdzić jako pierwsze zadanie** (decyzja 5).
- **Bez ikony w zasobniku (tray)** (decyzja). Minimalizuj = minimalizuje całą grupę okien na pasek zadań, muzyka gra dalej. **X na odtwarzaczu = zamknięcie apki.** X na EQ, playliście i bibliotece zamyka tylko to okno.
- Pasek zadań: jedna pozycja dla całej apki (okna EQ, playlisty i biblioteki jako okna podrzędne).
- „Otwórz za pomocą”, skojarzenia plików, jedna instancja: **poza v1** (decyzja 3).

## 10. Wygląd

### Układ: cztery okna jak w Winampie (decyzja)

```
┌──────────────────────────────┐ ┌──────────────────────┐
│ ODTWARZACZ                   │ │ BIBLIOTEKA           │
│ przewijany tytuł       3:12  │ │ [szukaj…          ]  │
│ ▁▃▅▇▅▃▁▂▄▆█▆▄▂▁ (słupki)     │ │ [Utwory] [Foldery]   │
│ ━━━━━━━━●────────────        │ │ 01. Utwór            │
│ [⏮][▶][⏸][⏹][⏭]  🔀 🔁      │ │ 02. Utwór            │
│ głośność ━━●── [EQ][PL][BIB] │ │ …                    │
├──────────────────────────────┤ │                      │
│ KOREKTOR (EQ)                │ │                      │
│ preamp | 60 170 310 … 16k    │ │                      │
├──────────────────────────────┤ │                      │
│ PLAYLISTA (gra teraz)        │ │                      │
│ 01. Utwór             3:25   │ │                      │
│ 02. Utwór (gra)       4:01   │ │                      │
└──────────────────────────────┘ └──────────────────────┘
```

1. **Odtwarzacz** (zawsze otwarty): tytuł, czas, wizualizer (słupki częstotliwości), pasek postępu, przyciski, shuffle/repeat, głośność, małe przyciski przełączające pozostałe okna.
2. **Playlista** (bieżąca kolejka), otwierana i zamykana małym przyciskiem na odtwarzaczu. Domyślnie przyklejona pod odtwarzaczem, tej samej szerokości.
3. **Biblioteka**, otwierana przyciskiem na odtwarzaczu. Domyślnie przyklejona z boku, **wysokości odtwarzacza i playlisty razem** (gdy otwarty jest też EQ — razem z nim).
4. **Korektor (EQ)** jako **osobne, czwarte okno** (decyzja), otwierane przyciskiem [EQ] na odtwarzaczu. Domyślnie przyklejone pod odtwarzaczem (nad playlistą), tej samej szerokości. Dokuje się i jedzie z grupą tak samo jak pozostałe.

**Magnetyczne dokowanie jak w oryginalnym Winampie:**
- Okno przesuwane w odległości **15–20 px** (do ustalenia na żywo, wartość w ustawieniach) od krawędzi innego okna albo krawędzi ekranu przykleja się do niej.
- **Przesuwanie odtwarzacza przesuwa całą przyklejoną grupę.** Przesuwanie każdego innego okna odkleja tylko to okno.
- Okna bez systemowych belek tytułowych, z własną cienką belką do przeciągania (tylko wtedy da się zrobić przyklejanie i ruch grupy bez skakania). Do sprawdzenia: wsparcie wielu okien w egui (viewporty) na Windowsie. Jeśli okaże się kulawe, zgłosić przed obejściem.
- Pozycje, rozmiary, przyklejenia i to, które okna są otwarte, zapisywane przy zamknięciu i przywracane przy starcie, z korektą, gdy monitor zniknął.
- Playlistę i bibliotekę da się zmieniać rozmiarem (za lewą, prawą i dolną krawędź oraz dolne rogi; przesuwana krawędź też przykleja się do krawędzi innych okien). **Odtwarzacz (360×172) i EQ (360×120) mają stały rozmiar** (decyzja), w ustawieniach skala całej apki: **1×, 1,25×, 1,5×, 1,75×, 2×**. Grafika rysowana wektorowo albo z zapasem rozdzielczości, żeby przy każdej skali była ostra.
- Skrót do przywrócenia domyślnego ułożenia okien: **Ctrl+0** (jest też w menu).
- **Ustawienia** to menu pod przyciskiem „≡” na belce odtwarzacza (i pod prawym klikiem na belce), bez osobnego okna: urządzenie odtwarzania, rozmiar okien, przyklejanie, język, foldery biblioteki, a pod „Więcej” domyślny układ, kopia ustawień i logi (decyzje 43–45).
- **Urządzenie odtwarzania:** lista z twardym wyborem, przy domyślnym w Windowsie dopisek „(domyślne)” / „(default)”. Lama nigdy sama nie przeskakuje na inne (decyzja 44).

**Playlista:** przeciąganie całego wiersza lewym przyciskiem (zielona linia pokazuje, gdzie wyląduje; decyzja 20.12, zamiast uchwytu `≡`), klik = zaznacz, **dwuklik = graj** (decyzja 20.12: przy zużytej myszce zgubione przeciąganie nie może odpalić utworu), prawy klik = menu (Usuń z kolejki / Usuń zaznaczone, Wyczyść kolejkę, Dodaj do playlisty…). Zaznaczanie wielu pozycji: Ctrl+klik, Shift+klik, Ctrl+A; Delete usuwa zaznaczone; przeciąganie przenosi całe zaznaczenie jednym blokiem (decyzja 37). Przeciąganie z biblioteki do playlisty między oknami.

### Wizualizer

- Tryb główny: **słupki częstotliwości** (decyzja). Drugi tryb: oscyloskop. Kliknięcie przełącza słupki ↔ oscyloskop, bez trybu „wyłączony” (decyzja 30). Pasek 48 px, 12 segmentów, odtwarzacz 360×172.
- Rysowany tylko wtedy, gdy gra muzyka **i** okno jest widoczne. Na pauzie, przy zminimalizowanym oknie i przy trybie „wyłączony”: **zero przerysowań, zero FFT**.

### Kolory, czcionka, język

- Stały ciemny motyw.
- **Paleta: grafit i zielony jak w androidowym playerze** (decyzja). Wartości to propozycje do strojenia na żywym ekranie:

| Element | Kolor |
|---|---|
| Tło | ciemny grafit `#1C1D22` |
| Panele | o ton jaśniejsze `#26272E` |
| Przyciski | średnio ciemnoszare `#4A4B54` |
| Ikony na przyciskach | `#17181C`, z wyraźnym kontrastem do przycisku |
| Tekst listy | zielony winampowy `#00E000` |
| Bieżący utwór | biały |
| Zaznaczenie | granatowe tło `#0A1E5C` |
| Suwaki: zajęta część | ten sam granat co zaznaczenie |
| Wizualizer | zielony z przejściem w żółty i czerwony u góry słupków, jak w Winampie (decyzja) |

- Czcionka: **Arimo** jak na Androidzie (SIL OFL 1.1), wbudowana w exe; znaki, których nie ma (np. japońskie), z czcionek systemu.
- Przyciski i ikony jak na Androidzie: wypukłe, bez animacji (wciśnięty = odwrócona krawędź), ikony rysowane wektorowo; włączony przełącznik świeci #6CFF6C (decyzja 29).
- Interfejs PL/EN, przełączany w ustawieniach. Wszystkie teksty w jednym pliku tłumaczeń.

### Animacje

- Przewijany tytuł skokowo. Postęp i czas odświeżane raz na sekundę (poza wizualizerem nic nie rysuje się w każdej klatce).
- Bez animacji przejść i wysuwania paneli; animacje egui wyłączone w całości, okna rysowane bez czekania na vsync (decyzja 36: inaczej okno odtwarzacza przycinało przy ruchu kursora po innych oknach). Okno odtwarzacza ma pierwszeństwo rysowania przed pozostałymi (decyzja 38).
- **Gdy okno jest niewidoczne: zero timerów, zero przerysowań.**

## 11. Sieć (po v1)

Kolejność wydań (decyzja): **v1 lokalnie → v1.1 radio internetowe (i zdalne pliki) → v1.2 linki Suno.**

**v1 działa wyłącznie lokalnie.** Sieć jest dozwolona w kolejnych wersjach (decyzja 7), ale **tylko na wyraźne polecenie właściciela**. Bez telemetrii i automatycznych aktualizacji. Architektura v1 ma przewidywać źródło typu „strumień”, żeby dołożenie sieci nie wymagało przebudowy.

### Suno (v1.2)

- Wklejenie linku (`suno.com/song/<uuid>` albo krótkiego `suno.com/s/...`) lub przeciągnięcie go do okna dodaje utwór do kolejki.
- **Gra oficjalny odtwarzacz Suno** (`suno.com/embed/<id>`) w niewidocznym oknie przeglądarki (WebView2), niesłyszalnie cicho; Lama bierze jego dźwięk na żywo i prowadzi przez korektor do głośników (decyzja 54). Adresów plików Suno nie szukamy: są chronione, a zabezpieczeń nie obchodzimy.
- **Dźwięk tylko przepływa. Bez zapisu, bez cache'u, bez „zapisz offline”** (decyzja).
- Jeśli utwór jest w bibliotece (plik pobrany z Suno ma w tagach identyfikator), gra z dysku.
- Tylko utwory publiczne i udostępnione linkiem. **Bez logowania i bez ciasteczek konta.**
- Tytuł, autor i długość pojawiają się przy pierwszym graniu.
- Wpis w `.m3u8`: oryginalny link.
- Pojedyncze utwory; listy Suno nie są obsługiwane. „Otwórz w Suno” w menu utworu. Bez okładek (decyzja).

### Radio i zdalne pliki (v1.1)

- Zdalne pliki: bezpośredni URL do pliku audio (HTTP/HTTPS).
- Radio internetowe: strumienie Icecast/Shoutcast (MP3, AAC, FLAC) i HLS (`.m3u8`), tytuł bieżącego utworu z metadanych ICY, import `.pls` i `.m3u`.
- Adres dodaje się przez „Lista” → „Dodaj adres…”, wklejeniem (**Ctrl+V**) albo przeciągnięciem linku z przeglądarki; dodanie samo nie łączy z siecią (decyzja 52).
- Radio w v1.1 (decyzja). Zdalne pliki (gołe URL-e do plików audio) technicznie to ta sama ścieżka strumienia, więc wchodzą w tym samym wydaniu.
- Po zerwaniu Lama sama łączy się ponownie (coraz rzadziej, przez 5 minut); w tym czasie widać „łączenie…”, a okno działa normalnie. Potem staje z komunikatem, nie przeskakuje na inną muzykę (decyzja 51).
- Zakładka „Radio” (decyzja 53): dodawanie, zmiana nazwy i adresu, usuwanie, własna kolejność; dwuklik gra. Stacje są w kopii ustawień.
- Zachowanie (decyzja 49): własna lista stacji w zakładce „Radio” biblioteki; po pauzie radio wraca do „na żywo”; zamiast paska postępu „NA ŻYWO” i czas słuchania; łączenie z siecią tylko po „Graj”.

## 12. Pomiary zamiast zgadywania

- RAM i CPU w Menedżerze zadań: bezczynność, odtwarzanie z EQ i bez, z wizualizerem i bez, okno zminimalizowane.
- Zimny start: czas od uruchomienia do pierwszej klatki.
- Biblioteka: czas pierwszego skanowania i ponownego otwarcia przy kilkudziesięciu tysiącach plików.
- Wyniki w `NOTES.md` przy każdej większej zmianie.

## 13. Zakres v1

**W v1 (tylko lokalnie):** odtwarzanie „wszystkiego, co się da” przez FFmpeg (§4), semantyka Winampa, ciągły strumień (§5), EQ z presetami, cztery dokowane okna (odtwarzacz, EQ, playlista, biblioteka), własna głośność, biblioteka ze skanowaniem i obserwowaniem folderów, playlisty `.m3u8` i przeciąganie, przywracanie stanu, wizualizer, nakładka Windowsa i klawisze multimedialne, PL/EN, log awarii, kopia ustawień.

**v1.1:** radio internetowe i zdalne pliki. **v1.2:** linki Suno (§11). **Później:** pełne wycinanie ciszy z nagłówków (jeśli nie wejdzie w v1), „Otwórz za pomocą” i jedna instancja, ReplayGain, sleep timer.

**Świadomie poza zakresem:** crossfade, edycja tagów, logowanie do usług.

## 14. Licencja i autorstwo

- **Kod apki: Apache-2.0.** Nagłówek w każdym pliku źródłowym:
  ```
  // SPDX-License-Identifier: Apache-2.0
  // Copyright 2026 Xanetis
  ```
- **Autorstwo (decyzja):** apka podpisana jako **„Xan & Claude”** (ekran „O programie”, właściwości exe). **Prawa autorskie: tylko Xanetis**, bo w prawie UE i polskim twórcą może być wyłącznie człowiek. Claude występuje w uznaniu autorstwa jako wyraźny współtwórca.
- **NOTICE:** Apache-2.0 §4(d) wymaga, by treść pliku NOTICE zostawała w każdej redystrybucji. Tam idzie uznanie autorstwa („Made by Xan & Claude. Copyright 2026 Xanetis. Developed with substantial help from Claude (Anthropic).”), lista komponentów zewnętrznych i notki o znakach towarowych (Anthropic/Claude, Microsoft/Windows, Winamp).
- Ekran „O programie” z logo (decyzja 55), treścią NOTICE i listą licencji (generowaną przez `tools/licenses.py`, decyzja 46).
- **Nazwa: Lama** (decyzja), pisownia polska. „Llama” odpada: to nazwa modeli AI Mety, a do tego istnieje już odtwarzacz „Llama” (klient Jellyfina z 2023). Bez „Winamp” w nazwie i ikonie (zastrzeżony znak towarowy). Lama w ikonie to puszczenie oka, nie kopia winampowej grafiki.
- **Cel praw autorskich (właściciel):** każdy fork musi wspominać o autorach. Apache-2.0 §4(d) to załatwia: kto rozpowszechnia pochodną wersję, musi zachować treść NOTICE (w pliku NOTICE, w dokumentacji albo na ekranie programu).
- **FFmpeg (LGPL-2.1+; używany build BtbN „lgpl” ma `--enable-version3`, czyli LGPL-3.0, co dla Apache-2.0 przy linkowaniu dynamicznym niczego nie zmienia)**: dołączony jako osobne DLL-e (build LGPL, bez `--enable-gpl` i `--enable-nonfree`), żeby kod apki mógł zostać na Apache-2.0. Obowiązki: tekst LGPL w `licenses/`, informacja w NOTICE i „O programie”, skąd pochodzi build i gdzie jest jego kod źródłowy, oraz możliwość podmiany DLL-i przez użytkownika (wystarczy, że leżą obok exe). Apka przestaje być jednym plikiem: exe + folder z DLL-ami.
- Exe niepodpisany. U innych SmartScreen pokaże ostrzeżenie i to jest akceptowalne.

| Plik | Zawartość |
|---|---|
| `LICENSE` | pełny tekst Apache-2.0 |
| `NOTICE` | uznanie autorstwa, komponenty zewnętrzne, znaki towarowe |
| `licenses/` | pełne teksty licencji zależności, czcionek, FFmpeg-a i bibliotek wbudowanych w jego DLL-e |
| `README.md` | opis, budowanie, uznanie autorstwa |

## 15. Drobiazgi

- **Log awarii:** hook na panikę zapisuje do pliku (data, wersja, stos wywołań). Ostatnie ~10 plików. Przycisk „Pokaż logi” otwiera folder.
- **Kopia ustawień:** eksport/import presetów EQ, playlist, listy folderów biblioteki, kolejki i ustawień do jednego `.zip`. Przywrócenie uruchamia Lamę ponownie (decyzja 45).
- **Wersja dev obok release'owej:** osobny folder danych (`Lama DEV`), wyraźny znaczek w tytule okna.

## 16. Do ustalenia (zbiorczo)

- ~~Ikona~~ — gotowa (decyzja 32): zielona lama na grafitowym kwadracie, ostre rogi, bez przezroczystości (`assets/icon/`, opis w `IKONA.txt`).
- ~~Cache Suno~~ — nie będzie (decyzja 54).
