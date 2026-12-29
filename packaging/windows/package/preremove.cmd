@echo off
rem Run by the installer before desk-gate's files are removed, on an uninstall
rem only (not when a newer version is replacing this one).
rem
rem "desk-gate service uninstall" stops and removes the service and takes
rem desk-gate's filters out of the firewall, so nobody stays gated by a
rem program that is no longer there. The config in ProgramData is left.
set "dir=%ProgramW6432%\desk-gate"
if not exist "%dir%\desk-gate.exe" set "dir=%ProgramFiles%\desk-gate"

taskkill.exe /F /IM desk-gate-tray.exe >nul 2>&1
"%dir%\desk-gate.exe" service uninstall

powershell.exe -NoProfile -NonInteractive -Command "$d = $env:dir; $k = 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager\Environment'; $p = (Get-Item $k).GetValue('Path', '', 'DoNotExpandEnvironmentNames'); $n = (($p -split ';') | Where-Object { $_ -ne $d }) -join ';'; if ($n -ne $p) { Set-ItemProperty $k -Name Path -Type ExpandString -Value $n; [Environment]::SetEnvironmentVariable('DESK_GATE_PATH_CHANGED', '1', 'Machine'); [Environment]::SetEnvironmentVariable('DESK_GATE_PATH_CHANGED', $null, 'Machine') }" >nul 2>&1
exit /b 0
