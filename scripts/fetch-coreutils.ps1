# Downloads Microsoft Coreutils for Windows (MIT, https://github.com/microsoft/coreutils)
# at a pinned version, checks the archive's SHA-256 and puts coreutils.exe into
# the app's resources for the Windows installers (M-015 step B, ADR-046).
#
#   ./scripts/fetch-coreutils.ps1 -Arch x64     # or arm64
#
# To update: change $Version and both hashes (GitHub shows each asset's
# sha256 digest on the release page), run the Windows CI, update the
# notice in scripts/third-party-extra.md if LICENSE/NOTICE.md changed.
param(
    [Parameter(Mandatory = $true)][ValidateSet('x64', 'arm64')][string]$Arch,
    [string]$Dest = 'apps/desktop/src-tauri/resources/unix-tools'
)
$ErrorActionPreference = 'Stop'

$Version = '2026.9.3'
$Sha256 = @{
    'x64'   = 'e01a35c1856991e313564f02b540c6079274f0ecb3be22de764edd5341eabfaa'
    'arm64' = '0ab345dc2b27a8563322ea351f99120e2b2e831f844f16c7b1a1620a20d837d1'
}

$name = "coreutils-$Version-$Arch.zip"
$url = "https://github.com/microsoft/coreutils/releases/download/v$Version/$name"
$work = Join-Path ([System.IO.Path]::GetTempPath()) "coreutils-$([guid]::NewGuid())"
New-Item -ItemType Directory -Path $work | Out-Null
try {
    $zip = Join-Path $work $name
    Invoke-WebRequest -Uri $url -OutFile $zip -UseBasicParsing
    $actual = (Get-FileHash -Algorithm SHA256 -Path $zip).Hash.ToLowerInvariant()
    if ($actual -ne $Sha256[$Arch]) {
        throw "SHA-256 mismatch for ${name}: expected $($Sha256[$Arch]), got $actual"
    }
    $out = Join-Path $work 'out'
    Expand-Archive -Path $zip -DestinationPath $out
    $exe = Get-ChildItem -Path $out -Recurse -Filter 'coreutils.exe' | Select-Object -First 1
    if (-not $exe) { throw "coreutils.exe not found in $name" }
    New-Item -ItemType Directory -Force -Path $Dest | Out-Null
    Copy-Item -Path $exe.FullName -Destination (Join-Path $Dest 'coreutils.exe') -Force
    $size = [math]::Round($exe.Length / 1MB, 1)
    Write-Host "Microsoft Coreutils $Version ($Arch, $size MB) -> $Dest"
    & (Join-Path $Dest 'coreutils.exe') --list | Measure-Object -Line | ForEach-Object { Write-Host "$($_.Lines) commands" }
}
finally {
    Remove-Item -Recurse -Force -Path $work -ErrorAction SilentlyContinue
}
