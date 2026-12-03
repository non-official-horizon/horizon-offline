[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [string]$Resources,

    [string]$Output,

    [string]$Dxc
)

$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') {
    throw 'Horizon Portable requires Windows.'
}
$Resources = (Get-Item -LiteralPath $Resources).FullName
if (-not (Test-Path -LiteralPath (Join-Path $Resources 'horizon-resources.json') -PathType Leaf)) {
    throw 'Resources must point to the complete folder created by horizon-prepare.'
}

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
    cargo build --locked --release -p horizon-client --bin horizon-client --features portable-client
    if ($LASTEXITCODE -ne 0) { throw 'Client build failed.' }
    $client = Join-Path $target 'release\horizon-client.exe'
    if (-not (Test-Path -LiteralPath $client -PathType Leaf)) {
        throw "Windows client not found at $client. Run this script with the default host target."
    }
} finally {
    Pop-Location
}

$null = New-Item -ItemType Directory -Path $Output
Copy-Item -LiteralPath $client, (Join-Path $PSScriptRoot 'packaging\windows\Run.bat'), (Join-Path $PSScriptRoot 'LICENSE') -Destination $Output
if ($Dxc) {
    Copy-Item -LiteralPath $dxcFile.FullName -Destination $Output
}
Copy-Item -LiteralPath $Resources -Destination (Join-Path $Output 'resources') -Recurse
Write-Output "Portable game: $(Join-Path $Output 'Run.bat')"
