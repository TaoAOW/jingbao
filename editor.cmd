@echo off
cd /d "%~dp0"
cargo run --locked --bin jingbao -- --spell-editor %*
if errorlevel 1 (
    pause
    exit /b 1
)
