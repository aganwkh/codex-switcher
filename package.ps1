# Run with PowerShell 7 on Windows x64 after cargo build --release --locked.
$ErrorActionPreference = 'Stop'
if (-not $IsWindows) { throw 'Packaging requires Windows.' }
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $PSScriptRoot 'target' }
$exe = Get-Item -LiteralPath (Join-Path $target 'release/codex-switcher.exe')
$version = (Get-Content -LiteralPath "$PSScriptRoot/tauri.conf.json" -Raw | ConvertFrom-Json).version
if ($version -notmatch '^\d+\.\d+\.\d+$' -or $exe.VersionInfo.ProductVersion -ne $version) {
    throw 'The executable and tauri.conf.json must have the same release version.'
}
$bytes = [IO.File]::ReadAllBytes($exe.FullName)
if ([BitConverter]::ToUInt16($bytes, [BitConverter]::ToInt32($bytes, 60) + 4) -ne 0x8664) {
    throw 'Expected a Windows x64 executable.'
}

$dist = New-Item -ItemType Directory -Force -Path "$PSScriptRoot/dist"
$zip = Join-Path $dist.FullName 'Codex-Switcher-Windows-x64.zip'
$files = @($exe.FullName, "$PSScriptRoot/QuickStart.txt", "$PSScriptRoot/THIRD-PARTY-NOTICES.txt")
Compress-Archive -LiteralPath $files -DestinationPath $zip -Force
$archive = [IO.Compression.ZipFile]::OpenRead($zip)
try {
    if (Compare-Object ($files | Split-Path -Leaf) $archive.Entries.FullName -CaseSensitive) {
        throw 'Unexpected files in release archive.'
    }
} finally {
    $archive.Dispose()
}
$hash = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLowerInvariant()
"$hash  $([IO.Path]::GetFileName($zip))" | Set-Content -LiteralPath "$dist/SHA256SUMS.txt" -Encoding ascii
Write-Host "v$version  $zip  SHA256 $hash"
