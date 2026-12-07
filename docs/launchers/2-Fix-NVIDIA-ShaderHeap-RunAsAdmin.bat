@echo off
setlocal
title Larp - Step 2: Fix NVIDIA Shader Heap

set "LARP_ROOT=%~dp0"
if "%LARP_ROOT:~-1%"=="\" set "LARP_ROOT=%LARP_ROOT:~0,-1%"

if not exist "%LARP_ROOT%\bin\larp.exe" (
    echo ====================================================================
    echo  ERROR: bin\larp.exe was not found.
    echo         Copy this launcher into the root of the extracted Larp folder.
    echo ====================================================================
    echo.
    pause
    exit /b 2
)

fltmc >nul 2>&1
if errorlevel 1 goto request_admin
goto apply_profile

:request_admin
echo Requesting Administrator permission...
echo Accept the Windows UAC prompt to continue.
echo.
set "NVPROFILE_SCRIPT=%~f0"
powershell.exe -NoProfile -ExecutionPolicy Bypass -Command "try { $p = Start-Process -FilePath $env:ComSpec -ArgumentList @('/c', ('""' + $env:NVPROFILE_SCRIPT + '""')) -Verb RunAs -Wait -PassThru -ErrorAction Stop; exit $p.ExitCode } catch { Write-Host ('ERROR: ' + $_.Exception.Message); exit 1 }"
set "ELEVATION_EXIT=%ERRORLEVEL%"
if not "%ELEVATION_EXIT%"=="0" (
    echo.
    echo ERROR: Elevated setup failed or was cancelled. Exit code: %ELEVATION_EXIT%
    pause
)
exit /b %ELEVATION_EXIT%

:apply_profile
echo ====================================================================
echo  STEP 2: Set NVIDIA Driver Shader Heap for larp.exe
echo ====================================================================
echo.
echo  Choose your GPU VRAM size:
echo    [1] 2048 MiB - 12 GB+ VRAM
echo    [2] 1024 MiB -  8-10 GB VRAM
echo.
choice /c 12 /n /m "Press 1 or 2: "
if errorlevel 2 (
    set "HEAP_MB=1024"
) else (
    set "HEAP_MB=2048"
)

echo.
echo Applying NVIDIA profile (%HEAP_MB% MiB) to "%LARP_ROOT%\bin\larp.exe"...
"%LARP_ROOT%\bin\larp.exe" nv-profile --mb %HEAP_MB%
set "APPLY_EXIT=%ERRORLEVEL%"
echo Apply command exit code: %APPLY_EXIT%
if not "%APPLY_EXIT%"=="0" (
    echo.
    echo ERROR: NVIDIA shader heap profile was not applied.
    pause
    exit /b %APPLY_EXIT%
)

echo.
echo Verifying current status:
"%LARP_ROOT%\bin\larp.exe" nv-profile
set "VERIFY_EXIT=%ERRORLEVEL%"
echo Verification command exit code: %VERIFY_EXIT%
if not "%VERIFY_EXIT%"=="0" (
    echo.
    echo ERROR: Could not verify the NVIDIA profile.
    pause
    exit /b %VERIFY_EXIT%
)

echo.
echo Shader heap setup completed. Start Larp normally, without Administrator permission.
echo.
pause
exit /b 0
