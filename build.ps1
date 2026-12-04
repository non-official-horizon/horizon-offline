[CmdletBinding()]
param(
    [string]$Resources = (Join-Path $PSScriptRoot 'resources'),

    [string]$Output,

    [string]$Dxc
)

$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') {
    throw 'Horizon Portable requires Windows.'
}
if (-not (Test-Path -LiteralPath (Join-Path $Resources 'horizon-resources.json') -PathType Leaf)) {
    throw "Resources not found in '$Resources'. Set up the resources checkout or pass -Resources with a complete resource folder."
}
$Resources = (Get-Item -LiteralPath $Resources).FullName

if (-not $Output) {
    $Output = Join-Path $PSScriptRoot 'dist\Horizon-Portable'
}
$Output = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Output)
if (Test-Path -LiteralPath $Output) {
    throw "Output already exists: $Output. Choose a new folder to keep existing saves safe."
}

if ($Dxc) {
    $dxcFile = Get-Item -LiteralPath $Dxc
    if ($dxcFile.PSIsContainer -or $dxcFile.Name -ne 'dxcompiler.dll') {
        throw 'Dxc must point to a dxcompiler.dll that matches the architecture of the client.'
    }
}

Push-Location -LiteralPath $PSScriptRoot
try {
    $metadata = cargo metadata --locked --no-deps --format-version 1
    if ($LASTEXITCODE -ne 0) { throw 'Cargo metadata failed.' }
    $target = ($metadata | ConvertFrom-Json).target_directory
    cargo build --locked --release -p horizon-client -p horizon-run --bin horizon-client --bin horizon-run --features horizon-client/portable-client
    if ($LASTEXITCODE -ne 0) { throw 'Portable build failed.' }
    $client = Join-Path $target 'release\horizon-client.exe'
    $runner = Join-Path $target 'release\horizon-run.exe'
    foreach ($binary in @($client, $runner)) {
        if (-not (Test-Path -LiteralPath $binary -PathType Leaf)) {
            throw "Windows executable not found at $binary. Run this script with the default host target."
        }
    }
} finally {
    Pop-Location
}

$null = New-Item -ItemType Directory -Path $Output
$packageFiles = @(
    $client
    (Join-Path $PSScriptRoot 'packaging\PLAY.txt')
    (Join-Path $PSScriptRoot 'LICENSE')
)
Copy-Item -LiteralPath $packageFiles -Destination $Output
Copy-Item -LiteralPath $runner -Destination (Join-Path $Output 'Run.exe')
if ($Dxc) {
    Copy-Item -LiteralPath $dxcFile.FullName -Destination $Output
}
# Robocopy reports a successful copy with exit code 1.
$PSNativeCommandUseErrorActionPreference = $false
$copyLog = robocopy $Resources (Join-Path $Output 'resources') /E /XJ /XD .git /XF .git /R:0 /W:0 /NFL /NDL /NJH /NJS /NP
if ($LASTEXITCODE -ge 8) {
    throw "Resource copy failed (robocopy exit code $LASTEXITCODE):`n$($copyLog -join "`n")"
}
Write-Output "Portable game: $(Join-Path $Output 'Run.exe')"
