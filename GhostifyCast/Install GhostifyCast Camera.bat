@echo off
title Install GhostifyCast Virtual Camera
setlocal

:: Auto-elevate to Administrator (required for regsvr32 DirectShow registration)
net session >nul 2>&1
if %errorLevel% neq 0 (
    echo Requesting Administrator permission to register "GhostifyCast Virtual Camera"...
    powershell -Command "Start-Process -FilePath '%~f0' -Verb RunAs"
    exit /b
)

set "DLL64=%~dp0tools\virtualcam\UnityCaptureFilter64.dll"
set "DLL32=%~dp0tools\virtualcam\UnityCaptureFilter32.dll"

if not exist "%DLL64%" (
    echo ERROR: Missing %DLL64%
    pause
    exit /b 1
)

echo Registering "GhostifyCast Virtual Camera" (64-bit)...
regsvr32 /u /s "%DLL64%"
regsvr32 "%DLL64%" "/i:UnityCaptureName=GhostifyCast Virtual Camera"

if exist "%DLL32%" (
    echo Registering "GhostifyCast Virtual Camera" (32-bit)...
    %SystemRoot%\SysWOW64\regsvr32.exe /u /s "%DLL32%"
    %SystemRoot%\SysWOW64\regsvr32.exe /s "%DLL32%" "/i:UnityCaptureName=GhostifyCast Virtual Camera"
)

echo.
echo Done! Restart OBS Studio / Discord / Zoom and select "GhostifyCast Virtual Camera".
echo.
if /i not "%~1"=="/silent" pause
