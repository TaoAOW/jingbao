@echo off
cd /d "%~dp0"
cargo run --locked --bin jingbao -- --bridge-lab %*
if errorlevel 1 (
    pause
    exit /b 1
)
