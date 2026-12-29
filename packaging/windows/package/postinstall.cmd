@echo off
rem Run by the installer after desk-gate's files are in place, on a first
rem install and on an upgrade.
rem
rem It registers the service the way "desk-gate service install" always does
rem (that also writes a config if there is none), puts the program's folder on
rem the machine's PATH, and starts the service again if preinstall.cmd stopped
rem it. A first install starts nothing.
set "dir=%ProgramW6432%\desk-gate"
if not exist "%dir%\desk-gate.exe" set "dir=%ProgramFiles%\desk-gate"

rem Not "if errorlevel 1": a program that cannot start at all ends with a
rem negative number, and that asks for 1 or more.
"%dir%\desk-gate.exe" service install || exit /b 1

rem PATH is read and written unexpanded, so entries such as %%SystemRoot%% stay
rem as they are. Setting and clearing a variable afterwards is what tells
rem running programs the environment changed. A failure here is not worth
rem undoing the install for.
powershell.exe -NoProfile -NonInteractive -Command "$d = $env:dir; $k = 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager\Environment'; $p = (Get-Item $k).GetValue('Path', '', 'DoNotExpandEnvironmentNames'); if (($p -split ';') -notcontains $d) { Set-ItemProperty $k -Name Path -Type ExpandString -Value ($p.TrimEnd(';') + ';' + $d); [Environment]::SetEnvironmentVariable('DESK_GATE_PATH_CHANGED', '1', 'Machine'); [Environment]::SetEnvironmentVariable('DESK_GATE_PATH_CHANGED', $null, 'Machine') }" >nul 2>&1

set "note=%SystemRoot%\Temp\desk-gate-was-running"
if exist "%note%" (
    del "%note%" >nul 2>&1
    "%dir%\desk-gate.exe" service start
)
exit /b 0
