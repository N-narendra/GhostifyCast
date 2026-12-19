@echo off
cd /d "%~dp0"

:: Register "GhostifyCast Virtual Camera" automatically once if not installed yet
reg query "HKLM\SOFTWARE\Classes\CLSID\{860BB310-5D01-11d0-BD3B-00A0C911CE86}\Instance" /s /f "GhostifyCast Virtual Camera" >nul 2>&1
if errorlevel 1 (
    if exist "%~dp0Install GhostifyCast Camera.bat" (
        echo Setting up GhostifyCast Virtual Camera ^(one-time Admin prompt^)...
        powershell -NoProfile -Command "Start-Process -FilePath '%~dp0Install GhostifyCast Camera.bat' -ArgumentList '/silent' -Verb RunAs -Wait" >nul 2>&1
    )
)

python main.py
if errorlevel 1 pause
