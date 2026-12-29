# Lama (odtwarzacz muzyki na Windowsa): notatki robocze

Żywy dokument: decyzje, architektura, stan prac, zadania, pomiary. Specyfikacja
jest w `SPEC.md`. Nieaktualne wpisy się nadpisuje, nie dopisuje obok.
Ostatnia duża aktualizacja: **29.12.2026**.

## Stan

Wersja **1.2.0-alpha**: pełny odtwarzacz (cztery dokowane okna, kolejka,
playlisty, biblioteka, korektor, wizualizer, ustawienia PL/EN), radio i zdalne
pliki oraz linki Suno (alfa). Co jeszcze jest do sprawdzenia, mówią rozdziały
„Do zrobienia” i „Znane problemy”.

Budowanie i testy opisują `docs/BUDOWANIE.md` i `AGENTS.md`.

## Decyzje

Numeracja ciągła; pozycje zastąpione późniejszymi są oznaczone.

1. **Przerwy między utworami:** ciągły strumień PCM — dekoder otwiera następny utwór przed końcem bieżącego i dokleja próbki (praktycznie pełny gapless; FFmpeg sam wycina ciszę z nagłówków LAME). *(Pierwotnie „dwa tory odtwarzania” — zastąpione przez to, co okazało się prostsze i lepsze.)*
2. **Biblioteka:** apka sama skanuje wskazane foldery i dyski. Przeciąganie z biblioteki do playlisty i z Eksploratora do apki.
3. **„Otwórz za pomocą” / jedna instancja:** poza v1.
4. **Głośność:** własna w programie, krzywa logarytmiczna, nie systemowa.
5. **Nakładka multimediów Windowsa + klawisze multimedialne:** tak.
6. **Wygląd:** jak player z Androida (grafit + zieleń), plus pasek wizualizera.
7. **Sieć:** dozwolona, ale dopiero od v1.1 i tylko na polecenie właściciela.
8. **Licencja:** Apache-2.0. Exe bez podpisu.
9. **Technologia:** Rust, egui/eframe, cpal, FFmpeg. Neutralino odpada.
10. **Paleta:** grafit i zielony („klasyka zobowiązuje”).
11. **EQ:** osobne, czwarte okno, dokowane jak reszta.
12. **v1 tylko lokalnie;** zagrać każdy plik audio, jaki się da (FFmpeg).
13. **FFmpeg jedynym dekoderem** (bez symphonii).
14. **Wydania:** v1 lokalnie → v1.1 radio + zdalne pliki → v1.2 linki Suno.
15. **Cztery okna jak w Winampie** z magnetycznym dokowaniem (próg 15–20 px, domyślnie 18).
16. **Autorstwo:** „Xan & Claude”, copyright tylko Xanetis z adnotacją o pomocy Claude; NOTICE (Apache-2.0 §4(d)).
17. **Nazwa: Lama** („Llama” zajęta).
18. **Drobne:** stały rozmiar odtwarzacza i EQ + skala 1/1,25/1,5/1,75/2×; skróty Z X C V B, spacja, ←/→; bez traya (minimalizuj = na pasek zadań, X na odtwarzaczu = zamknij apkę); wyszukiwarka w bibliotece w v1; tylko muzyka (zero funkcji wideo); wizualizer zielony → żółty → czerwony.
19. **Cztery okna** potwierdzone (SPEC §13 poprawiony).
20. **Bufor audio ~100 ms** — EQ reaguje z takim opóźnieniem i to jest OK.
21. **Kopie na GitHubie:** repozytorium `lama`.
22. **FFmpeg „podłącz i graj”:** gotowe DLL-e LGPL, nikt w nich nie grzebie. Licencja nakładki `ffmpeg-next` (WTFPL) dopuszczona.
23. **`windows-sys` dopuszczony:** kursor, okno-właściciel, monitory, DWM.
24. **Playlista:** klik = zaznacz, **dwuklik = graj** (zużyta myszka nie odpala utworu przy zgubionym przeciąganiu); przeciąganie całego wiersza (bez uchwytu `≡`).
25. **Zapis pozycji co 10 s podczas grania** (też zminimalizowane). Miarą wydajności jest Intel Atom 2c/2t na jednym rdzeniu.
26. **`lama.exe` startuje dwuklikiem** — `build.rs` kopiuje DLL-e FFmpeg-a obok exe.
27. **Przewijanie zachowuje stan:** gra → gra dalej od nowego miejsca; pauza → zostaje na pauzie; stop → tylko ustawia, skąd ruszy „graj”. Dotyczy paska, strzałek i kafelka Windowsa.
28. **Bez okna konsoli** w każdej wersji.
29. **Wygląd przycisków jak na Androidzie:** proste ikony „jak klawisze starego hi-fi”, bez animacji. Czcionka Arimo.
30. **Wizualizer:** tylko słupki ↔ oscyloskop; odtwarzacz 360×172 (o ~15% wyższy), pasek 48 px, 12 segmentów; oscyloskop z auto-wzmocnieniem. **Oszczędzanie CPU nie jest celem samym w sobie** (4c/4t to dziś norma), ale bez marnotrawstwa.
31. **Korektor:** skrajne pasma (60 Hz, 16 kHz) to półki, reszta dzwony; przedwzmacniacz + łagodny ogranicznik od −1 dBFS; presety wbudowane + własne.
32. **Ikona:** od Xana (wygenerowana według `IKONA.txt`): pełny kwadrat, ostre rogi, bez przezroczystości — klimat Win98.
33. **Kafelek „Unknown app” w nakładce Windowsa:** na później (wymaga rejestracji apki w systemie — patrz „Do decyzji”).
34. **Lista presetów korektora zostaje z przewijaniem** (bez strzałek „◀ ▶”). Jeśli ktoś będzie marudził — dłuższa rozwijana lista.
35. **Biblioteka** (propozycje Claude, **zatwierdzone przez Xana 20.12**):
    - **dwuklik na utworze = dodaj na koniec kolejki i graj** (nie czyści kolejki); dwuklik na folderze = rozwiń/zwiń;
    - **folder przeciągnięty z Eksploratora na okno biblioteki = nowy folder biblioteki** (pliki dalej idą do kolejki); na innych oknach jak dotąd — do kolejki;
    - plik **usunięty** z dostępnego folderu znika z biblioteki; folder/dysk **niedostępny** (odłączony) — jego utwory zostają wyszarzone, wracają same;
    - pliki nieczytelne (np. `.mp3`, który nie jest dźwiękiem) — wyszarzone; dodawanie do kolejki pomija wyszarzone;
    - foldery systemowe pomijane po nazwie (`Windows`, `Program Files`, `ProgramData`, `AppData`, `System Volume Information`, `$…`, `.…` itd.) i bez wchodzenia w skróty/junction;
    - okno wyboru folderu: systemowe „Przeglądaj w poszukiwaniu folderu” (`SHBrowseForFolderW` z `windows-sys`, styl Win98 z polem do wpisania ścieżki) — bez nowego crate'a.
36. **Bez animacji egui i bez vsync** (naprawa „zamrażania” wizualizera przy przesuwaniu kursora po oknach — patrz „Pułapki”). `LAMA_PRESENT=vsync` przywraca vsync do porównań.
37. **Zaznaczanie w listach jak w Eksploratorze:** klik, Ctrl+klik, Shift+klik, Ctrl+A — w playliście i bibliotece. Playlista: Delete i „Usuń zaznaczone (n)” w menu, przeciąganie przenosi całe zaznaczenie jednym blokiem (kolejność zachowana).
38. **Odtwarzacz rysuje się pierwszy:** zanim playlista, korektor albo biblioteka obsłuży swoje `WM_PAINT`, najpierw rysuje się okno odtwarzacza, jeśli jego klatka już czeka (`win32::paint_first`, podpinane w `chrome::setup_children`). Zatwierdzone przez Xana na żywo 29.12.
39. **Pilnowanie folderów biblioteki** (propozycja Claude, 29.12): zmiany na dysku widać po ~1 s bez „Skanuj ponownie”. **Dyski USB nie są pilnowane na bieżąco** — otwarty uchwyt blokowałby „Bezpieczne usuwanie sprzętu”; Lama sprawdza tylko co 5 s, czy dysk jest, a po podłączeniu skanuje go od nowa (zmiany na podłączonym USB: „Skanuj ponownie”).
40. **Shuffle a dodawanie** (29.12): „Graj następny” i upuszczenie w środek listy grają zaraz po bieżącym **w kolejności zaznaczenia** (wcześniej wychodziły od tyłu); dodane na koniec mieszają się losowo z tym, co jeszcze nie grało.

41. **Playlisty jako pliki** (propozycja Claude, 29.12):
    - „Lista” na dole playlisty (też prawy klik na pustym miejscu, Ctrl+O, Ctrl+S) + obok liczba utworów i łączny czas;
    - **otwarcie zastępuje kolejkę**; jeśli coś grało, od razu gra nowa playlista, jeśli nie — czeka na pierwszym utworze. Pusta/zepsuta playlista kolejki nie rusza;
    - playlista upuszczona z Eksploratora **dokłada** swoje utwory do kolejki;
    - „Dodaj do playlisty” podsuwa 8 ostatnio używanych plików i „Inna lub nowa…”; dopisuje na koniec pliku i nie rusza reszty; nie sprawdza powtórek;
    - ścieżki do plików leżących w folderze playlisty (i niżej) są względne, pozostałe pełne;
    - stare `.m3u` w kodowaniu Windowsa są czytane, ale nic się do nich nie dopisuje (trzeba zapisać jako `.m3u8`); adresy sieciowe są pomijane z komunikatem (do v1.1).

42. **Zniknięte pliki w kolejce** (propozycja Claude, 29.12):
    - **powrót** wyszarzonego wpisu: sam, do 5 s (sprawdzane są tylko wyszarzone; gdy ich nie ma, wątek śpi);
    - **zniknięcie**: w folderach biblioteki po 1–3 s; poza nimi, gdy okno Lamy dostanie fokus, wjedzie na nie kursor albo gdy przychodzi kolej na ten utwór. Bez stałego odpytywania całej kolejki;
    - przy graniu brakujące pliki są pomijane bez próby otwierania, więc wyjęty dysk z setkami utworów nie zatrzymuje muzyki;
    - plik uszkodzony (jest, ale nie gra) jest próbowany ponownie dopiero, gdy się zmieni — dotyczy też pliku w trakcie kopiowania.

43. **Ustawienia w menu, nie w piątym oknie** (propozycja Claude, 29.12):
    - przycisk „≡” na belce odtwarzacza albo prawy klik na belce, jak w Winampie;
    - **zmiana skali zachowuje układ:** odtwarzacz stoi w miejscu, przyklejone okna jadą z nim, luźne zostają tam, gdzie były; rozmiary rosną proporcjonalnie. Gdy przyklejona grupa wystaje za ekran, a się na nim mieści, jest dosuwana;
    - przyklejanie: wyłączone, 10, 15, 18 (domyślnie), 22, 30 px;
    - **Ctrl+0** = domyślny układ okien (dosunięty tak, żeby mieścił się na ekranie);
    - język: przy pierwszym uruchomieniu polski, gdy Windows albo jego format regionalny jest polski, inaczej angielski; kto używał Lamy wcześniej, zostaje przy polskim. Zmiana działa od razu, bez restartu.

44. **Urządzenie odtwarzania to twardy wybór z listy** (decyzja Xana, 29.12: „tylko tyle, nic więcej nie trzeba”):
    - ≡ → „Urządzenie odtwarzania…”; przy domyślnym urządzeniu Windowsa dopisek „(domyślne)”, jest też pierwsze na liście;
    - Lama **nigdy sama nie zmienia urządzenia**. Kto nic nie wybrał, gra na tym, które było domyślne w chwili startu;
    - wybór innego w trakcie grania: muzyka idzie dalej od tego samego miejsca, pauza zostaje pauzą;
    - gdy urządzenie zniknie: stop z zapamiętaną pozycją i czerwony napis; „Graj” próbuje to samo urządzenie jeszcze raz;
    - lista zastępuje treść menu po kliknięciu, a nie jest podmenu: nazwy są szerokie jak okno, więc podmenu otwierało się pod kursorem i klik wybierał urządzenie. Przez 0,4 s po otwarciu kliknięcia nic nie wybierają (zużyta mysz klika podwójnie).
45. **Awarie i kopia ustawień** (propozycja Claude, 29.12):
    - log powstaje tylko, gdy jest co zapisać: jeden plik na uruchomienie, 10 ostatnich, do 1000 wpisów. Trafiają tam awarie ze stosem wywołań, pliki nie do odtworzenia i kłopoty z dźwiękiem. Zostaje na komputerze;
    - awaria w wątku okien = komunikat i koniec programu; w wątku pobocznym = tylko wpis;
    - kopia `.zip`: `stan.json`, kolejka i playlisty z listy „Ostatnie” (bez muzyki). Przywrócenie pyta o zgodę, odkłada obecny stan do `przed przywróceniem.zip` w folderze danych i uruchamia Lamę ponownie. Istniejących playlist nie rusza, brakujące odtwarza (a gdy nie ma ich folderu — w `playlisty` w folderze danych). Urządzenie audio z innego komputera jest pomijane;
    - zip własny, bez kompresji (ok. 150 linii zamiast nowej zależności); archiwum przepakowane innym programem nie zostanie przyjęte.

46. **„O programie” i licencje** (propozycja Claude, 29.12):
    - strona w menu, jak lista urządzeń, bez osobnego okna: ikona, wersja, autorzy, treść NOTICE i lista pakietów; teksty prawne po angielsku w obu językach. „Pełne teksty licencji” otwiera folder `licenses` obok exe;
    - dźwięk systemowy przy komunikacie o awarii **zostaje** (decyzja Xana, 29.12);
    - zamiast `cargo-about` własny skrypt `tools/licenses.py` (nic do instalowania, wszystko z dysku). **Uruchomić po każdej zmianie zależności, Rusta albo FFmpeg-a**; o zapomnianej zmianie zależności przypomina test `components_are_those_in_use`;
    - `build.rs` kładzie `LICENSE`, `NOTICE` i `licenses/` obok `lama.exe`.

47. **Rysowanie przez DirectX 12, oszczędnie** (Claude, 29.12, po pomiarach):
    - DirectX 12 zamiast Vulkana: jest w każdym Windowsie 10/11 (bez sterownika karty rysuje procesor) i omija nakładki Vulkana innych programów (potrafią się podpiąć pod każdy program);
    - małe bloki pamięci karty (`MemoryHints::MemoryUsage`); domyślne, jak dla gier, rezerwowały ~350 MB;
    - kompilator shaderów z Windowsa (`Fxc`). Domyślnie wgpu bierze pierwszy `dxcompiler.dll` z `PATH` i nie wstaje, gdy brak przy nim `dxil.dll` (np. po zainstalowaniu Vulkan SDK);
    - na laptopach z dwiema kartami prosi o oszczędną (niesprawdzone, brak takiego sprzętu);
    - `WGPU_BACKEND=vulkan` lub `opengl` przywraca inne sposoby do porównań.

48. **Paczka przenośna** (Claude, 29.12):
    - `python tools/package.py` buduje release i składa `dist/Lama-<wersja>/` oraz `.zip` (poza gitem): exe, 4 DLL-e, `LICENSE`, `NOTICE`, `licenses/`, `README.txt` (PL + EN, źródło w `package/`). Skrypt przerywa, gdy któryś plik potrzebuje DLL-a spoza Windowsa;
    - biblioteka C Microsoftu wbudowana w exe (`crt-static` w `.cargo/config.toml`): `VCRUNTIME140.dll` nie ma w świeżym Windowsie, więc bez tego Lama by na nim nie wstała;
    - wersja debug ma czerwony znaczek „DEV” na belce i tytuł „Lama DEV” na pasku zadań;
    - ścieżki z komputera, na którym powstaje paczka, są usuwane z exe (`--remap-path-prefix`), a skrypt sprawdza, czy żadna nie została;
    - numer wersji tylko w `Cargo.toml`.

49. **Radio i zdalne pliki, v1.1** (Xan zaakceptował całość, 29.12):
    - stacje: zakładka „Radio” w oknie biblioteki, własna lista, bez katalogu stacji z internetu i bez piątego okna;
    - pauza na radiu: po wznowieniu to, co leci na żywo (bez cofania);
    - przy stacji zamiast paska postępu „NA ŻYWO” i czas słuchania, tytuł utworu w zwykłym miejscu;
    - Lama łączy się z siecią dopiero po „Graj” na stacji lub adresie, nigdy sama, także przy starcie;
    - na stacjach testowych bez disco polo.
50. **Strumienie: wnioski z próby** (`examples/spike_radio.rs`, `tools/bad_radio.py` = lokalna stacja z awariami, 29.12):
    - wystarcza FFmpeg, bez nowych zależności: HTTPS, przekierowania, MP3, AAC, FLAC, HLS (`.m3u8`), tytuły ICY (`StreamTitle` w metadanych kontenera);
    - 7 z 7 prawdziwych stacji: dźwięk po 0,3–1,3 s, przez 45 s ani razu nie zabrakło danych (HLS: 0,8–1,8 s);
    - stacje wysyłają od razu 3–16 s na zapas → **tytuł przychodzi przed dźwiękiem** i musi być przypięty do miejsca w strumieniu, jak zmiana utworu w `Timeline`;
    - czytanie w osobnym wątku, z zapasem do ~20 s; otwieranie bywa długie (archive.org ~10 s);
    - „Stop” przerywa czekanie po najwyżej ~0,1 s (`input_with_interrupt_and_dictionary`), cisza na łączu kończy się po `rw_timeout`;
    - ponowne łączenie robimy sami (otwarcie od nowa po 1, 2, 4, 8 s…): FFmpeg poddaje się przy błędzie 503 i spóźnia tytuł;
    - `.pls` i `.m3u` FFmpeg nie otworzy, trzeba je pobrać i przeczytać samemu; błędy FFmpeg-a są ogólnikowe („Input/output error” dla strony WWW i dla nieistniejącego adresu), więc komunikaty też nasze.
51. **Strumień w silniku** (`audio/remote.rs`, 29.12):
    - adres sieciowy to zwykły wpis kolejki (`path` = `http(s)://…`, sprawdza `is_address`); inne schematy (mms, rtsp) są pomijane z komunikatem;
    - wątek `lama-net` na połączenie: otwiera, czyta, dekoduje, trzyma do 15 s dźwięku (~5,5 MB); start od 1 s zapasu, po wyczerpaniu od 3 s; w tym czasie „łączenie…”;
    - ponowne łączenie po 1, 2, 4, 8 s, dalej co 15 s, przez 5 minut; adres, który nigdy nie zagrał: 3 próby, a przy 404 / odmowie / nie-muzyce od razu komunikat;
    - gdy zawiedzie adres włączony ręcznie albo grająca stacja, Lama staje z komunikatem na czerwono w miejscu tytułu (nie przeskakuje na inną muzykę); adres, na który kolejka trafiła sama, jest pomijany; adresy nigdy nie szarzeją;
    - pauza na radiu rozłącza, wznowienie łączy od nowa, czas słuchania liczy dalej; po restarcie programu od zera;
    - zdalny plik po zerwaniu wraca do tego samego miejsca; **przewijanie to nowe połączenie** (szybki serwer: ułamek sekundy, archive.org: ~10 s) — do poprawy, jeśli będzie przeszkadzać;
    - nazwa stacji trafia do kolejki z nagłówka `icy-name`, chyba że playlista ma własną;
    - w logu adresy bez haseł i kluczy (`without_secrets`).
52. **Dodawanie adresów** (29.12):
    - trzy drogi: „Lista” → „Dodaj adres…” (pole w miejscu paska stanu playlisty, bez piątego okna), **Ctrl+V** w dowolnym oknie (poza polem tekstowym) i przeciągnięcie linku z przeglądarki; w polu wystarczy `radio.pl:8000/live`, Lama dopisze `http://`;
    - samo dodanie niczego nie łączy i nie gra, także na pustej kolejce (decyzja 49);
    - `.pls` i `.m3u` **z dysku** dają tyle wpisów, ile mają adresów; **z sieci** adres listy zostaje jednym wpisem, a Lama zagląda do niej przy „Graj”: adresy w środku to zwykle zapasowe serwery tej samej stacji, próbowane po kolei. Rozpoznawane też bez końcówki (`…/listen?id=3`) i lista w liście (do 3). Ścieżki do plików na dysku w liście z sieci są pomijane;
    - `.pls` jest tylko czytany, zapis zawsze `.m3u8`; skróty internetowe `.url` z pulpitu też działają;
    - winit przyjmuje przy upuszczaniu tylko pliki, dlatego Lama podmienia jego odbiornik na własny (`drop_target.rs`). Po aktualizacji winit sprawdzić, czy nadal zwalnia odbiornik przy zamykaniu okna. Upuszczone rzeczy idą przez kanał, bo przychodzą w środku obsługi komunikatów Windowsa, gdzie nie wolno czekać na blokadę.
53. **Zakładka „Radio”** (29.12):
    - trzeci widok biblioteki, obok „Utwory” i „Foldery”; działa też bez folderów z muzyką. Wspólna wyszukiwarka filtruje stacje;
    - dodawanie: „Dodaj stację…” (adres i nazwa), Ctrl+V lub upuszczenie linku / `.pls` / `.m3u8` na bibliotekę, **gdy widać stacje** (inaczej trafiają do kolejki), oraz „Dodaj do radia” w menu wpisu playlisty. Ten sam adres nie wejdzie drugi raz;
    - nazwa pusta = Lama wpisze tę, którą poda stacja przy pierwszym graniu; własnej nie zmienia. Zmiana nazwy działa też na wpisy w kolejce;
    - dwuklik gra; stacja, która już jest w kolejce, **nie jest dopisywana drugi raz** (inaczej skakanie po stacjach zaśmiecałoby kolejkę). Przeciągnięcie na playlistę dopisuje zawsze;
    - kolejność własna: przeciąganie w obrębie listy (nie przy wpisanym filtrze), przy górnej i dolnej krawędzi lista sama się przewija; Delete usuwa zaznaczone, bez pytania;
    - zapis w `stan.json` (`stations`), więc stacje są też w kopii ustawień. Otwarta zakładka to osobne pole `library_radio`, nie nowa wartość `View`: wersja 1.0 nie znałaby jej i odrzuciłaby całe ustawienia.
54. **Linki Suno** (29.12, `audio/suno.rs` + `audio/suno.js`; decyzja Xana: „To ma grać a nie być stacją do chomikowania”):
    - gra oficjalny odtwarzacz `suno.com/embed/<id>` w oknie WebView2, którego nigdy nie widać, 10 000 razy ciszej (−80 dB). Windows oddaje dźwięk tylko tej przeglądarki (WASAPI process loopback), Lama wzmacnia go i wpuszcza tą samą drogą co radio (`Remote`): korektor, wizualizer, urządzenie wybrane w Lamie;
    - **dźwięk nigdy nie trafia do pliku**, niczego nie odszyfrowujemy, bez logowania; przeglądarka działa w trybie prywatnym. Jej folder `suno` leży w danych Lamy;
    - `suno.js` działa na stronie jak pilot: start od wskazanego miejsca, pauza, koniec. Odbiera stronie jej własne przewijanie na zero i zapętlanie. Jeśli Suno przebuduje odtwarzacz, to jest miejsce do poprawki;
    - jedna przeglądarka na raz (wątek `lama-suno`), zostaje na następny utwór i znika 20 s po ostatnim. Pierwszy dźwięk po ~3 s, następny utwór lub przewinięcie w tym samym utworze po ~0,5–2 s;
    - na pauzie przeglądarka staje, gdy zapas dojdzie do 2,5 s;
    - **utwór z dysku ma pierwszeństwo:** pliki z Suno mają w tagu `comment` identyfikator z linku; biblioteka go zapamiętuje (indeks w wersji 2, pierwszy skan czyta tagi jeszcze raz). Z kilku plików tego samego utworu grany jest najnowszy. Wtedy sieć i przeglądarka nie są potrzebne;
    - w menu utworu na playliście „Otwórz w Suno”;
    - **okładek nie będzie**, nigdzie w Lamie (decyzja Xana: Winamp 2.9 też ich nie miał);
    - próby 29.12 (cała Lama, głośność 0, ciche urządzenie): utwór 6:27 od początku do końca z korektorem bez żadnej przerwy w dźwięku, potem sam następny; pauza, przewijanie, szybkie przeskakiwanie, nieistniejący utwór i krótki link (komunikat), plik z dysku zamiast sieci; po zamknięciu nie zostaje żaden proces przeglądarki. Lama 57 MB, przeglądarka dodatkowo ok. 150 MB (na początku utworu do 250), 7 procesów;
    - znalezione przy tym: strona o tym samym adresie z innym `#…` się nie przeładowuje, więc `suno.js` słucha `hashchange`; koniec porzuconego ładowania nie może uchodzić za błąd nowego;
    - do sprawdzania bez Lamy: `cargo run --release --example suno_listen -- ADRES` (tylko poziomy, nigdy dźwięk);
    - nowe zależności: `webview2-com` (MIT) i `windows` (MIT / Apache-2.0, ta sama wersja, którą i tak wciąga `cpal`). Za zgodą Xana.
55. **Logo** (29.12, obrazek Xana): `assets/logo/lama_logo.png` na stronie projektu (README) i zmniejszone w „O programie” (od v1.2, `lama_logo_256.rgba`: surowe piksele, bez dekodera obrazków). Bez znaków Winampa. **Ikona zostaje dotychczasowa**, bo logo jest za szczegółowe na małe rozmiary. Po zmianie obrazka: `ffmpeg -i lama_logo.png -vf scale=256:256:flags=lanczos -pix_fmt rgba -f rawvideo lama_logo_256.rgba`.

## Architektura

### Moduły (`src/`)

| Moduł | Rola |
|---|---|
| `main.rs` | `windows_subsystem = "windows"`, wywołuje `app::run` |
| `app.rs` | stan współdzielony (`State`), akcje (`Action`), okno główne (`LamaApp`), zawartość okien (odtwarzacz, playlista, korektor), skróty, przeciąganie plików, zapis stanu |
| `audio/decode.rs` | jeden otwarty plik: FFmpeg demux + dekodowanie + swresample do formatu karty (f32), tagi, przewijanie co do próbki, `probe` (tagi bez dekodowania) |
| `audio/remote.rs` | radio i zdalne pliki: wątek `lama-net` z zapasem dźwięku i ponownym łączeniem |
| `audio/suno.rs`, `suno.js` | linki Suno: ukryta przeglądarka, jej dźwięk na żywo, pilot na stronie (decyzja 54) |
| `audio/devices.rs` | lista urządzeń odtwarzania, szukanie po id |
| `audio/engine.rs` | silnik: wątek dekodera, wywołanie wyjściowe cpal, sesje, pauza, głośność, korektor w dekoderze, próbki dla wizualizera |
| `audio/eq.rs` | korektor: biquady RBJ, presety, ogranicznik |
| `queue.rs` | kolejka: wpisy ze stałym `EntryId`, repeat, shuffle (z zapisywalną kolejnością), semantyka „poprzedni/następny” |
| `tags.rs` | wątek czytania tagów i długości (lofty, zapas: FFmpeg) |
| `library.rs` | biblioteka: ustawienia (foldery, wykluczenia, min. długość), indeks `biblioteka.json`, wątek biblioteki (filtrowanie, sortowanie, drzewo folderów → gotowe wiersze), skaner, `fold` (wyszukiwanie bez polskich znaków) |
| `watch.rs` | pilnowanie folderów biblioteki: `notify`, zbieranie zmian w paczki, dyski USB i odłączone |
| `diag.rs` | diagnostyka pod `LAMA_TRACE` (przerwy między klatkami odtwarzacza, przyczyny przerysowań) |
| `playlist.rs` | pliki `.m3u8`/`.m3u`: czytanie, zapis, dopisywanie; czytanie `.pls`, `.url`, list pobranych z sieci i wpisanych adresów |
| `presence.rs` | pliki kolejki, które znikają i wracają (wątek `lama-presence`) |
| `stations.rs` | lista stacji: dodawanie, zmiana, kolejność |
| `startup.rs` | start: log, język, sprawdzenie DLL-i, komunikaty o awarii |
| `log.rs` | log awarii i kłopotów (`logs` w folderze danych) |
| `backup.rs` | kopia ustawień: zip, zapis i przywracanie |
| `lang.rs` | wszystkie teksty interfejsu, PL i EN obok siebie (brak tłumaczenia = błąd kompilacji); nowe teksty dodawać tylko tu |
| `persist.rs` | `last_queue.m3u8` i `stan.json`, zapis atomowy |
| `media.rs` | nakładka Windowsa (SMTC) przez `souvlaki` |
| `docking.rs` | geometria przyklejania (przesuwanie i rozciąganie) |
| `drop_target.rs` | upuszczanie plików i linków na okna (własny `IDropTarget` w miejsce tego z winit) |
| `win32.rs` | to, czego nie daje eframe: kursor, obszar roboczy monitora, okno-właściciel, wyłączenie animacji DWM |
| `ui/chrome.rs` | 4 okna: własne belki, przeciąganie grupy, rozciąganie, właściciel, skala, zapis/odczyt układu, korekta po zmianie monitora |
| `ui/theme.rs` | paleta, czcionka Arimo, styl egui |
| `ui/icons.rs` | ikony z Androida (wektorowo, siatka 24×24) i wypukły przycisk `classic_button` (z nazwą dla czytników ekranu) |
| `ui/visualizer.rs` | słupki (FFT) i oscyloskop |
| `ui/about.rs` | strona „O programie” w menu |
| `ui/menu.rs` | menu ustawień na belce odtwarzacza |
| `ui/playlists.rs` | menu playlist, okna plików i ich wątki, krótkie komunikaty (`Note`) w paskach stanu |
| `ui/radio_view.rs` | zakładka „Radio”: lista stacji, pola nowej stacji i zmiany |
| `ui/library_view.rs` | okno biblioteki: wyszukiwarka, widoki, zaznaczanie (Ctrl/Shift), menu, opcje folderów, przeciąganie do playlisty |

### Wątki i przepływ dźwięku

- **UI** (główny): egui; okno odtwarzacza (root viewport) posiada silnik i nakładkę; pozostałe okna (deferred viewports) czytają `State` i wrzucają `Action`, które wykonuje okno odtwarzacza. Kolejność blokad: `State` → `Layout`.
- **Dekoder** (`lama-decoder`): kolejka → `Decoder` → resampling → **EQ** → bufor `rtrb` ~100 ms. Następny utwór pyta kolejki (`NextTrack`, po `EntryId`) zawczasu → ciągły strumień.
- **Sieć** (`lama-net`, jeden na połączenie, nikt na niego nie czeka): `Decoder::open_address` → zapas do 15 s → dekoder bierze gotowe próbki (`Remote::next`, czeka najwyżej 20 ms). Tytuły idą w kolejce razem z dźwiękiem i stają się odcinkami `Timeline`. Zerwanie = odrzucenie `Remote`, przerwanie FFmpeg-a przez `interrupt`.
- **Wyjście** (callback cpal, WASAPI współdzielony, f32): kopiuje z bufora, oddaje mono do wizualizera (tylko gdy ktoś patrzy, bez czekania), mnoży przez głośność. **Bez alokacji, blokad i I/O.**
- **Skok** (inny utwór, przewijanie): nowa „sesja” = świeży bufor przekazany do callbacku bez blokad; stary wraca do wątku dekodera i tam jest zwalniany. **Pauza** zatrzymuje strumień karty (zero callbacków). Przewijanie na pauzie dekoduje nowe miejsce do bufora bez startu karty.
- **Tagi** (`lama-tags`): czyta tagi/długość po dodaniu plików; nieczytelny plik → wyszarzony.
- **Biblioteka** (`lama-library`): trzyma indeks, na każdą zmianę zapytania (tekst, widok, sortowanie, rozwinięte foldery) liczy wiersze i publikuje „migawkę” (`Arc`-i: utwory + wiersze); okno tylko rysuje widoczne wiersze. W trakcie skanu przebudowa najwyżej co 400 ms. Indeks zapisywany po skanie i przy zamknięciu.
- **Skaner** (`lama-scan`, jeden na skan; nowszy skan zatrzymuje starszy): najpierw szybki przegląd folderów (lista pojawia się od razu z nazwami plików), potem tagi tylko dla nowych/zmienionych (data modyfikacji + rozmiar).
- **Obecność plików** (`lama-presence`): całą kolejkę przegląda tylko na prośbę (zmiana w folderze biblioteki, nieudane odtworzenie, fokus lub kursor na oknie), najwyżej co 3 s, a po długim przeglądzie odpoczywa 20× dłużej (40 000 plików: 2,2 s, wyjęty dysk: 0,1 s — wersja debug). Wyszarzone sprawdza co 5 s.
- **Strażnik** (`lama-watch`): `notify` na każdym folderze biblioteki; zmiany zbierane, aż ucichną (0,8 s, najdłużej 4 s), potem skan tylko zmienionych plików/folderów. Przepełniony bufor Windowsa → pełny skan. Budzi się co 5 s tylko wtedy, gdy jakiś folder jest na USB albo niedostępny; poza tym śpi.
- **Przeciąganie biblioteka → playlista:** okna to osobne okna systemowe, więc playlista co klatkę publikuje w `State` swoje położenie (`PlaylistGeom`, punkty globalne), a biblioteka przy puszczeniu sprawdza kursor z `GetCursorPos`. Upuszczenie na odtwarzacz = na koniec kolejki.
- **Budzenia:** przy graniu i widocznym oknie zegar co 1 s, wizualizer ~60 kl./s, przewijany tytuł co 0,4 s; zminimalizowane — tylko koniec utworu (nakładka) i zapis pozycji co 10 s, radio co 5 s (każda prośba o odświeżenie w rysowaniu musi sprawdzić `minimized`, inaczej okno kręci się dalej); pauza/stop — nic.

### Zapisywany stan (`%APPDATA%\Lama[ DEV]\`)

- `last_queue.m3u8` — kolejka (UTF-8, `#EXTINF` + `#EXTART`, pełne ścieżki), zapis ~1 s po każdej zmianie.
- `biblioteka.json` — indeks biblioteki (pamięć podręczna; skasowany = zbuduje się od nowa): ścieżka, tagi, długość, data modyfikacji, rozmiar, flagi.
- `stan.json` — język, urządzenie odtwarzania (id i nazwa), głośność, repeat, tryb czasu, tryb wizualizera, korektor (+ własne presety, nazwa presetu), bieżący utwór, pozycja (s), kolejność shuffle, układ okien, skala, próg przyklejania, **biblioteka: foldery, wykluczenia, min. długość, widok, sortowanie**, ostatnie playlisty. Zapis ~1 s po zmianie, przy pauzie/stopie/zmianie utworu, co 10 s przy graniu i przy zamknięciu. Uszkodzony/starszy plik → wartości domyślne / brakujące pola domyślne.
- Po starcie Lama nie gra sama: stoi na zapamiętanym utworze i pozycji („graj” rusza stamtąd).

### Pułapki, na które już wpadliśmy (nie powtarzać)

- **egui 0.38:** `App::ui` zamiast `update`; viewporty dodatkowe jako *deferred*; motyw przez `ctx.set_theme`; `Id::unique` zamiast `Id::new`; `egui::Role` zamiast `WidgetType`.
- **Przeciąganie okien:** egui zgłasza start przeciągania dopiero po progu ruchu → zaczepiać w `press_origin`; ostatni ruch bywa w klatce `drag_stopped` → liczyć też tam; kursor z `GetCursorPos` (pozycja z egui się spóźnia).
- **Okna dodatkowe:** szukane po tytule (`EnumThreadWindows`) — tytuły muszą być unikalne; ponownie otwarte okno = nowe okno systemowe → ustawić od nowa właściciela i wyłączyć animacje DWM (tworzone jako niewidoczne).
- **Tytuły okien dla Windowsa** (`native_title`) są stałe, nietłumaczone: okna potomne znajdujemy po tytule.
- **Najmniejszy rozmiar okna** Windows pamięta w pikselach ze skali, przy której okno powstało → przy zmianie skali wysyłać `MinInnerSize` od nowa.
- **Skala:** `set_zoom_factor` działa od następnej klatki → układ wysyłać, gdy `pixels_per_point` pokaże nową skalę.
- **FFmpeg:** resampler budować z pierwszej ramki (WAV 16-bit/AIFF/WMA mają „nieokreślony” układ kanałów → wpisać ramce domyślny); `ffmpeg-next` alokuje wyjście resamplera za małe przy upsamplingu → liczyć samemu.
- **Ikona okna:** zasób ikony w exe nie trafia na pasek zadań — oknu trzeba ją dać osobno (`with_icon`).
- **Nakładka Windowsa:** klawisze multimedialne idą do sesji, którą Windows uzna za bieżącą (Lama na pauzie obok Chrome'a → klawisze do Chrome'a). Zachowanie systemu.
- **Zamrażanie okna odtwarzacza (20.12):** Windows obsługuje `WM_PAINT` okien podrzędnych (playlista, EQ, biblioteka — leżą wyżej w kolejności okien) przed oknem odtwarzacza. Każde wejście kursora na takie okno odpalało animacje egui (pasek przewijania, podpowiedzi, ~25 klatek), a każda klatka czekała na vsync → odtwarzacz nie dostawał kolejki, po 250 ms eframe robił mu tylko „logikę” bez rysowania. Pomiar (`LAMA_TRACE`, kursor skacze między oknami): max przerwa 1600 ms → po wyłączeniu animacji 230 ms → po wyłączeniu vsync 32 ms. Nie dodawać animacji i nie wracać do vsync bez pomiaru. **Dokończone 29.12:** przy płynnym ruchu myszy eframe przerysowuje okno pod kursorem przy każdym ruchu (~300 razy/s), więc odtwarzacz dalej nie dostawał kolejki; naprawia to `win32::paint_first` (podklasa okien podrzędnych: przy ich `WM_PAINT` najpierw `RedrawWindow(odtwarzacz, RDW_UPDATENOW)`, które rysuje tylko to, co już czeka). Każde nowe okno podrzędne musi przejść przez `setup_children`.
- **Ctrl/Shift w oknach podrzędnych:** egui zna stan modyfikatorów tylko z okna, które miało klawiaturę przy ich wciśnięciu → przy kliknięciach w listach dodatkowo `GetAsyncKeyState` (`chrome::ctrl_shift`).
- **Diagnostyka:** `LAMA_TRACE=<plik>` (moduł `diag.rs`) zapisuje przy zamknięciu przerwy między klatkami odtwarzacza w trakcie grania i przyczyny przerysowań pozostałych okien.
- **Radio na próbę:** `python tools/bad_radio.py <plik.mp3> [port]` (plik musi mieć 128 kb/s, inaczej dźwięku ciągle brakuje) udaje stację, która zrywa, milknie, znika, zwalnia, przekierowuje albo oddaje stronę WWW (mp3 128 kb/s bez nagłówka Xing: `ffmpeg … -b:a 128k -write_xing 0 -id3v2_version 0`). Prawdziwe stacje do testów: SomaFM, Radio Paradise (MP3 i FLAC), FIP (bez tytułów; też HLS), Nowy Świat, 357.
- **Błąd odczytu w `ffmpeg-next`:** `packets()` kończy się tak samo przy końcu pliku i przy błędzie (np. wyjęty pendrive) — nie zapętla się, ale żeby odróżnić zerwanie od końca, trzeba czytać przez `Packet::read`.

## Środowisko i budowanie

- Rust 1.100.1 stable (MSVC) przez rustup (winget); linker i Windows SDK z VS Community 2026.
- LLVM (libclang dla bindgena) przez winget: `C:\Program Files\LLVM\bin`.
- FFmpeg: **BtbN `ffmpeg-n8.1-latest-win64-lgpl-shared-8.1.zip`** (SHA-256 `d1ac6942…6705e`, zgodne z GitHubem) w `third_party/` (poza gitem). Bez `--enable-gpl`/`--enable-nonfree`, z `--enable-version3` → **LGPL-3.0**. `ffmpeg-sys-next` 9.1.1 obsługuje najwyżej FFmpeg 8.1.
- **Po rozpakowaniu FFmpeg-a raz uruchomić `tools/ffmpeg-import-libs.cmd`**: robi pliki `.lib` w formacie Microsoftu (oryginały zostają jako `.lib.orig`, DLL-e nietknięte). Bez tego linker ignoruje `/DELAYLOAD` (ostrzeżenie LNK4199) i przy braku DLL-a widać komunikat Windowsa zamiast naszego. Po zmianie `.lib`: `cargo clean -p ffmpeg-sys-next`.
- Strumień cpal na „urządzeniu domyślnym” umiera, gdy zmieni się urządzenie domyślne w Windowsie, dlatego zawsze otwieramy konkretne urządzenie po id.
- `lama.pdb` obok exe (release też) daje nazwy funkcji i linie w logu awarii; do paczki nie trafia.
- `.cargo/config.toml`: `FFMPEG_DIR`, `LIBCLANG_PATH`, runner `tools/with-ffmpeg.cmd`.
- Runtime: 4 DLL-e `avcodec-62`, `avformat-62`, `avutil-60`, `swresample-6` obok exe.
- `cargo-deny` 0.22.3 zainstalowany; `deny.toml` — lista dozwolonych licencji (z WTFPL), bez wyjątków.
- Licencje: `tools/licenses.py` (z dysku) i, po zmianie FFmpeg-a, `tools/ffmpeg_licenses.py` (z sieci: teksty ~90 bibliotek wbudowanych w DLL-e FFmpeg-a, z oficjalnych repozytoriów, w wersjach użytych przez BtbN) → `licenses/FFmpeg/libraries.txt`. Decyzja Xana 29.12: w paczce mają być pełne teksty wszystkich licencji.
- Pliki testowe: `testdata/` (poza gitem) — 23 pliki wygenerowane FFmpeg-iem (20 formatów, 2 wideo, 1 zepsuty), `testdata/portable/` — test przenośności.

### Zależności (wersje sprawdzone 29.12.2026)

eframe/egui 0.38.1 (bez `default_fonts`, z `system_fonts`; winit 0.30.13), cpal 0.18.2, ffmpeg-next 9.1.0 (`format`, `codec`, `software-resampling`), rtrb 0.4.1, souvlaki 0.9.3, lofty 0.26.0, rustfft 6.4.1, serde 1.0 + serde_json 1.0, windows-sys 0.61.2 (Foundation, Dwm, Gdi, WindowsAndMessaging, Threading, Com, Shell, FileSystem, IO, Ioctl, Security, WindowsProgramming, Controls_Dialogs, Globalization), notify 9.0.1 (bez domyślnych funkcji); od v1.2 webview2-com 0.39.1 i windows 0.62.2 (linki Suno); budowanie: winresource 0.1.34.

## Do zrobienia

- **Linki Suno przed 1.2:** krótki link `suno.com/s/…`, zmiana urządzenia i zerwana sieć w trakcie, kilkanaście utworów pod rząd, Windows 10. Kryterium: każdy przypadek gra albo daje zrozumiały komunikat.
- **Kafelek „Unknown app”:** nazwa w nakładce Windowsa wymaga rejestracji apki w systemie (wpis w rejestrze HKCU z AppUserModelID albo skrót w menu Start), więc apka przestaje być w 100% „bez śladu”. Ewentualnie jako opcja w ustawieniach. Na później.
- Przyciski poprzedni/graj/następny na miniaturze w pasku zadań (`ITaskbarList3`).
- Pomiary: start po restarcie komputera, słabszy sprzęt (Atom), laptop z dwiema kartami.
- „Otwórz za pomocą”, jedna instancja, ReplayGain, sleep timer.

## Linki Suno: co ustalono

- **Pliku prosto ze strony nie gramy:** jego adresy są chronione, a regulamin Suno (od 3.09.2026) zabrania kopiowania inaczej niż przez ich pobieranie, zgrywania strumieni, zbierania danych ze stron automatem i obchodzenia zabezpieczeń.
- **Gra oficjalny odtwarzacz do osadzania** (`suno.com/embed/<id>`), w niewidocznym oknie WebView2, a jego dźwięk przepływa przez korektor na żywo. **Nigdy nie jest zapisywany** i niczego nie odszyfrowujemy.
- Próba: ton 1 kHz puszczony 10 000 razy ciszej (−80 dB) wrócił z dokładnym poziomem, reszta −103 dB (przy −60 dB: −123 dB).
- Okno jest ukryte, ale z `SetIsVisible(true)`: strona oznaczona jako ukryta nie zaczyna grać. Do czasu ściszenia jest wyciszona (`SetIsMuted`), żeby nic nie huknęło.
- Koniec utworu daje zdarzenie `ended`, po którym strona zaczyna od nowa, więc drugi `play` odrzucamy.
- Pliki pobrane z Suno mają w tagu `comment` identyfikator utworu (`made with suno; created=…; id=<uuid>`), MP3 i WAV.
- Oficjalne API (`platform.suno.com`) wymaga logowania; wrócić, gdy się otworzy.

## Znane problemy i rzeczy niesprawdzone

- **CPU przy ruchu myszy:** część przyczyny usunięta 29.12: egui rysowało okno bez przerwy, dopóki mysz ruszała się nad czymś z dymkiem podpowiedzi (w release 13–37% rdzenia, ~300 klatek/s); teraz `show_tooltips_only_when_still = false`, pilnuje tego test w `ui/theme.rs`. Okno pod kursorem nadal rysuje się przy każdym ruchu; po poprawce z prawdziwą myszą nie mierzone.
- Odporność na żywo niesprawdzona: prawdziwe odłączenie słuchawek w trakcie grania, okna wyboru pliku kopii i pytanie o zgodę, przycisk „Pokaż logi”. Paczka na innym komputerze też jeszcze nie.
- Ustawienia na żywo niesprawdzone: skrót Ctrl+0 z klawiatury, drugi monitor, monitor ze skalowaniem Windowsa innym niż 100%.
- Zniknięte pliki na żywo niesprawdzone: prawdziwy pendrive (wyjęcie i podłączenie), dysk sieciowy.
- Playlisty na żywo niesprawdzone: otwarcie w trakcie grania, „Dołącz na koniec”, upuszczenie pliku `.m3u8` z Eksploratora, pliki z innych programów (testy automatyczne są).
- Biblioteka na żywo niesprawdzona: menu kontekstowe, „Pokaż w Eksploratorze”, dodanie/przeciągnięcie bardzo dużego zaznaczenia (testy automatyczne są), dysk USB (wyjęcie i podłączenie), folder sieciowy.
- Zmiana nazwy samego folderu biblioteki (nie czegoś w środku) nie daje sygnału od Windowsa — Lama zauważy ją przy następnej zmianie albo skanie.
- Na żywo niesprawdzone: przewijany tytuł (brak długiego tytułu przy teście), oscyloskop po zmianie czułości, przewijanie na pauzie z dźwiękiem, brzmienie korektora (testy automatyczne są).
- Tytuł zaraz po połączeniu może wyprzedzać dźwięk o parę sekund (FFmpeg czyta na zapas); kolejne są przypięte. Po zerwaniu stacja potrafi powtórzyć kilka ostatnich sekund.
- Zdalny plik bez podanej długości wygląda jak stacja (zagra i zacznie od nowa).
- Zakładka „Radio” na żywo niesprawdzona: zaznaczanie z Ctrl/Shift w oknie (test automatyczny jest).
- Dodawanie adresów na żywo niesprawdzone: przeciąganie z prawdziwej przeglądarki (sprawdzone z programu testowego, w tych samych formatach), skrót `.url` i plik `.pls` z Eksploratora (testy automatyczne są).
- Radio na żywo niesprawdzone: granie przez wiele godzin.
- Linki Suno niesprawdzone: prawdziwy krótki link `suno.com/s/…`, Windows 10, zmiana urządzenia w trakcie, zerwana sieć, utwór prywatny, słaby Atom, dwie Lamy naraz grające Suno (miałyby wspólną przeglądarkę). Listy `suno.com/playlist/…` nie są obsługiwane.
- Suwak głośności „msedgewebview2” w mikserze Windowsa ścisza też Suno w Lamie.
- Radio (próba): tytuły sprawdzone na 5 stacjach z 7 (FIP ich nie wysyła), zerwanie sieci tylko na lokalnej „złej stacji”, nie przy prawdziwym odłączeniu kabla czy Wi-Fi.
- Gołe `.aac` (ADTS) nie zapisują długości — każdy czytnik ją szacuje (np. 6,22 s przy 6,04 s dźwięku).
- Pasek postępu w nakładce Windowsa dostaje pozycję tylko przy zdarzeniach (start, pauza, przewijanie, zmiana utworu).

## Pomiary

Narzędzie: `python tools/bench.py target/release/lama.exe <plik muzyki>` (własny folder danych, głośność 0; `--load N` zajmuje wątki procesora, `--trace` pokazuje płynność i braki dźwięku, `--device` pozwala grać na urządzeniu wirtualnym, adresowi skrypt sam wciska „Graj”). `LAMA_QUIET=1` wyłącza okienka błędów (a z nimi dźwięk).

**Release, 29.12.2026** (Ryzen 7 5800X3D, RX 7800 XT, 60 Hz, cztery okna otwarte, FLAC 48 kHz, pusta biblioteka; RAM = prywatny zestaw roboczy, czyli kolumna z Menedżera zadań; CPU jako % jednego rdzenia):

| Stan | RAM | Pamięć karty | CPU |
|---|---|---|---|
| bezczynność | 51 MB | 54 MB | 0% |
| granie | 59 MB | 56 MB | 2,9% |
| granie z EQ | 52 MB | 54 MB | 3,4% |
| granie z EQ, oscyloskop | 59 MB | 56 MB | 3,3% |
| granie z EQ, zminimalizowana | 56–60 MB | 55 MB | 0,3% |
| radio (v1.1, SomaFM MP3) | 64 MB | 55 MB | 3,7% |
| radio z EQ, zminimalizowana (v1.1) | 64–68 MB | 56 MB | 0,7% |
| link Suno z EQ (v1.2a) | 57 MB + przeglądarka ok. 150 MB (do 250) | nie mierzone | nie mierzone |

- **Start** (do pokazania okna): ~0,24 s; pierwszy raz po skopiowaniu programu ~3 s (prawdopodobnie Defender sprawdza nowe pliki). Po restarcie komputera nie mierzone.
- **Pod obciążeniem** (EQ + wizualizer): 16 i 32 zajęte wątki na 16-wątkowym procesorze → dźwięk nie zabrakł ani razu, klatki co 16 ms (p99 17 ms, najdłuższa przerwa 104 ms). Samo uruchomienie trwa wtedy 1–4 s.
- **Godzina radia** (29.12, release v1.1, prawdziwa stacja, EQ, okno przywracane i używane, zmiana urządzenia w trakcie): dźwięku nie zabrakło ani razu, 215 615 klatek (p99 16,9 ms), żadnych rozłączeń stacji w logu. Pamięć 66,5 MB na początku, 70 MB po 10–35 minutach, 76,6 MB na końcu: małe, ale do obserwowania w dłuższym teście.
- **Dwie godziny w tle** (29.12, release v1.1, radio, potem bezczynność): pamięć nie rośnie (zadeklarowana cały czas 151–158 MB), dźwięku nie zabrakło ani razu.
- **7 minut grania** (EQ + wizualizer): 60 MB, czyli pamięć nie rośnie; 26 253 klatki, jedna przerwa > 50 ms (80 ms), dźwięk bez braków.
- **Porównanie sposobów rysowania** (granie, idle CPU zawsze 0; poza pierwszym wierszem build bez LTO):

| Sposób | RAM | Pamięć karty | Start | CPU |
|---|---|---|---|---|
| Vulkan, domyślne bloki (do 29.12) | 121 MB | 348 MB | 0,4 s | 4,4% |
| Vulkan, małe bloki | 87 MB | 94 MB | 0,3 s | 6,3% |
| **DirectX 12, małe bloki** | 56 MB | 55 MB | 0,24 s | 3,3% |
| OpenGL (przez wgpu) | 209 MB | 124 MB | 0,7 s | 15% |

Starsze:

- 20.12 (debug, z podpiętą zewnętrzną nakładką Vulkana): proces ~240 MB RAM. Zastąpione pomiarami release powyżej.
- Dekodowanie (debug): ~7-minutowy WAV w ~0,5 s.
- Biblioteka (debug): kilka GB muzyki — skan < 2 s (na oko).
- **Biblioteka, 40 000 plików** (29.12, release, `examples/bench_library.rs`; małe mp3 z tagami, dysk D:, pliki świeżo zapisane, więc w pamięci podręcznej — „zimny” dysk będzie wolniejszy): lista plików 0,33 s, wszystkie tagi 15 s, zapis indeksu 0,04 s (8,8 MB), start z indeksem 0,14 s do listy + 0,32 s na porównanie z dyskiem, wyszukiwanie/sortowanie 6–15 ms, widok folderów ~24 ms, nowy/skasowany plik i zmiana nazwy folderu (200 plików) < 1 s.
- Lama (release) z 40 000 w bibliotece i 40 000 w kolejce: ~265 MB RAM; po starcie ~18 s czytania tagów w tle (razem ~11 s pracy procesora), potem 0 CPU. Zmierzone jeszcze na Vulkanie z dużymi blokami, teraz powinno być mniej.
- Klatki okna odtwarzacza przy graniu, kursor skacze po oknach (debug, `LAMA_TRACE`): przed poprawką max 1600 ms (kilka przerw > 250 ms, eframe „logic only”), bez animacji max 230 ms, bez animacji i vsync max 32 ms (mediana 16,8 ms).
- To samo, ale prawdziwa mysz w normalnym tempie + przewijanie list (29.12, debug), przed → po decyzji 38: max 2399 → 77 ms, przerwy > 100 ms: 83 → 0, > 50 ms: 94 → 5, p99 299 → 20 ms.

## Parking (luźne pomysły)

- Strojenie wizualizera z Xanem: czułość słupków (zakres 60 dB), liczba pasm, szybkość opadania.
