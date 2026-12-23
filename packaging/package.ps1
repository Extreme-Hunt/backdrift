# Makes the downloads in target\package: an installer (.msi), a portable zip file and checksums.
# Also makes target\older.msi, the same installer with a lower version, to try updating with.
# Needs cargo-about, windres on PATH, and WiX (see install-wix.ps1).
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-Location (Split-Path $PSScriptRoot)

$target = $env:CARGO_TARGET_DIR ?? 'target'
$packages = (cargo metadata --locked --format-version 1 | ConvertFrom-Json).packages
$version = ($packages | Where-Object name -eq 'backdrift').version
# Microsoft's file, which comes with the library.
$loader = Join-Path (Split-Path ($packages | Where-Object name -eq 'webview2-com-sys').manifest_path) 'x64\WebView2Loader.dll'
# The installer only knows numbers, and could not tell 0.2.0-beta from 0.2.0.
if ($version -notmatch '^\d+\.\d+\.\d+$') { throw "The version $version is not like 1.2.3" }
$name = "backdrift-$version-windows-x64"
$output = Join-Path (Get-Location) 'target\package'
$files = Join-Path $output "$name-portable"
if (Test-Path $output) { Remove-Item $output -Recurse -Force }
New-Item -ItemType Directory $files | Out-Null

# The compiler puts the names of source files in the programs. Not those of this PC, which can
# contain the name of its user. Comes on top of the flags in .cargo\config.toml.
$cargoHome = $env:CARGO_HOME ?? "$HOME\.cargo"
$private = @{ $cargoHome = 'cargo'; (rustc --print sysroot) = 'rust'; (Get-Location).Path = 'backdrift' }
$flags = $private.GetEnumerator() | ForEach-Object { "'--remap-path-prefix=$($_.Key)=$($_.Value)'" }
cargo build --release --locked --workspace --config "target.x86_64-pc-windows-gnu.rustflags=[$($flags -join ',')]"
foreach ($program in Get-ChildItem "$target\release\backdrift*.exe") {
    $bytes = [IO.File]::ReadAllBytes($program)
    foreach ($text in [Text.Encoding]::Latin1.GetString($bytes), [Text.Encoding]::Unicode.GetString($bytes)) {
        if ($text.Contains($HOME, 'OrdinalIgnoreCase')) { throw "$($program.Name) contains $HOME" }
    }
}
Copy-Item "$target\release\backdrift.exe", "$target\release\backdrift-library.exe", "$target\release\backdrift-web.exe", $loader $files
Copy-Item LICENSE "$files\LICENSE.txt"
cargo about generate --workspace --locked --fail -c packaging\about.toml -o "$files\THIRD-PARTY-LICENSES.txt" packaging\licenses.hbs
Get-Content packaging\other-licenses.txt | Add-Content "$files\THIRD-PARTY-LICENSES.txt"

Compress-Archive $files "$files.zip"

# The installer shows the license in this format.
$license = Join-Path (Get-Location) 'target\license.rtf'
$text = (Get-Content LICENSE -Raw) -replace '\r' -replace '([\\{}])', '\$1' -replace '\n\n', '\par\par ' -replace '\n', ' '
Set-Content $license "{\rtf1\ansi{\fonttbl{\f0 Segoe UI;}}\f0\fs18 $text}" -Encoding ascii
foreach ($installer in @{ Version = $version; Path = "$output\$name.msi" }, @{ Version = '0.0.1'; Path = 'target\older.msi' }) {
    wix build packaging\backdrift.wxs -arch x64 -pdbtype none -ext WixToolset.UI.wixext -ext WixToolset.Util.wixext `
        -d "Version=$($installer.Version)" -d "Files=$files" -d "Icon=assets\backdrift.ico" -d "License=$license" -o $installer.Path
}

$sums = Get-ChildItem $output -File | Get-FileHash | ForEach-Object { "$($_.Hash.ToLower())  $(Split-Path $_.Path -Leaf)`n" }
# `sha256sum -c` does not understand the line endings of Windows.
Set-Content "$output\SHA256SUMS.txt" (-join $sums) -NoNewline
Get-ChildItem $output -File | Format-Table Name, Length
