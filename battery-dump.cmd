@echo off
cd /d "%~dp0"
battery-dump.exe
echo.
echo 按任意键关闭...
pause >nul
