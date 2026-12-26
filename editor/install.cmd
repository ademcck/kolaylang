@echo off
chcp 65001 >nul
cd /d "%~dp0"
set "CODE_CMD="
rem The full path is needed: with only a quoted name, code.cmd cannot find its own folder.
for %%I in (code.cmd) do set "CODE_CMD=%%~$PATH:I"
if not defined CODE_CMD if exist "%LOCALAPPDATA%\Programs\Microsoft VS Code\bin\code.cmd" set "CODE_CMD=%LOCALAPPDATA%\Programs\Microsoft VS Code\bin\code.cmd"
if not defined CODE_CMD if exist "%ProgramFiles%\Microsoft VS Code\bin\code.cmd" set "CODE_CMD=%ProgramFiles%\Microsoft VS Code\bin\code.cmd"
if not defined CODE_CMD for %%I in (cursor.cmd) do set "CODE_CMD=%%~$PATH:I"
if not defined CODE_CMD goto missing
if not exist "%~dp0kolay-win32-x64.vsix" goto unbuilt
call "%CODE_CMD%" --install-extension "%~dp0kolay-win32-x64.vsix" --force
if errorlevel 1 goto failed
echo.
echo Installed. If VS Code is open, close and reopen it, then open a .kly file.
goto end
:missing
echo VS Code was not found. Install it from https://code.visualstudio.com and run this again.
goto end
:unbuilt
echo kolay-win32-x64.vsix is not in this folder. Build it first, see editor\vscode\README.md.
goto end
:failed
echo.
echo The extension could not be installed, see the message above.
:end
echo.
pause
