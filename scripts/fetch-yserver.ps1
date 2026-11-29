# Downloads yserver for Windows (MIT, https://github.com/joske/yserver) at a
# pinned version, checks the archive's SHA-256 and unpacks yserver.exe, its
# XKB keyboard data and its licenses into the app's resources for the
# Windows installers (M-014 step B, ADR-047).
#
#   ./scripts/fetch-yserver.ps1 -Arch x64     # or arm64
#
# To update: change $Version and both hashes (each asset's sha256 digest is
# on the GitHub release page), run the Windows CI, update the notices in
# scripts/third-party-extra.md if the licenses changed.
param(
    [Parameter(Mandatory = $true)][ValidateSet('x64', 'arm64')][string]$Arch,
    [string]$Dest = 'apps/desktop/src-tauri/resources/x-server'
)
$ErrorActionPreference = 'Stop'

$Version = '1.9.0'
$Assets = @{
    'x64'   = @('x86_64', '2f5c761109d13065d9ac9c179c26ed7ec7eb9f0653db1c5fb113950998891a52')
    'arm64' = @('aarch64', 'eb9cd0ae0ddd4306b315be627a24c42cd4a9ec9e4003d9ca647c86182cec5697')
}

$asset, $expected = $Assets[$Arch]
$name = "yserver-$Version-windows-$asset.zip"
$url = "https://github.com/joske/yserver/releases/download/v$Version/$name"
$work = Join-Path ([System.IO.Path]::GetTempPath()) "yserver-$([guid]::NewGuid())"
New-Item -ItemType Directory -Path $work | Out-Null
try {
    $zip = Join-Path $work $name
    Invoke-WebRequest -Uri $url -OutFile $zip -UseBasicParsing
    $actual = (Get-FileHash -Algorithm SHA256 -Path $zip).Hash.ToLowerInvariant()
    if ($actual -ne $expected) {
        throw "SHA-256 mismatch for ${name}: expected $expected, got $actual"
    }
    $out = Join-Path $work 'out'
    Expand-Archive -Path $zip -DestinationPath $out
    $exe = Get-ChildItem -Path $out -Recurse -Filter 'yserver.exe' | Select-Object -First 1
    if (-not $exe) { throw "yserver.exe not found in $name" }
    $root = $exe.Directory.FullName
    New-Item -ItemType Directory -Force -Path $Dest | Out-Null
    # yserver.exe and what it reads at run time; not the launcher or xauth.exe.
    Copy-Item -Path $exe.FullName -Destination $Dest -Force
    foreach ($item in 'xkb', 'licenses', 'LICENSE.txt', 'README.txt') {
        $src = Join-Path $root $item
        if (Test-Path $src) { Copy-Item -Recurse -Force -Path $src -Destination $Dest }
    }
    if (-not (Test-Path (Join-Path $Dest 'xkb'))) { throw "no xkb data in $name" }
    $mb = [math]::Round((Get-ChildItem -Recurse -File $Dest | Measure-Object Length -Sum).Sum / 1MB, 1)
    Write-Host "yserver $Version ($Arch) -> $Dest ($mb MB unpacked)"
}
finally {
    Remove-Item -Recurse -Force -Path $work -ErrorAction SilentlyContinue
}
