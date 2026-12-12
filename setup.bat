@echo off
setlocal enabledelayedexpansion

:: OnlyDOMs Windows Setup & Update Launcher
:: Delegates to PowerShell (built into Windows 10/11) so zero Python or VS Build Tools are required.

set "REPO_DIR=%~dp0"
set "PS_SCRIPT=%REPO_DIR%scripts\setup.ps1"
set "PS_ARGS="

:parse_args
if "%~1"=="" goto run_ps
if /i "%~1"=="-i" ( set "PS_ARGS=%PS_ARGS% -Install" & shift & goto parse_args )
if /i "%~1"=="--install" ( set "PS_ARGS=%PS_ARGS% -Install" & shift & goto parse_args )
if /i "%~1"=="--register-all" ( set "PS_ARGS=%PS_ARGS% -Install" & shift & goto parse_args )
if /i "%~1"=="/i" ( set "PS_ARGS=%PS_ARGS% -Install" & shift & goto parse_args )
if /i "%~1"=="-u" ( set "PS_ARGS=%PS_ARGS% -Update" & shift & goto parse_args )
if /i "%~1"=="--update" ( set "PS_ARGS=%PS_ARGS% -Update" & shift & goto parse_args )
if /i "%~1"=="--pull" ( set "PS_ARGS=%PS_ARGS% -Pull" & shift & goto parse_args )
if /i "%~1"=="--portable-msvc" ( set "PS_ARGS=%PS_ARGS% -PortableMsvc" & shift & goto parse_args )
if /i "%~1"=="--no-workspace-config" ( set "PS_ARGS=%PS_ARGS% -NoWorkspaceConfig" & shift & goto parse_args )
if /i "%~1"=="--skip-extension-reload" ( set "PS_ARGS=%PS_ARGS% -SkipExtensionReload" & shift & goto parse_args )
if /i "%~1"=="--keep-native-browser" ( set "PS_ARGS=%PS_ARGS% -KeepNativeBrowser" & shift & goto parse_args )
if /i "%~1"=="-h" ( set "PS_ARGS=%PS_ARGS% -Help" & shift & goto parse_args )
if /i "%~1"=="--help" ( set "PS_ARGS=%PS_ARGS% -Help" & shift & goto parse_args )
if /i "%~1"=="-p" ( set "PS_ARGS=%PS_ARGS% -Port %~2" & shift & shift & goto parse_args )
if /i "%~1"=="--port" ( set "PS_ARGS=%PS_ARGS% -Port %~2" & shift & shift & goto parse_args )
if /i "%~1"=="--linker" ( set "PS_ARGS=%PS_ARGS% -Linker %~2" & shift & shift & goto parse_args )
shift
goto parse_args

:run_ps
powershell -NoProfile -ExecutionPolicy Bypass -File "%PS_SCRIPT%" %PS_ARGS%
exit /b %errorlevel%
