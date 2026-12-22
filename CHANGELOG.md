# Changelog

## 0.1.1 (unreleased)

## 0.1.0 (2026-12-22)

First standalone release, extracted from a private workstation setup where it has gated a
CI runner and a batch pipeline off a desktop's Ollama since November 2026.

- Gates remote IPv4 clients by address and local users by socket owner, on one or more
  ports, with an nftables table of its own.
- Opens on lock, idle (swayidle, ext-idle-notify), logout or a session switched away from;
  closes when the desk is in use.
- Fails closed: allows expire unless the watcher renews them, and a restart starts blocked.
- Drains established connections after a block, once in-flight calls have had time to
  finish.
- Blocks on low available memory (with a resume margin) and after an amdgpu reset (with a
  cooldown), even during `allow`.
- `allow` and `block` overrides, with an optional duration.
- The watcher refuses to run as root.
