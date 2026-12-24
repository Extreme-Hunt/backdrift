# Tries the downloads the way people use them: runs the zip file, installs an older version,
# updates it while it is running, and removes it again.
# Changes the PC it runs on, so it only runs on GitHub, or with -AllowInstall on a PC for testing.
param([string] $Package = 'target\package', [string] $Older = 'target\older.msi', [switch] $AllowInstall)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -and -not $AllowInstall) { throw 'This installs and removes Backdrift. Use -AllowInstall on a PC for testing.' }

$folder = "$env:LOCALAPPDATA\Programs\Backdrift"
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
if (Test-Path $folder) { throw "$folder exists already" }
$msi = Get-Item "$Package\*.msi"
$zip = Get-Item "$Package\*-portable.zip"
$version = $msi.Name -replace '^backdrift-(.+)-windows-x64\.msi$', '$1'
$work = (New-Item -ItemType Directory (Join-Path ([IO.Path]::GetTempPath()) "backdrift-$(New-Guid)")).FullName

function Confirm-That([string] $What, $Result) {
    if (-not $Result) { throw "Not true: $What" }
    "ok   $What"
}
function Get-Version([string] $Program) {
    $process = Start-Process $Program --version -PassThru -NoNewWindow -RedirectStandardOutput "$work\version.txt"
    $null = $process.Handle
    if (-not $process.WaitForExit(30000)) { $process.Kill(); throw "$Program --version does not end" }
    "$(Get-Content "$work\version.txt" -Raw)".Trim()
}
function Invoke-Installer([string] $Action, [string] $File) {
    $process = Start-Process msiexec "$Action `"$File`" /qn /norestart /l*v `"$work\installer.log`"" -PassThru
    $null = $process.Handle
    if (-not $process.WaitForExit(180000)) { $process.Kill(); throw "msiexec $Action does not end" }
    if ($process.ExitCode) {
        Get-Content "$work\installer.log" -Tail 60 | Write-Host
        throw "msiexec $Action ended with $($process.ExitCode)"
    }
}
# What Windows Installer itself says, because the list of apps in the registry has several places.
function Get-Installed {
    $installer = New-Object -ComObject WindowsInstaller.Installer
    foreach ($product in $installer.ProductsEx('', '', 7)) {
        if ($product.InstallProperty('InstalledProductName') -eq 'Backdrift') {
            $scope = $product.Context -eq 4 ? 'everyone' : 'this user'
            "$($product.InstallProperty('VersionString')) for $scope"
        }
    }
}
function Get-Running { Get-Process backdrift, backdrift-library -ErrorAction SilentlyContinue }
function Start-Both {
    Start-Process "$folder\backdrift.exe"
    $deadline = (Get-Date).AddSeconds(30)
    while (@(Get-Running).Count -lt 3 -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 200 }
    Start-Sleep 5
    Get-Content "$env:APPDATA\backdrift\*.log" | Write-Host
    Confirm-That 'the app, a player and the library window run' (@(Get-Running).Count -eq 3)
}

try {
    Expand-Archive $zip $work
    $unpacked = Get-Item "$work\*-portable"
    Confirm-That 'the zip file runs' ((Get-Version "$unpacked\backdrift.exe") -eq "Backdrift $version")

    Invoke-Installer /i (Resolve-Path $Older).Path
    Confirm-That 'the older version is installed' ((Get-Installed) -eq '0.0.1 for this user')
    Confirm-That 'it is in the Start menu' (Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Backdrift.lnk")
    New-Item $run -Force | Out-Null
    Set-ItemProperty $run Backdrift "`"$folder\backdrift.exe`" start"
    Start-Both

    Invoke-Installer /i $msi.FullName
    Confirm-That 'the update closed both' (-not (Get-Running))
    Confirm-That 'the app closed properly' ((Get-Content "$env:APPDATA\backdrift\backdrift.log" -Tail 1) -match 'stopped$')
    Confirm-That 'only the new version is installed' ("$(Get-Installed)" -eq "$version for this user")
    Confirm-That 'the new version runs' ((Get-Version "$folder\backdrift.exe") -eq "Backdrift $version")
    foreach ($file in Get-ChildItem $unpacked) {
        Confirm-That "$($file.Name) is the same as in the zip file" ((Get-FileHash $file).Hash -eq (Get-FileHash "$folder\$($file.Name)").Hash)
    }
    Confirm-That 'the update kept "Start with Windows"' ((Get-ItemProperty $run).Backdrift)
    Start-Both

    $app, $player = Get-Process backdrift | Sort-Object StartTime
    $log = "$env:APPDATA\backdrift\backdrift.log"
    $before = @(Select-String ': playing ' $log).Count
    $player.Kill()
    $deadline = (Get-Date).AddSeconds(20)
    while (@(Select-String ': playing ' $log).Count -eq $before -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 200 }
    Confirm-That 'a wallpaper that crashes comes back' (@(Select-String ': playing ' $log).Count -gt $before)
    Confirm-That 'the app did not crash with it' (-not $app.HasExited)

    Invoke-Installer /x $msi.FullName
    Confirm-That 'removing it closed both' (-not (Get-Running))
    Confirm-That 'the program files are gone' (-not (Test-Path $folder))
    Confirm-That 'Windows no longer lists it' (-not (Get-Installed))
    Confirm-That 'it is no longer in the Start menu' (-not (Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Backdrift.lnk"))
    Confirm-That '"Start with Windows" is gone' (-not (Get-ItemProperty $run).Backdrift)
    Confirm-That 'the wallpapers are still there' (Test-Path "$([Environment]::GetFolderPath('MyVideos'))\Backdrift\*.glsl")
} finally {
    Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
}
