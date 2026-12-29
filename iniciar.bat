@echo off
chcp 65001 >nul
cd /d "%~dp0"
if exist windows\uno.exe (
  windows\uno.exe
) else (
  cargo run --release --bin uno
)
pause
