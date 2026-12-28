# Moving from 0.1

0.1 was a bash script. Remove it, then install the current version as if it were new: nothing
is carried over for you. Your clients stay blocked throughout, unless you restart the machine
part-way.

1. **Stop it and remove its files.** Look for a drop-in first: 0.1 ran as your desktop user,
   set by a `User=` line in one, and the new daemon must not inherit that.

   ```sh
   sudo systemctl disable --now desk-gate
   ls /etc/systemd/system/desk-gate.service.d/          # remove the file that sets User=
   sudo rm /usr/local/bin/desk-gate /etc/systemd/system/desk-gate.service
   sudo systemctl daemon-reload
   ```

2. **Install the current version** and leave it stopped: [the README](../README.md#install), or
   [the tarball](installing.md#any-other-distribution-the-tarball).

3. **Copy your settings** from `/etc/desk-gate/desk-gate.conf` to
   `/etc/desk-gate/desk-gate.toml`. Every name is the old one without `DESK_GATE_`, in lower
   case. Numbers stay as they are, and lists become arrays:

   ```sh
   DESK_GATE_PORTS="11434 8188"            # old
   DESK_GATE_SOURCES="192.0.2.20"
   DESK_GATE_IDLE_MINUTES=15
   ```

   ```toml
   ports = [11434, 8188]                   # new
   sources = ["192.0.2.20"]
   idle_minutes = 15
   ```

4. **Start the daemon and the agent**, as the README says, and check `desk-gate status`. Then
   delete `desk-gate.conf`; nothing reads it now.

`swayidle` is no longer used: the agent replaces it. Whatever reads `/run/desk-gate/state`, and
any unit that names `desk-gate.service`, keeps working unchanged.
