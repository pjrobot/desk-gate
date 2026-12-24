@echo off
rem Run by the installer before desk-gate's files are copied, on a first
rem install and on an upgrade.
rem
rem A service that is running is stopped, so its program can be replaced, and
rem a note is left for postinstall.cmd to start it again. Stopping the service
rem leaves its block in the firewall, so nobody is let in during an upgrade.
set "note=%SystemRoot%\Temp\desk-gate-was-running"
del "%note%" >nul 2>&1
sc.exe query desk-gate 2>nul | find "RUNNING" >nul
if errorlevel 1 exit /b 0
echo yes>"%note%"
net.exe stop desk-gate >nul 2>&1
exit /b 0
