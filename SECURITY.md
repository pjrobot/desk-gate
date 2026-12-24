# Security

desk-gate runs a privileged daemon and changes the firewall, so two kinds of bug matter most
here: a way for a gated client to get in while the desk is in use, and a way for anyone but
the person at the desk or an administrator to make the daemon do something. That includes a
way to open the gate past the memory floor or the GPU cooldown, and a way to make the daemon
touch firewall rules that are not its own.

## Reporting a vulnerability

Please don't open a public issue. Report it privately through GitHub's
[private vulnerability reporting](https://github.com/pjrobot/desk-gate/security/advisories/new),
with the version (`desk-gate --version`), the operating system, your config with the
addresses changed, and what happened.

You'll get a reply within a week. A fix goes into a new release, and the advisory is published
with it.

## Supported versions

The latest release gets fixes. 0.1, the bash script, does not: upgrade to 0.2.

## What isn't a vulnerability

The README's [limitations](README.md#limitations) lists what desk-gate deliberately doesn't
do. For example:

- A client behind NAT is gated by its host's address, so another client on that host is
  gated with it.
- A tool that flushes the whole nftables ruleset removes desk-gate's table, and nothing is
  refused until the daemon puts it back at its next tick.
- `root`, or on Windows an administrator, can override or remove the gate. It keeps
  automated clients out; it does not defend the machine against its own administrator.

## Checking a download

Every release file has a SHA-256 file beside it and a build provenance attestation:

```sh
sha256sum -c desk-gate-linux-x86_64.tar.gz.sha256
gh attestation verify desk-gate-linux-x86_64.tar.gz --repo pjrobot/desk-gate
```
