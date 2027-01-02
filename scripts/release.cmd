@echo off
setlocal EnableExtensions

set "ACTION=%~1"
set "VERSION=%~2"
set "RELEASE_EXE=src-tauri\target\release\poe2-div-master.exe"
set "RELEASE_ASSET=Bards-Div-Master.exe"

if /I "%ACTION%"=="check" goto :check
if /I "%ACTION%"=="stamp" goto :stamp
if /I "%ACTION%"=="publish" goto :publish

echo Usage: scripts\release.cmd check^|stamp^|publish VERSION
exit /b 1

:check
if not defined VERSION goto :missing_version
if "%VERSION%"=="" goto :missing_version

call gh release view "v%VERSION%" >nul 2>&1
if not errorlevel 1 goto :already_exists
exit /b 0

:stamp
if not defined VERSION goto :missing_version
if "%VERSION%"=="" goto :missing_version

call node "%~dp0stamp-version.js" "%VERSION%"
exit /b %ERRORLEVEL%

:publish
if not defined VERSION goto :missing_version
if "%VERSION%"=="" goto :missing_version

if not exist "%RELEASE_EXE%" (
  echo Release exe was not found: %RELEASE_EXE%
  exit /b 1
)

copy /Y "%RELEASE_EXE%" "%RELEASE_ASSET%"
if errorlevel 1 exit /b 1

call gh release create "v%VERSION%" "%RELEASE_ASSET%" --title "Bards Div Master %VERSION%" --notes "Windows release of Bards Div Master. Run %RELEASE_ASSET%. Node and Rust are not required. Microsoft Edge WebView2 is required; current Windows 10 and Windows 11 usually already have it."
exit /b %ERRORLEVEL%

:missing_version
echo VERSION is required. Example: make release VERSION=0.1.1
exit /b 1

:already_exists
echo Release v%VERSION% already exists. Refusing to replace it.
exit /b 1
