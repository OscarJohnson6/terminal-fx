@echo off
rem Starts TerminalFX. Anything after the name is passed on, for example:
rem   Run_TerminalFX.bat --mode clock_tower
rem Cargo only builds again when the code has changed.
cd /d "%~dp0"
set "EXE=%~dp0target\release\terminal_wallpaper.exe"

where cargo.exe >nul 2>nul
if errorlevel 1 goto start
if not exist "%EXE%" echo Building TerminalFX for the first time. This takes a minute.
cargo build --release --quiet --bin terminal_wallpaper
if errorlevel 1 (
    echo.
    echo The build failed. Press any key to close.
    pause >nul
    exit /b 1
)

:start
if not exist "%EXE%" (
    echo TerminalFX is not built yet, and Rust is not installed.
    echo Get Rust from https://rustup.rs and run this again.
    pause
    exit /b 1
)

where wt.exe >nul 2>nul
if errorlevel 1 (
    start "TerminalFX" "%EXE%" %*
) else (
    start "" wt.exe -M --title "TerminalFX" "%EXE%" %*
)
