$ErrorActionPreference = 'Stop'

$launcher = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\2-Fix-NVIDIA-ShaderHeap-RunAsAdmin.bat'))
$source = [IO.File]::ReadAllText($launcher)
$lines = Get-Content -LiteralPath $launcher

$required = @(
    'if not exist "%LARP_ROOT%\bin\larp.exe" (',
    'fltmc >nul 2>&1',
    'if errorlevel 1 goto request_admin',
    'set "NVPROFILE_SCRIPT=%~f0"',
    '-Verb RunAs -Wait -PassThru -ErrorAction Stop',
    'set "APPLY_EXIT=%ERRORLEVEL%"',
    'set "VERIFY_EXIT=%ERRORLEVEL%"',
    'echo Apply command exit code: %APPLY_EXIT%',
    'echo Verification command exit code: %VERIFY_EXIT%',
    'exit /b %APPLY_EXIT%',
    'exit /b %VERIFY_EXIT%'
)

foreach ($token in $required) {
    if (-not $source.Contains($token)) {
        throw "Launcher is missing required behavior: $token"
    }
}

$powerShellLine = $lines | Where-Object { $_.StartsWith('powershell.exe ') } | Select-Object -First 1
if (-not $powerShellLine) {
    throw 'Launcher does not contain its self-elevation command.'
}

$marker = '-Command "'
$commandStart = $powerShellLine.IndexOf($marker, [StringComparison]::Ordinal)
if ($commandStart -lt 0 -or -not $powerShellLine.EndsWith('"')) {
    throw 'Could not extract the PowerShell self-elevation command.'
}

$commandStart += $marker.Length
$powerShellCommand = $powerShellLine.Substring($commandStart, $powerShellLine.Length - $commandStart - 1)
[void][scriptblock]::Create($powerShellCommand)

$tempRoot = Join-Path ([IO.Path]::GetTempPath()) ('larp-nvprofile-launcher-test-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $tempRoot | Out-Null

try {
    # The launcher must fail before asking for elevation when it is outside a runtime folder.
    $testLauncher = Join-Path $tempRoot 'launcher with spaces.bat'
    Copy-Item -LiteralPath $launcher -Destination $testLauncher
    $missingRuntime = Start-Process -FilePath $env:ComSpec -ArgumentList @('/d', '/c', ('""' + $testLauncher + '""')) -Wait -PassThru -NoNewWindow
    if ($missingRuntime.ExitCode -ne 2) {
        throw "Missing-runtime guard returned $($missingRuntime.ExitCode), expected 2."
    }

    # Exercise the exact cmd.exe quoting and exit-code handoff used by the UAC relaunch.
    $child = Join-Path $tempRoot 'child with spaces.cmd'
    Set-Content -LiteralPath $child -Value '@echo off', 'exit /b 7' -Encoding Ascii
    $env:NVPROFILE_SCRIPT = $child
    $childProcess = Start-Process -FilePath $env:ComSpec -ArgumentList @('/d', '/c', ('""' + $env:NVPROFILE_SCRIPT + '""')) -Wait -PassThru -NoNewWindow
    if ($childProcess.ExitCode -ne 7) {
        throw "Elevated child exit code was not propagated (got $($childProcess.ExitCode), expected 7)."
    }
}
finally {
    Remove-Item Env:NVPROFILE_SCRIPT -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $tempRoot -Recurse -Force -ErrorAction SilentlyContinue
}

Write-Host 'NVIDIA shader heap launcher tests passed.'
