# Install desk-gate's Windows installer, look at what it did, install it again
# over a running service as an upgrade would, and uninstall it.
#
#   scripts/check-msi.ps1 [-Msi desk-gate-windows-x86_64.msi]
#
# Needs an elevated prompt on a machine to throw away: it installs the real
# service and changes the machine's PATH. CI's Windows runner is one.
param([string]$Msi = "desk-gate-windows-x86_64.msi")
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$msiPath = (Resolve-Path $Msi).Path
$logs = Split-Path -Parent $msiPath

$version = (Select-String -Path (Join-Path $root "Cargo.toml") -Pattern '^version = "(.*)"$' |
    Select-Object -First 1).Matches.Groups[1].Value
if (-not $version) { throw "no version in Cargo.toml" }

$sum = (Get-Content "$msiPath.sha256" -ErrorAction Stop).Split(" ")[0]
if ((Get-FileHash -Algorithm SHA256 $msiPath).Hash.ToLower() -ne $sum) {
    throw "check-msi: the installer does not match its SHA-256 file"
}

function Fail($what) {
    foreach ($log in Get-ChildItem $logs -Filter "msi-*.log") {
        Write-Host "---- last lines of $($log.Name)"
        Get-Content $log.FullName -Tail 80
    }
    throw "check-msi: $what"
}
function Invoke-Installer($arguments, $what) {
    $process = Start-Process msiexec.exe -ArgumentList $arguments -Wait -PassThru
    if ($process.ExitCode -ne 0) { Fail "$what ended with $($process.ExitCode)" }
}
function Test-Service { $null -ne (Get-Service -Name desk-gate -ErrorAction SilentlyContinue) }
function Get-MachinePath {
    (Get-Item 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager\Environment').GetValue(
        'Path', '', 'DoNotExpandEnvironmentNames') -split ';'
}

$folder = Join-Path $env:ProgramFiles "desk-gate"
$installed = Join-Path $folder "desk-gate.exe"
$tray = Join-Path $folder "desk-gate-tray.exe"
$shortcut = Join-Path $env:ProgramData "Microsoft\Windows\Start Menu\Programs\desk-gate.lnk"
$config = Join-Path $env:ProgramData "desk-gate\desk-gate.toml"
if (Test-Service) { Fail "this machine already has a desk-gate service" }
$pathBefore = Get-MachinePath

Invoke-Installer @("/i", "`"$msiPath`"", "/qn", "/norestart", "/l*v", "`"$logs\msi-install.log`"") "the install"
if (-not (Test-Path $installed)) { Fail "the program is not in $folder" }
$said = & $installed --version
if ($said -ne "desk-gate $version") { Fail "the installed program says '$said', not $version" }
if (-not (Test-Service)) { Fail "the install did not register the service" }
$service = Get-Service -Name desk-gate
if ($service.Status -ne "Stopped") { Fail "a first install started the service ($($service.Status))" }
if ($service.StartType -ne "Automatic") { Fail "the service does not start at boot ($($service.StartType))" }
if (-not (Test-Path $config)) { Fail "the install wrote no config" }
$pathNow = Get-MachinePath
if ($pathNow -notcontains $folder) { Fail "$folder is not on the machine's PATH" }
if (Compare-Object $pathBefore ($pathNow | Where-Object { $_ -ne $folder })) {
    Fail "the install changed other entries of the machine's PATH"
}
if (-not (Test-Path $tray)) { Fail "the tray app is not in $folder" }
if (-not (Test-Path $shortcut)) { Fail "the tray app is not in the Start menu" }
# The entry names a component of the installer's, not a path, so Windows
# Installer is asked which file that is. It takes only plain values, hence the casts:
# what comes out of a command or a pipeline is wrapped.
$windowsInstaller = New-Object -ComObject WindowsInstaller.Installer
function Get-Property($object, $name, [object[]]$arguments) {
    $object.GetType().InvokeMember($name, "GetProperty", $null, $object, $arguments)
}
$entry = Get-Property $windowsInstaller "ShortcutTarget" @([string]$shortcut)
$product = Get-Property $entry "StringData" @([int]1)
$component = Get-Property $entry "StringData" @([int]3)
$target = Get-Property $windowsInstaller "ComponentPath" @([string]$product, [string]$component)
if ($target -ne $tray) { Fail "the Start menu entry starts '$target'" }
$icon = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut).IconLocation -replace ",-?\d+$", ""
if (-not $icon -or -not (Test-Path $icon)) { Fail "the Start menu entry has no icon ('$icon')" }
function Get-LoginEntry {
    (Get-Item 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Run').GetValue('desk-gate-tray')
}
if ((Get-LoginEntry) -ne "`"$tray`" --hidden") { Fail "at login it would start '$(Get-LoginEntry)'" }
Write-Host "installed: $said, the tray app in the Start menu and at login, service registered and not started, config written, on PATH"

# The service the installer registered starts.
& $installed service start
if ($LASTEXITCODE -ne 0) { Fail "the installed service did not start" }
& $installed status

# Installing over a running service, as an upgrade does: it is stopped for
# the copy and running again afterwards, and a config is left alone.
Add-Content $config "# mine"
# The tray app is open meanwhile, so its program is in use.
$open = Start-Process $tray -ArgumentList "--hidden" -PassThru
Start-Sleep -Seconds 5
if ($open.HasExited) { Fail "the tray app did not stay open (it ended with $($open.ExitCode))" }
Invoke-Installer @("/i", "`"$msiPath`"", "/qn", "/norestart", "REINSTALL=ALL", "REINSTALLMODE=amus",
    "/l*v", "`"$logs\msi-reinstall.log`"") "the reinstall"
if ((Get-Service -Name desk-gate).Status -ne "Running") { Fail "the service was not started again after a reinstall" }
if (-not $open.HasExited) { Fail "a reinstall left the old tray app running" }
if ((Get-Content $config -Tail 1) -ne "# mine") { Fail "a reinstall changed the config" }
if ((Get-MachinePath | Where-Object { $_ -eq $folder }).Count -ne 1) { Fail "a reinstall put $folder on PATH twice" }
Write-Host "reinstalled over a running service: running again, config untouched"

Invoke-Installer @("/x", "`"$msiPath`"", "/qn", "/norestart", "/l*v", "`"$logs\msi-uninstall.log`"") "the uninstall"
if (Test-Path $installed) { Fail "the uninstall left the program behind" }
if ((Test-Path $tray) -or (Test-Path $shortcut)) { Fail "the uninstall left the tray app behind" }
if (Get-LoginEntry) { Fail "the uninstall left the login entry behind" }
if (Test-Service) { Fail "the uninstall left the service behind" }
if (-not (Test-Path $config)) { Fail "the uninstall removed the config" }
if (Compare-Object $pathBefore (Get-MachinePath)) { Fail "the machine's PATH is not what it was before the install" }
Write-Host "uninstalled: program and service gone, config kept, PATH as it was"
Remove-Item -Recurse -Force (Join-Path $env:ProgramData "desk-gate")
