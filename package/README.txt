LAMA
====
(English below)

Lekki odtwarzacz muzyki na Windowsa, w duchu Winampa 2.x.
Made by Xan & Claude. Copyright 2026 Xanetis.


URUCHOMIENIE

  1. Rozpakuj cały folder w dowolne miejsce, np. do Dokumentów.
  2. Uruchom lama.exe.

Nie trzeba niczego instalować. Potrzebny jest 64-bitowy Windows 10 albo 11.
Pliki .dll muszą leżeć obok lama.exe, bez nich Lama nie ruszy.

Program nie jest podpisany cyfrowo, więc na nowym komputerze Windows może
pokazać niebieskie okno "System Windows ochronił ten komputer". Jeśli masz
Lamę z zaufanego źródła, wybierz "Więcej informacji" i "Uruchom mimo to".


OBSŁUGA

  Przeciągnij pliki albo foldery na okno Lamy lub dodaj foldery do
  biblioteki (przycisk BIB). Ustawienia są pod przyciskiem z trzema
  kreskami na górnej belce.

  Z  poprzedni      X  graj      C  pauza      V  stop      B  następny
  Spacja  pauza / graj           Strzałki w lewo i w prawo  przewijanie o 5 s
  Ctrl+0  domyślny układ okien
  Działają też klawisze multimedialne.


RADIO

  Biblioteka (przycisk BIB) > Radio > Dodaj stację. Możesz też wkleić
  skopiowany adres (Ctrl+V) albo przeciągnąć tam link lub plik .pls.
  Stację włącza dwuklik. Lama nie ma własnej listy stacji i łączy się
  z siecią dopiero, gdy włączysz stację albo adres.


LINKI SUNO (wersja alfa)

  Skopiuj link do utworu (suno.com/song/...) i wklej go w Lamie (Ctrl+V).
  Dwuklik gra; pierwszy dźwięk słychać po około 3 sekundach. Jeśli masz
  ten utwór w bibliotece jako plik pobrany z Suno, zagra z dysku.
  Lama niczego nie zapisuje: dźwięk z odtwarzacza na stronie Suno tylko
  przepływa przez korektor. Działają linki do pojedynczych, publicznych
  utworów, bez list. Potrzebny jest WebView2, który Windows 11 ma
  w sobie; na Windows 10 ta funkcja nie była jeszcze sprawdzana.


GDZIE SĄ MOJE USTAWIENIA

  W folderze %APPDATA%\Lama (wklej ten adres do Eksploratora). Tam są też
  logi, jeśli coś poszło nie tak. Na inny komputer ustawienia przeniesiesz
  przez: ustawienia > Więcej > Zapisz kopię ustawień.

  Nowa wersja: zamknij Lamę i podmień cały folder programu. Ustawienia
  zostaną.
  Usunięcie: skasuj folder programu i folder %APPDATA%\Lama. Muzyki Lama
  nigdy nie kasuje.


LICENCJE

  Lama: Apache License 2.0 (LICENSE, NOTICE). Dźwięk odtwarzają biblioteki
  FFmpeg na licencji LGPL 3; skąd są, gdzie jest ich kod źródłowy i jak je
  podmienić, opisuje licenses\FFmpeg\README.txt. Pozostałe licencje są
  w folderze licenses.


------------------------------------------------------------------------


A lightweight music player for Windows, in the spirit of Winamp 2.x.
Made by Xan & Claude. Copyright 2026 Xanetis.


STARTING

  1. Unpack the whole folder anywhere, e.g. to Documents.
  2. Run lama.exe.

There is nothing to install. It needs a 64-bit Windows 10 or 11.
The .dll files must stay next to lama.exe; Lama does not start without them.

The program is not digitally signed, so on a new computer Windows may show
a blue window, "Windows protected your PC". If you have Lama from a source
you trust, choose "More info" and "Run anyway".


USING IT

  Drop files or folders onto Lama's window, or add folders to the library
  (the LIB button). The settings are behind the button with three lines in
  the title bar.

  Z  previous      X  play      C  pause      V  stop      B  next
  Space  pause / play           Left and right arrow  seek by 5 s
  Ctrl+0  default window layout
  Media keys work too.


RADIO

  Library (the LIB button) > Radio > Add station. You can also paste a
  copied address (Ctrl+V), or drop a link or a .pls file there. A double
  click plays a station. Lama has no station list of its own, and goes
  online only when you play a station or an address.


SUNO LINKS (alpha)

  Copy a link to a song (suno.com/song/...) and paste it into Lama
  (Ctrl+V). A double click plays it; the first sound takes about 3 seconds.
  If the song is in your library as a file downloaded from Suno, the file
  plays instead. Lama saves nothing: the sound of the player on Suno's
  page only passes through the equalizer. Links to single public songs
  work, playlists do not. It needs WebView2, which is a part of Windows 11;
  on Windows 10 this has not been tested yet.


WHERE MY SETTINGS ARE

  In the folder %APPDATA%\Lama (paste this into Explorer). Logs are there
  too if something went wrong. To move the settings to another computer:
  settings > More > Back up settings.

  New version: close Lama and replace the whole program folder. The settings
  stay.
  Removing it: delete the program folder and the folder %APPDATA%\Lama.
  Lama never deletes your music.


LICENSES

  Lama: Apache License 2.0 (LICENSE, NOTICE). Sound is decoded by the FFmpeg
  libraries under the LGPL 3; where they come from, where their source code
  is and how to replace them: licenses\FFmpeg\README.txt. The other licenses
  are in the licenses folder.
