@echo off
setlocal
pushd "%~dp0" || exit /b 1
if not exist "resources\horizon-resources.json" (
    echo Missing prepared Minecraft 26.3 resources in the resources folder.
    pause
    popd
    exit /b 1
)
horizon-client.exe --resources resources --game-dir game --home game %*
set "result=%errorlevel%"
popd
exit /b %result%
