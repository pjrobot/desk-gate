"""Windows 11, installed unattended from Microsoft's ISO, which is given and not
fetched. Microsoft's OpenSSH server is put in it from its own releases: the
copy Windows Update offers can take a quarter of an hour to arrive."""

import base64
import hashlib
import os
import subprocess
import time
import urllib.request
from xml.sax.saxutils import escape

import machine
from machine import GuestError, wait_until

USER, PASSWORD, GATED_USER = "desk", "desk", "gated"
READY = "desk-gate-base: ready"
FIRMWARE = "/usr/share/edk2/x64"
EDITION = "Windows 11 Pro"
OPENSSH = "OpenSSH-Win64-v10.4.0.0.msi"
OPENSSH_FROM = "https://github.com/PowerShell/Win32-OpenSSH/releases/download/10.4.0.0p1-Preview/"
OPENSSH_SHA256 = "788d8643464a01eb63640a2fd746f9ed23d106b5a901a35f88dc8cd40e446ac9"

# What the gated clients come for: it sends back what it is sent.
ECHO = """using System.Net;
using System.Net.Sockets;
using System.Threading;

class Echo {
    static void Main() {
        var listener = new TcpListener(IPAddress.Any, %d);
        listener.Start();
        while (true) {
            var client = listener.AcceptTcpClient();
            new Thread(() => {
                try {
                    var stream = client.GetStream();
                    var data = new byte[1024];
                    int count;
                    while ((count = stream.Read(data, 0, data.Length)) > 0) stream.Write(data, 0, count);
                } catch (System.IO.IOException) { }
                client.Close();
            }) { IsBackground = true }.Start();
        }
    }
}
""" % machine.PORT

# Run once, elevated, at the first login. What it says goes to the serial port.
SETUP = r"""# Global, or the cmdlets that come from modules do not heed it.
$global:ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$port = New-Object System.IO.Ports.SerialPort COM1, 115200
$port.Open()
function Say($text) { $port.Write("$text`r`n") }
try {
    $here = Split-Path -Parent $PSCommandPath
    Say "setup: started on build $([Environment]::OSVersion.Version)"

    # The service that is gated, from boot, for everyone on the network.
    $csc = "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
    New-Item -ItemType Directory -Force C:\vm | Out-Null
    & $csc /nologo /out:C:\vm\echo.exe "$here\echo.cs"
    if ($LASTEXITCODE) { throw 'the echo service did not compile' }
    $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit 0
    Register-ScheduledTask -TaskName vm-echo -User SYSTEM -RunLevel Highest -Settings $settings `
        -Action (New-ScheduledTaskAction -Execute C:\vm\echo.exe) `
        -Trigger (New-ScheduledTaskTrigger -AtStartup) | Out-Null
    New-NetFirewallRule -DisplayName vm-echo -Direction Inbound -Protocol TCP -LocalPort @PORT@ -Action Allow | Out-Null
    Say 'setup: echo service done'

    # SSH, with one key for both accounts.
    $install = Start-Process msiexec.exe -ArgumentList "/i `"$here\@OPENSSH@`" /qn /norestart ADDLOCAL=Server" -Wait -PassThru
    if ($install.ExitCode) { throw "installing OpenSSH ended with $($install.ExitCode)" }
    Stop-Service sshd
    New-Item -ItemType Directory -Force C:\ProgramData\ssh | Out-Null
    Copy-Item "$here\key.pub" C:\ProgramData\ssh\vm_keys
    icacls C:\ProgramData\ssh\vm_keys /inheritance:r /grant 'SYSTEM:F' 'Administrators:F' 'Users:R' | Out-Null
    [IO.File]::WriteAllText('C:\ProgramData\ssh\sshd_config', @"
AuthorizedKeysFile __PROGRAMDATA__/ssh/vm_keys
StrictModes no
PasswordAuthentication no
"@)
    Set-Service sshd -StartupType Automatic
    New-NetFirewallRule -DisplayName vm-ssh -Direction Inbound -Protocol TCP -LocalPort 22 -Action Allow | Out-Null
    Start-Service sshd
    Say 'setup: ssh done'

    # Nothing may blank, sleep or restart the machine in the middle of a run.
    foreach ($what in 'monitor-timeout-ac', 'standby-timeout-ac', 'hibernate-timeout-ac') { powercfg /change $what 0 }
    powercfg /hibernate off

    # The desk's account is logged in at boot.
    $logon = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon'
    Set-ItemProperty $logon AutoAdminLogon 1
    Set-ItemProperty $logon DefaultUserName @USER@
    Set-ItemProperty $logon DefaultPassword @PASSWORD@
    Remove-ItemProperty $logon AutoLogonCount -ErrorAction SilentlyContinue
    Say '@READY@'
} catch {
    Say "setup: FAILED: $_ $($_.ScriptStackTrace)"
}
$port.Close()
shutdown /s /t 5
""".replace("@PORT@", str(machine.PORT)).replace("@USER@", USER).replace("@PASSWORD@", PASSWORD).replace("@READY@", READY).replace("@OPENSSH@", OPENSSH)

COMPONENT = ('<component name="{}" processorArchitecture="amd64" publicKeyToken="31bf3856ad364e35"'
             ' language="neutral" versionScope="nonSxS">{}</component>')


def account(name, group):
    return (f'<LocalAccount wcm:action="add"><Name>{name}</Name><Group>{group}</Group>'
            f"<Password><Value>{PASSWORD}</Value><PlainText>true</PlainText></Password></LocalAccount>")


def commands(tag, item, lines, path):
    return f"<{tag}>" + "".join(
        f'<{item} wcm:action="add"><Order>{i}</Order><{path}>{escape(line)}</{path}></{item}>'
        for i, line in enumerate(lines, 1)) + f"</{tag}>"


def answers():
    """Windows Setup's answer file."""
    language = ("<InputLocale>en-US</InputLocale><SystemLocale>en-US</SystemLocale>"
                "<UILanguage>en-US</UILanguage><UserLocale>en-US</UserLocale>")
    partitions = (("EFI", 260), ("MSR", 16), ("Primary", None))
    create = "".join(f'<CreatePartition wcm:action="add"><Order>{i}</Order><Type>{kind}</Type>'
                     + (f"<Size>{size}</Size>" if size else "<Extend>true</Extend>") + "</CreatePartition>"
                     for i, (kind, size) in enumerate(partitions, 1))
    modify = ('<ModifyPartition wcm:action="add"><Order>1</Order><PartitionID>1</PartitionID><Format>FAT32</Format></ModifyPartition>'
              '<ModifyPartition wcm:action="add"><Order>2</Order><PartitionID>3</PartitionID><Format>NTFS</Format><Letter>C</Letter></ModifyPartition>')
    pe = (COMPONENT.format("Microsoft-Windows-International-Core-WinPE",
                           "<SetupUILanguage><UILanguage>en-US</UILanguage></SetupUILanguage>" + language)
          + COMPONENT.format("Microsoft-Windows-Setup",
                             f'<DiskConfiguration><Disk wcm:action="add"><DiskID>0</DiskID><WillWipeDisk>true</WillWipeDisk>'
                             f"<CreatePartitions>{create}</CreatePartitions><ModifyPartitions>{modify}</ModifyPartitions></Disk></DiskConfiguration>"
                             '<ImageInstall><OSImage><InstallFrom><MetaData wcm:action="add"><Key>/IMAGE/NAME</Key>'
                             f"<Value>{EDITION}</Value></MetaData></InstallFrom>"
                             "<InstallTo><DiskID>0</DiskID><PartitionID>3</PartitionID></InstallTo></OSImage></ImageInstall>"
                             "<UserData><AcceptEula>true</AcceptEula><ProductKey><WillShowUI>OnError</WillShowUI></ProductKey></UserData>"))
    policy = r"reg add HKLM\SOFTWARE\Policies\Microsoft\Windows\{} /v {} /t REG_DWORD /d {} /f".format
    # Not an account's name: Windows would take the one for the other, and leave the account out
    # of its group.
    specialize = (COMPONENT.format("Microsoft-Windows-Shell-Setup", "<ComputerName>GATE-VM</ComputerName>")
                  + COMPONENT.format("Microsoft-Windows-Deployment", commands("RunSynchronous", "RunSynchronousCommand", (
                      # Encrypting the disk would tie the image to a TPM.
                      r"reg add HKLM\SYSTEM\CurrentControlSet\Control\BitLocker /v PreventDeviceEncryption /t REG_DWORD /d 1 /f",
                      # Smart App Control refuses unsigned programs, which is what is tested.
                      r"reg add HKLM\SYSTEM\CurrentControlSet\Control\CI\Policy /v VerifiedAndReputablePolicyState /t REG_DWORD /d 0 /f",
                      policy(r"WindowsUpdate\AU", "NoAutoUpdate", 1),
                      policy("OOBE", "DisablePrivacyExperience", 1),
                      "net accounts /maxpwage:unlimited",
                  ), "Path")))
    run = ("powershell -NoProfile -ExecutionPolicy Bypass -Command \"& "
           "((Get-Volume -FileSystemLabel ANSWERS).DriveLetter + ':\\setup.ps1')\"")
    oobe = (COMPONENT.format("Microsoft-Windows-International-Core", language)
            + COMPONENT.format("Microsoft-Windows-Shell-Setup",
                               f"<AutoLogon><Enabled>true</Enabled><LogonCount>5</LogonCount><Username>{USER}</Username>"
                               f"<Password><Value>{PASSWORD}</Value><PlainText>true</PlainText></Password></AutoLogon>"
                               "<OOBE><HideEULAPage>true</HideEULAPage><HideOnlineAccountScreens>true</HideOnlineAccountScreens>"
                               "<HideWirelessSetupInOOBE>true</HideWirelessSetupInOOBE><ProtectYourPC>3</ProtectYourPC></OOBE>"
                               f"<UserAccounts><LocalAccounts>{account(USER, 'Administrators')}{account(GATED_USER, 'Users')}</LocalAccounts></UserAccounts>"
                               + commands("FirstLogonCommands", "SynchronousCommand", (run,), "CommandLine")))
    passes = (("windowsPE", pe), ("specialize", specialize), ("oobeSystem", oobe))
    return ('<?xml version="1.0" encoding="utf-8"?>\n<unattend xmlns="urn:schemas-microsoft-com:unattend"'
            ' xmlns:wcm="http://schemas.microsoft.com/WMIConfig/2002/State">'
            + "".join(f'<settings pass="{name}">{body}</settings>' for name, body in passes) + "</unattend>\n")


class Guest:
    slug, title, desktop = "windows-11", "Windows 11", "the Windows desktop"
    app_package = None  # the app is in the installer
    has_app = True
    package = "desk-gate-windows-x86_64.msi"
    user = USER
    gates_accounts = False  # `users` are refused overrides here, and nothing else
    engine = None
    # What shuts the gate on a daemon that hangs is a thread of its own process, and freezing
    # the process from outside freezes that too.
    shuts_when_frozen = False
    firewall_check = True

    def __init__(self, vm):
        self.vm = vm

    @staticmethod
    def machine(disk, work, key, show, extra=()):
        """Hardware that Windows has drivers for, and UEFI with Secure Boot's
        machinery in it, which Windows 11 asks for."""
        variables = os.path.join(work, "efivars.fd")
        if not os.path.exists(variables):
            with open(f"{FIRMWARE}/OVMF_VARS.4m.fd", "rb") as source, open(variables, "wb") as f:
                f.write(source.read())
        # The clocks and timers Windows expects of a hypervisor. Without them it can stop dead.
        cpu = ("host,hv-relaxed,hv-vapic,hv-spinlocks=0x1fff,hv-time,hv-vpindex,hv-runtime,"
               "hv-synic,hv-stimer,hv-frequencies,hv-reenlightenment,hv-tlbflush,hv-ipi")
        return machine.Machine(disk, work, key, USER, show=show, disk_device="nvme,serial=desk",
                               network_device="e1000e", display_device="VGA", cpu=cpu, extra=(
            "-machine", "smm=on", "-global", "driver=cfi.pflash01,property=secure,value=on",
            "-drive", f"if=pflash,unit=0,format=raw,readonly=on,file={FIRMWARE}/OVMF_CODE.secboot.4m.fd",
            "-drive", f"if=pflash,unit=1,format=raw,file={variables}",
            "-rtc", "base=localtime,driftfix=slew", "-global", "kvm-pit.lost_tick_policy=delay", *extra))

    @staticmethod
    def openssh(cache):
        path = os.path.join(cache, OPENSSH)
        if not os.path.exists(path):
            with urllib.request.urlopen(OPENSSH_FROM + OPENSSH, timeout=60) as body:
                data = body.read()
            if hashlib.sha256(data).hexdigest() != OPENSSH_SHA256:
                raise GuestError(f"{OPENSSH}: its checksum is not the expected one")
            with open(path + ".part", "wb") as f:
                f.write(data)
            os.rename(path + ".part", path)
        return path

    @classmethod
    def build(cls, cache, work, key, show, rebuild=False, iso=None):
        with open(key + ".pub") as f:
            files = {"autounattend.xml": answers(), "setup.ps1": SETUP, "echo.cs": ECHO, "key.pub": f.read()}
        recipe = hashlib.sha256("\0".join((*files.values(), OPENSSH_SHA256)).encode()).hexdigest()[:12]
        base = os.path.join(cache, f"{cls.slug}-{recipe}.qcow2")
        if os.path.exists(base) and not rebuild:
            return base
        if not iso:
            raise GuestError("there is no Windows image yet: give Microsoft's Windows 11 ISO with --iso, to build one")
        openssh = cls.openssh(cache)
        print(f"building the {cls.title} image (once; it installs Windows)", flush=True)
        # A removable disk is where Setup looks for its answers.
        seed = os.path.join(work, "answers.img")
        with open(seed, "wb") as f:
            f.truncate(32 << 20)
        subprocess.run(["mkfs.vfat", "-n", "ANSWERS", seed], check=True, stdout=subprocess.DEVNULL)
        for name, text in files.items():
            path = os.path.join(work, name)
            with open(path, "w", newline="") as f:
                f.write(text.replace("\n", "\r\n"))
            subprocess.run(["mcopy", "-i", seed, path, "::" + name], check=True)
        subprocess.run(["mcopy", "-i", seed, openssh, "::" + OPENSSH], check=True)
        tpm, tpm_socket = os.path.join(work, "tpm"), os.path.join(work, "tpm.sock")
        os.makedirs(tpm)
        part = os.path.join(work, "base.qcow2")
        subprocess.run(["qemu-img", "create", "-q", "-f", "qcow2", part, "80G"], check=True)
        emulator = subprocess.Popen(["swtpm", "socket", "--tpm2", "--tpmstate", f"dir={tpm}",
                                     "--ctrl", f"type=unixio,path={tpm_socket}", "--terminate"])
        vm = None
        try:
            if not wait_until(lambda: os.path.exists(tpm_socket), 10):
                raise GuestError("swtpm opened no socket")
            vm = cls.machine(part, work, key, show, extra=(
                "-chardev", f"socket,id=tpm,path={tpm_socket}", "-tpmdev", "emulator,id=tpm0,chardev=tpm",
                "-device", "tpm-crb,tpmdev=tpm0",
                "-drive", f"file={iso.replace(',', ',,')},if=none,id=iso,media=cdrom,readonly=on",
                "-device", "ide-cd,drive=iso,bootindex=2",
                "-drive", f"file={seed},if=none,id=answers,format=raw",
                "-device", "usb-storage,drive=answers,removable=on",
            ))
            # "Press any key to boot from CD": it is asked once, while the disk is empty.
            for _ in range(20):
                vm.press("ret")
                time.sleep(0.5)
            # Setup asks for a product key, which this has none of: click "I don't have a product
            # key". Clicked before the question is there, the place is empty.
            for _ in range(12):
                time.sleep(15)
                if os.stat(part).st_blocks * 512 > 50 << 20:
                    break  # it is installing
                vm.click(399 / 1280, 574 / 800)
            try:
                vm.process.wait(60 * 60)
            except subprocess.TimeoutExpired:
                vm.screenshot(os.path.join(work, "screen.png"))
                raise GuestError(f"the image was not ready after an hour: see {work}") from None
            with open(vm.serial, errors="replace") as f:
                if not any(line.strip() == READY for line in f):
                    raise GuestError(f"setting the image up failed: see {vm.serial}")
        finally:
            if vm:
                vm.stop()
            emulator.terminate()
            emulator.wait()
        os.rename(part, base)
        return base

    # --- the desk ---

    def powershell(self, script, timeout=60):
        script = "$ErrorActionPreference = 'Stop'; $ProgressPreference = 'SilentlyContinue'\n" + script
        encoded = base64.b64encode(script.encode("utf-16-le")).decode()
        done = self.vm.try_run(f"powershell -NoProfile -NonInteractive -EncodedCommand {encoded}", timeout)
        if done.returncode != 0:
            raise GuestError(f"`{script.splitlines()[-1]}` failed ({done.returncode}): {(done.stderr or done.stdout).strip()[-600:]}")
        return done.stdout.strip()

    def versions(self):
        return self.powershell(
            "$v = Get-ItemProperty 'HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion'\n"
            "\"$((Get-CimInstance Win32_OperatingSystem).Caption) $($v.DisplayVersion), build $($v.CurrentBuild).$($v.UBR)\"")

    def boot_id(self):
        return self.powershell("(Get-CimInstance Win32_OperatingSystem).LastBootUpTime.Ticks")

    def running(self, program):
        return program.lower() in self.vm.run(f'tasklist /NH /FI "IMAGENAME eq {program}"').lower()

    def locked(self):
        """The lock screen and the login screen are one program."""
        return self.running("LogonUI.exe")

    def wait_for_desktop(self, seconds=180):
        if not wait_until(lambda: self.running("explorer.exe") and not self.locked(), seconds, every=1):
            raise GuestError(f"no desktop after {seconds} s")
        time.sleep(10)  # keys are ignored while the desktop is still drawing itself

    def touch(self):
        """Real input that does nothing. Not Shift: five of those ask about Sticky Keys."""
        self.vm.press("ctrl")

    def lock(self):
        self.vm.press("meta_l", "l")
        if not wait_until(self.locked, 10):
            raise GuestError("Win+L did not lock the screen")
        time.sleep(2)  # it takes no keys while it slides in

    def unlock(self):
        self.vm.press("ctrl")
        time.sleep(2)  # the clock slides away and the password box takes over
        self.vm.type(PASSWORD)
        self.vm.press("ret")
        if not wait_until(lambda: not self.locked(), 15):
            raise GuestError("the password did not unlock the screen")

    def in_use(self):
        self.touch()
        if self.locked():
            self.unlock()

    # --- the package ---

    def put(self, source, target):
        argv = self.vm.ssh_argv()
        # -O: by scp's old protocol, for which Windows has the other end. sftp's is not on the PATH.
        argv = ["scp", "-O", *("-P" if a == "-p" else a for a in argv[1:-1]), source, f"{argv[-1]}:{target}"]
        done = subprocess.run(argv, capture_output=True, text=True, stdin=subprocess.DEVNULL, timeout=120)
        if done.returncode:
            raise GuestError(f"could not copy {source}: {done.stderr.strip()}")

    def installer(self, arguments):
        code = self.powershell(f"(Start-Process msiexec.exe -ArgumentList '{arguments} /qn /norestart /l*v C:\\vm\\msi.log'"
                               " -Wait -PassThru).ExitCode", 300)
        if code != "0":
            raise GuestError(f"msiexec {arguments} ended with {code}")
        # A new login gets the PATH that sshd was started with.
        self.powershell("Restart-Service sshd")

    def install(self, package):
        self.put(package, "C:/vm/" + self.package)
        self.installer("/i C:\\vm\\" + self.package)

    def products(self):
        return self.powershell(
            "Get-ItemProperty 'HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*'"
            " | Where-Object { $_.PSObject.Properties['DisplayName'] -and $_.DisplayName -eq 'desk-gate' }"
            " | ForEach-Object PSChildName").split()

    def remove(self):
        for product in self.products():
            self.installer("/x " + product)

    def app_installed(self):
        return self.powershell("Test-Path 'C:\\Program Files\\desk-gate\\desk-gate-tray.exe'") == "True"

    def app_pid(self):
        return int(self.powershell("Get-Process desk-gate-tray -ErrorAction SilentlyContinue"
                                   " | Select-Object -First 1 -ExpandProperty Id; exit 0") or 0)  # none is no failure

    def open_app(self):
        """Opens the app as a person does: the Start menu's search, and Enter."""
        self.vm.press("meta_l")
        time.sleep(2)
        for key in ("d", "e", "s", "k", "minus", "g", "a", "t", "e"):
            self.vm.press(key)
        time.sleep(4)
        self.vm.press("ret")

    def quit_app(self):
        self.vm.run("taskkill /F /IM desk-gate-tray.exe")

    def configure(self, text):
        path = os.path.join(self.vm.work, "desk-gate.toml")
        with open(path, "w") as f:
            f.write(text + "\n")
        self.put(path, "C:/ProgramData/desk-gate/desk-gate.toml")

    def config(self):
        return self.vm.run("type C:\\ProgramData\\desk-gate\\desk-gate.toml")

    def start(self):
        self.vm.run("desk-gate service start")

    def left_behind(self):
        looks = {
            "the program": "Test-Path 'C:\\Program Files\\desk-gate\\desk-gate.exe'",
            "the tray app": "Test-Path 'C:\\Program Files\\desk-gate\\desk-gate-tray.exe'",
            "its Start menu entry": "Test-Path 'C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\desk-gate.lnk'",
            "the service": "[bool](Get-Service desk-gate -ErrorAction SilentlyContinue)",
            "the installer's entry": "[bool](Get-ItemProperty 'HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*'"
                                     " | Where-Object { $_.PSObject.Properties['DisplayName'] -and $_.DisplayName -eq 'desk-gate' })",
            "its firewall filters": "netsh wfp show state file=C:\\vm\\wfp.xml | Out-Null;"
                                    " [bool](Select-String -Quiet -SimpleMatch desk-gate C:\\vm\\wfp.xml)",
        }
        return [what for what, look in looks.items() if self.powershell(look) != "False"]

    # --- the daemon and the agent ---

    def daemon_pid(self):
        return int(self.powershell("[int](Get-CimInstance Win32_Service -Filter \"Name='desk-gate'\").ProcessId"))

    def signal_daemon(self, name):
        assert name == "KILL"  # there are no other signals here
        self.vm.run(f"taskkill /F /PID {self.daemon_pid()}")

    def restart_agent(self):
        """Nothing to do: the service starts one, and it ends with the service."""

    def agent(self, what):
        return self.powershell("Get-CimInstance Win32_Process -Filter \"Name='desk-gate.exe' and SessionId != 0\""
                               f" | Select-Object -First 1 -ExpandProperty {what}")

    def agent_pid(self):
        return int(self.agent("ProcessId") or 0)

    def agent_state(self):
        """No unit here: the service starts the agents, and it is gone when they are."""
        return "running" if self.agent_pid() else "stopped"

    def agent_is_installed_program(self):
        return self.agent("ExecutablePath") == "C:\\Program Files\\desk-gate\\desk-gate.exe"

    def gated_user_command(self, command):
        return self.vm.try_run(command, user=GATED_USER)

    def firewall_on(self):
        return self.powershell("(Get-NetFirewallProfile | Where-Object Enabled -ne 'True' | Measure-Object).Count") == "0"

    # --- power ---

    def reboot_to_login_screen(self):
        self.vm.run('reg add "HKLM\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Winlogon"'
                    " /v AutoAdminLogon /t REG_SZ /d 0 /f")
        before = self.boot_id()
        self.vm.run("shutdown /r /t 0")
        # It goes on answering for a while on its way down.
        def rebooted():
            try:
                return self.boot_id() != before
            except GuestError:
                return False

        if not wait_until(rebooted, 180, every=2):
            raise GuestError("the guest did not reboot")
        if not wait_until(self.locked, 60, every=1):
            raise GuestError("no login screen after the reboot")

    def log_in(self):
        time.sleep(5)
        self.unlock()
        self.wait_for_desktop()

    def log_in_anew(self):
        self.reboot_to_login_screen()
        self.log_in()

    def save_logs(self, directory):
        for name, command in (
            ("desk-gate.log", "type C:\\ProgramData\\desk-gate\\desk-gate.log"),
            ("system.log", "wevtutil qe System /c:200 /rd:true /f:text"),
            ("application.log", "wevtutil qe Application /c:200 /rd:true /f:text"),
            ("state.txt", "desk-gate status & desk-gate probe 2 & sc queryex desk-gate & tasklist /V"),
        ):
            with open(os.path.join(directory, name), "w") as f:
                done = self.vm.try_run(command)
                f.write(done.stdout + done.stderr)
