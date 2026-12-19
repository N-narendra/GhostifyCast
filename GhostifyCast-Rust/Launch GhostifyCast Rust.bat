@echo off
cd /d "%~dp0"
set "EXE=%~dp0target\release\ghostifycast.exe"
if not exist "%EXE%" (
    echo Release binary not found! Run: cargo build --release
    pause
    exit /b 1
)
start "" "%EXE%"
