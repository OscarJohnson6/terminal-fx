@echo off
rem Puts a TerminalFX shortcut, with its icon, on your desktop.
rem Run it again if you ever move this folder.
set "FX=%~dp0"
powershell -NoProfile -Command "$s = (New-Object -ComObject WScript.Shell).CreateShortcut([Environment]::GetFolderPath('Desktop') + '\TerminalFX.lnk'); $s.TargetPath = $env:FX + 'Run_TerminalFX.bat'; $s.WorkingDirectory = $env:FX; $s.IconLocation = $env:FX + 'assets\terminalfx.ico'; $s.WindowStyle = 7; $s.Save()"
if errorlevel 1 (echo Could not make the shortcut.) else (echo Done: TerminalFX is on your desktop.)
pause
