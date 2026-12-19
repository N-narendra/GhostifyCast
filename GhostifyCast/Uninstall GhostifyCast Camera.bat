@echo off
title Uninstall GhostifyCast Virtual Camera
setlocal

net session >nul 2>&1
if %errorLevel% neq 0 (
    powershell -Command "Start-Process -FilePath '%~f0' -Verb RunAs"
    exit /b
)

set "DLL64=%~dp0tools\virtualcam\UnityCaptureFilter64.dll"
set "DLL32=%~dp0tools\virtualcam\UnityCaptureFilter32.dll"

if exist "%DLL64%" regsvr32 /u "%DLL64%"
if exist "%DLL32%" %SystemRoot%\SysWOW64\regsvr32.exe /u /s "%DLL32%"

echo.
echo GhostifyCast Virtual Camera unregistered.
echo.
pause
