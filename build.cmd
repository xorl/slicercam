@echo off
rem Builds SlicerCam on Windows: double-click it, or run "build.cmd -Run" or "build.cmd -Installer".
rem The work is done by scripts\build.ps1; this only runs it without changing PowerShell's policy.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\build.ps1" %*
set code=%errorlevel%
rem keep the window open when double-clicked, so the result can be read
echo %cmdcmdline% | find /i "%~0" >nul && pause
exit /b %code%
