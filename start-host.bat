@echo off
chcp 65001 >nul
title RemoteTest Bridge - Host Agent

REM Optional: set a fixed session token via environment variable RTB_TOKEN,
REM or leave empty to auto-generate a high-entropy 32-char random token on every launch.
set "PATH=%USERPROFILE%\.cargo\bin;C:\Program Files\Tailscale;%PATH%"

for /f "usebackq delims=" %%i in (`powershell -NoProfile -Command "try { ((tailscale status --json | ConvertFrom-Json).Self.DNSName).TrimEnd('.') } catch { '' }"`) do set "TS_DNS=%%i"

cd /d "%~dp0host-agent"

if not "%TS_DNS%"=="" (
    echo [RemoteTest] Tailscale HTTPS: https://%TS_DNS%
    if not "%RTB_TOKEN%"=="" (
        cargo run --release -- --public-url "https://%TS_DNS%" --token "%RTB_TOKEN%"
    ) else (
        cargo run --release -- --public-url "https://%TS_DNS%"
    )
) else (
    echo [RemoteTest] Tailscale not detected, starting in local mode...
    if not "%RTB_TOKEN%"=="" (
        cargo run --release -- --token "%RTB_TOKEN%"
    ) else (
        cargo run --release
    )
)

echo.
pause
