@echo off
rem Once, after unpacking FFmpeg into third_party: makes the .lib files anew
rem from the .def files that come with them. The original ones are in the GNU
rem style, which the Microsoft linker cannot delay-load; without this Lama
rem still builds, but a missing DLL gets Windows' own message instead of ours.
rem The DLLs themselves are not touched.
setlocal
set "LIBS=%~dp0..\third_party\ffmpeg-n8.1-latest-win64-lgpl-shared-8.1\lib"
set "TOOL=C:\Program Files\LLVM\bin\llvm-dlltool.exe"
for %%F in (avutil-60 swresample-6 avcodec-62 avformat-62) do call :one %%F || exit /b 1
echo Done.
exit /b 0

:one
for /f "tokens=1 delims=-" %%N in ("%1") do set "NAME=%%N"
if not exist "%LIBS%\%NAME%.lib.orig" copy /y "%LIBS%\%NAME%.lib" "%LIBS%\%NAME%.lib.orig" >nul
"%TOOL%" -m i386:x86-64 -D "%1.dll" -d "%LIBS%\%1.def" -l "%LIBS%\%NAME%.lib"
exit /b %errorlevel%
