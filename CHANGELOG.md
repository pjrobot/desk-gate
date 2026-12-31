# Changelog

The release candidates' notes are on the
[releases page](https://github.com/pjrobot/desk-gate/releases).

## 0.2.4 (unreleased)

- The tray app's gated ports page offers the ports in use on the machine that Ollama, llama.cpp,
  llama-swap, LocalAI, LM Studio, KoboldCpp, TabbyAPI, ComfyUI, vLLM or SGLang usually has, each
  with a button that adds it.
- "Who is gated" offers clients to add: the machines and users with a connection open to a
  gated port, the machines this one has lately talked to, by name where the network knows one,
  and the accounts on this machine.
- **`desk-gate check`, and "Check the connection" in the app's settings**, for when a client
  can't reach a service or gets no answer. For each gated port it says whether something is
  listening, for other machines too, which gated clients are connected, whether it answers, and
  for Ollama whether the loaded models are on the GPU, with what to do about a problem. On Linux
  it also says whom the gate refused in the last day, how often and when.
- **A gated client can have a label**, such as "Kitchen laptop" for an address: with the button beside
  it in "Who is gated", or `desk-gate config label 192.0.2.20 "Kitchen laptop"`. The app's list and
  `desk-gate check` show it; `status` is as it was. Labels are in a `[labels]` section of
  `desk-gate.toml`, which desk-gate 0.2.3 and before refuse to start with: take it out before going back.

## 0.2.3 (2026-12-31)

- **The memory floor follows the machine's memory unless you set one.** It is a quarter of the
  installed memory, from 2 to 8 GiB: 4 GiB on a machine with 16 GB, and still 8 GiB with 32 GB
  or more. It was 8 GiB everywhere, half of a 16 GB machine. A `min_mem_available_mib` in
  `desk-gate.toml` is kept as it is. If you leave it unset and want the old floor, run
  `desk-gate config set min_mem_available_mib 8192`.
- `desk-gate config set min_mem_available_mib default` takes the number out of the file,
  so that the floor is the machine's again.
- **`min_mem_available_mib = 0` turns the memory check off completely**, and the app and the
  example config say so. Turned off while it was blocking, it used to keep the gate shut until
  2 GiB was available, and unreadable memory still blocked.
- `desk-gate probe` prints the installed memory and the floor that follows from it.
- The gate in the tray app's window keeps its diagonal brace when it is fully open.

## 0.2.2 (2026-12-31)

- **Ports that Docker or Podman publish for a container are gated.** Until now a listed client on
  another machine still got in to such a port while `status` said it was blocked, because its
  packets are forwarded to the container and never pass the rules desk-gate had. If a service
  you gate runs in a container with published ports, upgrade.
- Security: the D-Bus library is updated for
  [RUSTSEC-2026-0740](https://rustsec.org/advisories/RUSTSEC-2026-0740), through which another
  program on the same machine could cut desk-gate off from D-Bus or use up its memory.
- On Windows, the tray app's file properties name the product as desk-gate, as the program's do.

## 0.2.1 (2026-12-29)

- The tray app starts when you log in. "Start in the tray when I log in" in its settings turns
  that off, for you alone.
- Uninstalling on Linux also ends the agent in sessions that are still logged in.
- The GPU-reset cooldown is off unless you switch it on, in the app's settings or with
  `desk-gate config set gpu_reset_cooldown_minutes 30`. A config that sets it keeps it.

## 0.2.0 (2026-12-29)

desk-gate keeps automated clients off your desktop's GPU services while you are using it, and
lets them in when you lock the screen, go idle, log out or switch away.

- **A firewall gate for the clients you list**: other machines by address (IPv4 and IPv6), and
  local users, on the ports you choose. Nobody else is affected.
- **It fails closed.** If the daemon stops, crashes or hangs, the gated clients are blocked.
- **Work in flight gets to finish** before an open connection is cut.
- **A tray app** that shows the gate and lets you overrule it, for Linux on x86_64 and Windows.
- **Settings changed while it runs**, in the app or with `desk-gate config`, and kept in
  `desk-gate.toml` with your comments.
- **`allow`, `block` and `auto`** overrule it, for as long as you say.
- **Safety rules** hold the gate shut when memory runs low, and for a while after an AMD GPU
  has reset.
- **Idle detection** on KDE Plasma and GNOME, which respects a playing video or a call.
- **For other tools**: a state file, `status --json`, and a systemd unit that is ready only once
  the gate is in place.
- **`install.sh`**, which picks, checks and installs the right packages.
- **Packages** for Debian and Ubuntu, Fedora and openSUSE, and Arch, and a tarball for the rest,
  for x86_64 and aarch64.
- **A Windows preview**, not signed. It does not gate local users or watch for GPU resets.
