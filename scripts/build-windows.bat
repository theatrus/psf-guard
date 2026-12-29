@echo off
rem Build the Windows installers after building static/dist.
cargo tauri build --bundles msi --config tauri.bundle-windows.json %*
if errorlevel 1 exit /b 1
pwsh -NoProfile -File scripts\build-windows-installer.ps1
