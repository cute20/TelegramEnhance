@echo off
setlocal
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0packaging\ubuntu\build.ps1"
if errorlevel 1 (
  if "%~1"=="" pause
  exit /b 1
)
exit /b 0
