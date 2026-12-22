# Makes the downloads: a zip file and an installer, in target\package.
# Needs cargo-about, and windres and makensis on PATH.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-Location (Split-Path $PSScriptRoot)

$target = $env:CARGO_TARGET_DIR ?? 'target'
$packages = (cargo metadata --locked --format-version 1 | ConvertFrom-Json).packages
$version = ($packages | Where-Object name -eq 'backdrift').version
# Microsoft's file, which comes with the library.
$loader = Join-Path (Split-Path ($packages | Where-Object name -eq 'webview2-com-sys').manifest_path) 'x64\WebView2Loader.dll'
$name = "backdrift-$version-x64"
$output = Join-Path (Get-Location) 'target\package'
$files = Join-Path $output $name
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

Compress-Archive $files "$output\$name.zip"
makensis -V2 "-DVERSION=$version" "-DFILES=$files" "-DOUTPUT=$output\$name-setup.exe" packaging\installer.nsi

Get-ChildItem $output -File | Get-FileHash | ForEach-Object {
    "$($_.Hash.ToLower())  $(Split-Path $_.Path -Leaf)"
} | Set-Content "$output\SHA256SUMS.txt"
Get-ChildItem $output -File | Format-Table Name, Length
