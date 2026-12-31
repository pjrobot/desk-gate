//! Settings, read from `/etc/desk-gate/desk-gate.toml`.
//!
//! Every setting is optional. An unknown key is an error, so a misspelt
//! setting is noticed, not silently ignored.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::Path;

use serde::Deserialize;

use crate::decide::Limits;

pub const DEFAULT_PATH: &str = "/etc/desk-gate/desk-gate.toml";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// TCP ports to gate.
    pub ports: Vec<u16>,
    /// Remote clients to gate: IPv4 or IPv6 addresses, not networks.
    pub sources: Vec<IpAddr>,
    /// Local users to gate, by name or numeric uid.
    pub users: Vec<String>,
    /// What a person calls a client, by its address or user name. It is only
    /// shown, and gates nobody.
    pub labels: BTreeMap<String, String>,
    pub idle_minutes: u64,
    pub poll_seconds: u64,
    /// `None` when the file doesn't set it: then it follows from the
    /// machine's memory ([`crate::memory::automatic_floor_mib`]).
    pub min_mem_available_mib: Option<u64>,
    pub mem_resume_margin_mib: u64,
    pub gpu_reset_cooldown_minutes: u64,
    pub open_ttl: u64,
    pub drain_seconds: u64,
    pub heartbeat_minutes: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            ports: vec![11434],
            sources: Vec::new(),
            users: Vec::new(),
            labels: BTreeMap::new(),
            idle_minutes: 10,
            poll_seconds: 15,
            min_mem_available_mib: None,
            mem_resume_margin_mib: 2048,
            gpu_reset_cooldown_minutes: 0,
            open_ttl: 60,
            drain_seconds: 120,
            heartbeat_minutes: 60,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError(pub String);

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ConfigError {}

impl Config {
    pub fn parse(text: &str) -> Result<Self, ConfigError> {
        let config: Config = toml::from_str(text).map_err(|e| {
            // One line: where, then what. toml's own rendering is a
            // multi-line excerpt, which the journal breaks up.
            let place = e
                .span()
                .map(|span| position(text, span.start))
                .map_or_else(String::new, |(line, column)| {
                    format!("line {line}, column {column}: ")
                });
            ConfigError(format!("{place}{}", e.message()))
        })?;
        config.validate().map_err(|(key, message)| {
            ConfigError(match line_of(text, key) {
                Some(line) => format!("line {line}: {message}"),
                None => message,
            })
        })?;
        Ok(config)
    }

    /// Reads `path`. A file that doesn't exist means the defaults; one that exists but can't be read or parsed is an
    /// error, since guessing would gate nobody.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        Ok(Self::load_layer(path)?.0)
    }

    /// As [`load`](Self::load), and which settings the file itself sets: the
    /// rest are the defaults.
    pub fn load_layer(path: &Path) -> Result<(Self, BTreeSet<String>), ConfigError> {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                let config = Self::parse(&text)
                    .map_err(|e| ConfigError(format!("{}: {e}", path.display())))?;
                let set = text
                    .parse::<toml::Table>()
                    .map(|table| table.into_iter().map(|(key, _)| key).collect())
                    .map_err(|e| ConfigError(format!("{}: {}", path.display(), e.message())))?;
                Ok((config, set))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Ok((Self::default(), BTreeSet::new()))
            }
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                Err(ConfigError(format!(
                    "{}: {e}: the daemon's user (desk-gate) must be able to read it: mode 0644, or group desk-gate and mode 0640",
                    path.display()
                )))
            }
            Err(e) => Err(ConfigError(format!("{}: {e}", path.display()))),
        }
    }

    /// The setting at fault and what is wrong with it.
    fn validate(&self) -> Result<(), (&'static str, String)> {
        let fail = |key, message: &str| Err((key, message.to_string()));
        if self.ports.is_empty() {
            return fail("ports", "ports must list at least one port");
        }
        if self.ports.contains(&0) {
            return fail("ports", "ports: 0 is not a port");
        }
        if self.idle_minutes == 0 {
            return fail("idle_minutes", "idle_minutes must be at least 1");
        }
        if self.poll_seconds == 0 {
            return fail("poll_seconds", "poll_seconds must be at least 1");
        }
        for (client, label) in &self.labels {
            if let Err(why) = label_reads(label) {
                return Err(("labels", format!("labels: {client:?}: {why}")));
            }
        }
        // The allow is renewed once per poll. If it didn't outlive that, the
        // gate would shut between renewals.
        if self.open_ttl <= self.poll_seconds {
            return Err((
                if self.open_ttl == Self::default().open_ttl {
                    "poll_seconds"
                } else {
                    "open_ttl"
                },
                format!(
                    "open_ttl ({}) must be longer than poll_seconds ({}): raise open_ttl or lower poll_seconds",
                    self.open_ttl, self.poll_seconds
                ),
            ));
        }
        Ok(())
    }

    pub fn sources_v4(&self) -> Vec<Ipv4Addr> {
        self.sources
            .iter()
            .filter_map(|ip| match ip {
                IpAddr::V4(ip) => Some(*ip),
                IpAddr::V6(_) => None,
            })
            .collect()
    }

    pub fn sources_v6(&self) -> Vec<Ipv6Addr> {
        self.sources
            .iter()
            .filter_map(|ip| match ip {
                IpAddr::V6(ip) => Some(*ip),
                IpAddr::V4(_) => None,
            })
            .collect()
    }

    /// The key of `client`'s label, however the file writes the address.
    pub fn label_key(&self, client: &str) -> Option<&str> {
        let address = |text: &str| text.parse::<IpAddr>().ok().map(|ip| ip.to_canonical());
        self.labels
            .keys()
            .find(|key| {
                *key == client || address(key).is_some_and(|ip| Some(ip) == address(client))
            })
            .map(String::as_str)
    }

    /// `automatic_floor_mib` is the memory floor where the file sets none.
    pub fn limits(&self, automatic_floor_mib: u64) -> Limits {
        Limits {
            min_mem_mib: self.min_mem_available_mib.unwrap_or(automatic_floor_mib),
            mem_resume_margin_mib: self.mem_resume_margin_mib,
            gpu_cooldown_seconds: self.gpu_reset_cooldown_minutes.saturating_mul(60),
            idle_minutes: self.idle_minutes,
        }
    }

    /// The gated clients as `status` names them: addresses, then users, as
    /// configured.
    pub fn clients(&self) -> String {
        self.sources
            .iter()
            .map(ToString::to_string)
            .chain(self.users.iter().cloned())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Whether `label` can be shown on a line with other things: in a list, in a
/// terminal.
pub fn label_reads(label: &str) -> Result<(), String> {
    const LONGEST: usize = 64;
    if label.trim().is_empty() {
        Err("a label can't be empty".to_string())
    } else if label.chars().count() > LONGEST {
        Err(format!("a label can be {LONGEST} characters long at most"))
    } else if label.chars().any(char::is_control) {
        Err("a label is one line of plain text".to_string())
    } else {
        Ok(())
    }
}

/// The line and column (from 1) of byte `offset` in `text`.
fn position(text: &str, offset: usize) -> (usize, usize) {
    let before = &text[..offset.min(text.len())];
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
    (line, column)
}

/// The line (from 1) on which `key` is set, if it is.
pub(crate) fn line_of(text: &str, key: &str) -> Option<usize> {
    text.lines()
        .position(|line| {
            line.trim_start()
                .strip_prefix(key)
                .is_some_and(|rest| rest.trim_start().starts_with('='))
        })
        .map(|index| index + 1)
}

/// The uids of `users`, looked up in the text of `/etc/passwd`. A name that
/// isn't there is skipped: a user that doesn't exist yet runs nothing, so
/// there is nothing to gate. A number is taken as a uid as it stands.
pub fn resolve_uids(users: &[String], passwd: &str) -> Vec<u32> {
    let mut uids = Vec::new();
    for user in users {
        let uid = user.parse::<u32>().ok().or_else(|| {
            passwd.lines().find_map(|line| {
                let mut fields = line.split(':');
                (fields.next()? == user).then_some(())?;
                fields.nth(1)?.parse().ok()
            })
        });
        if let Some(uid) = uid
            && !uids.contains(&uid)
        {
            uids.push(uid);
        }
    }
    uids
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory;

    #[test]
    fn an_empty_file_is_the_defaults() {
        let config = Config::parse("").unwrap();
        assert_eq!(config, Config::default());
        assert_eq!(config.ports, [11434]);
        assert_eq!(config.limits(3072).gpu_cooldown_seconds, 0);
        assert_eq!(config.limits(3072).min_mem_mib, 3072);
    }

    #[test]
    fn every_setting_can_be_set() {
        let config = Config::parse(
            r#"
            ports = [11434, 3003]
            sources = ["192.0.2.10", "2001:db8::10"]
            users = ["ci-runner"]
            idle_minutes = 7
            poll_seconds = 5
            min_mem_available_mib = 1
            mem_resume_margin_mib = 2
            gpu_reset_cooldown_minutes = 3
            open_ttl = 45
            drain_seconds = 0
            heartbeat_minutes = 0
            "#,
        )
        .unwrap();
        assert_eq!(config.ports, [11434, 3003]);
        assert_eq!(
            config.sources_v4(),
            ["192.0.2.10".parse::<Ipv4Addr>().unwrap()]
        );
        assert_eq!(
            config.sources_v6(),
            ["2001:db8::10".parse::<Ipv6Addr>().unwrap()]
        );
        assert_eq!(config.clients(), "192.0.2.10 2001:db8::10 ci-runner");
        assert_eq!(config.limits(3072).idle_minutes, 7);
        assert_eq!(config.limits(3072).min_mem_mib, 1);
        assert_eq!(config.open_ttl, 45);
    }

    #[test]
    fn the_example_file_parses_to_the_defaults() {
        // Windows's leaves out the GPU cooldown, which nothing sets off there.
        for (example, settings) in [
            (include_str!("../desk-gate.toml.example"), 11),
            (
                include_str!("../packaging/windows/desk-gate.toml.example"),
                10,
            ),
        ] {
            assert_eq!(Config::parse(example).unwrap(), Config::default());
            // Uncommented, every setting it documents is one the daemon
            // knows, at the default the comment claims. The memory floor's
            // default is the machine's; the example shows the highest.
            let (example, labels) = example.split_once("#[labels]\n").unwrap();
            let uncommented: String = example
                .lines()
                .filter_map(|line| line.strip_prefix('#'))
                .filter(|line| !line.starts_with(' ') && line.contains(" = "))
                .map(|line| format!("{line}\n"))
                .collect();
            assert_eq!(uncommented.lines().count(), settings);
            assert_eq!(
                Config::parse(&uncommented).unwrap(),
                Config {
                    min_mem_available_mib: Some(memory::automatic_floor_mib(None)),
                    ..Config::default()
                }
            );
            // The labels are samples, not defaults, and the last thing there.
            let labels = format!("[labels]\n{}", labels.replace('#', ""));
            assert!(!Config::parse(&labels).unwrap().labels.is_empty());
        }
    }

    #[test]
    fn a_misspelt_setting_is_an_error() {
        let error = Config::parse("port = [11434]").unwrap_err();
        assert!(error.0.contains("port"), "{error}");
    }

    #[test]
    fn an_error_names_the_line_and_the_setting() {
        let text = "# who\nports = [11434]\nport = [1]\n";
        let error = Config::parse(text).unwrap_err().0;
        assert!(
            error.starts_with("line 3, column 1: unknown field `port`"),
            "{error}"
        );
        assert!(!error.contains('\n'), "{error}");

        let error = Config::parse("ports = [11434]\n\nsources = [\"192.0.2.0/24\"]\n")
            .unwrap_err()
            .0;
        assert!(error.starts_with("line 3, column 12: "), "{error}");

        let error = Config::parse("poll_seconds = 15\nopen_ttl = 10\n")
            .unwrap_err()
            .0;
        assert_eq!(
            error,
            "line 2: open_ttl (10) must be longer than poll_seconds (15): raise open_ttl or lower poll_seconds"
        );
        let error = Config::parse("# slow\npoll_seconds = 90\n").unwrap_err().0;
        assert!(
            error.starts_with("line 2: open_ttl (60) must be longer"),
            "{error}"
        );
        let error = Config::parse("\n\nidle_minutes   = 0").unwrap_err().0;
        assert_eq!(error, "line 3: idle_minutes must be at least 1");
    }

    #[test]
    fn a_network_is_not_an_address() {
        assert!(Config::parse(r#"sources = ["192.0.2.0/24"]"#).is_err());
    }

    #[test]
    fn values_that_would_leave_the_gate_broken_are_refused() {
        assert!(Config::parse("ports = []").is_err());
        assert!(Config::parse("ports = [0]").is_err());
        assert!(Config::parse("ports = [70000]").is_err());
        assert!(Config::parse("poll_seconds = 0").is_err());
        assert!(Config::parse("idle_minutes = 0").is_err());
        assert!(Config::parse("open_ttl = 15").is_err());
        assert!(Config::parse("open_ttl = 16").is_ok());
    }

    #[test]
    fn a_missing_file_is_the_defaults_and_a_broken_one_is_an_error() {
        let dir = std::env::temp_dir().join(format!("desk-gate-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(
            Config::load(&dir.join("absent.toml")).unwrap(),
            Config::default()
        );
        let broken = dir.join("broken.toml");
        std::fs::write(&broken, "ports = ").unwrap();
        assert!(Config::load(&broken).unwrap_err().0.contains("broken.toml"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn users_are_looked_up_and_missing_ones_skipped() {
        let passwd =
            "root:x:0:0::/root:/bin/sh\nci-runner:x:947:947::/var/lib/ci:/usr/bin/nologin\n";
        let users = ["ci-runner".to_string(), "nosuchuser".to_string()];
        assert_eq!(resolve_uids(&users, passwd), [947]);
    }

    #[test]
    fn a_number_is_a_uid_and_duplicates_collapse() {
        let passwd = "ci-runner:x:947:947::/:/bin/sh\n";
        let users = [
            "947".to_string(),
            "ci-runner".to_string(),
            "1500".to_string(),
        ];
        assert_eq!(resolve_uids(&users, passwd), [947, 1500]);
    }

    #[test]
    fn a_name_that_only_starts_like_another_does_not_match() {
        let passwd = "ci-runner-old:x:900:900::/:/bin/sh\n";
        assert_eq!(
            resolve_uids(&["ci-runner".to_string()], passwd),
            Vec::<u32>::new()
        );
    }
}
