//! The settings in force: the administrator's file, and under it what was
//! changed through the daemon.
//!
//! `desk-gate.toml` is never written by the daemon, and always wins. What is
//! changed through the socket (`desk-gate config`, an app) goes in a file of
//! the daemon's own:
//!
//! - a number set in `desk-gate.toml` can't be changed here;
//! - for the lists (clients and ports) the two files are added together, and
//!   an entry of `desk-gate.toml` can't be removed here.
//!
//! [`Store::changed`] is what a change would make of the daemon's file, or
//! why it is refused. It changes nothing: the daemon first puts the gate it
//! describes in place, and keeps the change only if that worked. Who may ask
//! for a change is `control`'s business.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::config::{Config, ConfigError};
use crate::protocol::{Entry, List, Number, Origin, Request, Settings, Value};
use crate::ruleset::Gate;

/// The daemon's own file, in its state directory.
pub const FILE: &str = "settings.toml";

/// Entries one list may have here. Nobody has this many; it bounds the file
/// and the answer to `settings`.
const MOST: usize = 128;

/// Looks accounts up: the numbers of those that exist, and the names of
/// those that don't.
pub type Accounts = Box<dyn Fn(&[String]) -> (Vec<u32>, Vec<String>)>;

/// A change to the settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Add(List, String),
    Remove(List, String),
    Set(Number, Option<u64>),
}

impl Change {
    /// The change `request` asks for, if it asks for one.
    pub fn of(request: &Request) -> Option<Self> {
        match request {
            Request::Add { list, value } => Some(Self::Add(*list, value.clone())),
            Request::Remove { list, value } => Some(Self::Remove(*list, value.clone())),
            Request::Set { setting, value } => Some(Self::Set(*setting, *value)),
            _ => None,
        }
    }

    /// Whether only an administrator may make it. Adding can only tighten
    /// the gate; everything else can loosen it for good.
    pub fn needs_administrator(&self) -> bool {
        !matches!(self, Self::Add(..))
    }
}

/// For the log.
impl std::fmt::Display for Change {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // Quoted and escaped: it is what the peer sent.
            Self::Add(list, value) => write!(f, "{value:?} added to {}", list.name()),
            Self::Remove(list, value) => write!(f, "{value:?} removed from {}", list.name()),
            Self::Set(number, Some(value)) => write!(f, "{} = {value}", number.name()),
            Self::Set(number, None) => write!(f, "{} back to the default", number.name()),
        }
    }
}

/// What the daemon's own file holds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Own {
    sources: Vec<IpAddr>,
    users: Vec<String>,
    /// While `desk-gate.toml` says nothing of ports this is the whole list,
    /// in place of the default. Otherwise it is added to that file's.
    ports: Option<Vec<u16>>,
    idle_minutes: Option<u64>,
    drain_seconds: Option<u64>,
    min_mem_available_mib: Option<u64>,
    gpu_reset_cooldown_minutes: Option<u64>,
}

impl Own {
    fn number(&self, number: Number) -> Option<u64> {
        match number {
            Number::IdleMinutes => self.idle_minutes,
            Number::DrainSeconds => self.drain_seconds,
            Number::MinMemAvailableMib => self.min_mem_available_mib,
            Number::GpuResetCooldownMinutes => self.gpu_reset_cooldown_minutes,
        }
    }

    fn number_mut(&mut self, number: Number) -> &mut Option<u64> {
        match number {
            Number::IdleMinutes => &mut self.idle_minutes,
            Number::DrainSeconds => &mut self.drain_seconds,
            Number::MinMemAvailableMib => &mut self.min_mem_available_mib,
            Number::GpuResetCooldownMinutes => &mut self.gpu_reset_cooldown_minutes,
        }
    }

    fn parse(text: &str) -> Result<Self, ConfigError> {
        let own: Self = toml::from_str(text).map_err(|e| ConfigError(e.message().to_string()))?;
        if let Some(ports) = &own.ports
            && (ports.is_empty() || ports.contains(&0))
        {
            return Err(ConfigError(
                "ports must list at least one port, and not 0".into(),
            ));
        }
        for number in Number::ALL {
            if let Some(value) = own.number(number) {
                in_range(number, value).map_err(ConfigError)?;
            }
        }
        Ok(own)
    }

    fn text(&self) -> String {
        let mut text = String::from(
            "# Written by the desk-gate daemon, for `desk-gate config`. Change it with that:\n\
             # an edit here is read only when the daemon starts. What desk-gate.toml sets\n\
             # comes before anything here.\n",
        );
        // A TOML basic string, for names that may hold a backslash.
        let quoted = |value: &str| toml::Value::from(value).to_string();
        let mut list = |name: &str, values: Vec<String>| {
            if !values.is_empty() {
                let _ = writeln!(text, "{name} = [{}]", values.join(", "));
            }
        };
        list(
            "sources",
            self.sources
                .iter()
                .map(|ip| quoted(&ip.to_string()))
                .collect(),
        );
        list(
            "users",
            self.users.iter().map(|user| quoted(user)).collect(),
        );
        list(
            "ports",
            self.ports
                .iter()
                .flatten()
                .map(ToString::to_string)
                .collect(),
        );
        for number in Number::ALL {
            if let Some(value) = self.number(number) {
                let _ = writeln!(text, "{} = {value}", number.name());
            }
        }
        text
    }
}

/// The values a number may be given here. `desk-gate.toml` is not held to
/// the upper ends: they are there to catch a slip, such as seconds given for
/// minutes.
pub fn in_range(number: Number, value: u64) -> Result<(), String> {
    let (least, most) = match number {
        Number::IdleMinutes => (1, 24 * 60),
        Number::DrainSeconds => (0, 24 * 60 * 60),
        Number::MinMemAvailableMib => (0, 1024 * 1024),
        Number::GpuResetCooldownMinutes => (0, 7 * 24 * 60),
    };
    if (least..=most).contains(&value) {
        Ok(())
    } else {
        Err(format!("{} must be from {least} to {most}", number.name()))
    }
}

fn number_of(config: &Config, number: Number) -> u64 {
    match number {
        Number::IdleMinutes => config.idle_minutes,
        Number::DrainSeconds => config.drain_seconds,
        Number::MinMemAvailableMib => config.min_mem_available_mib,
        Number::GpuResetCooldownMinutes => config.gpu_reset_cooldown_minutes,
    }
}

/// The two files taken together, and the gate they describe.
#[derive(Debug, Clone)]
pub struct Effective {
    pub config: Config,
    pub gate: Gate,
    /// The gated users' numbers. Not the gate's `uids`, which are empty
    /// where local users can't be gated.
    pub gated: Vec<u32>,
    /// The users that are no account here.
    pub missing: Vec<String>,
}

pub struct Store {
    /// `desk-gate.toml`, as it was when the daemon started, and which
    /// settings it has.
    file: PathBuf,
    base: Config,
    set: BTreeSet<String>,
    /// The daemon's own file.
    path: PathBuf,
    own: Own,
    accounts: Accounts,
    /// Whether the firewall here can tell local users apart.
    gates_users: bool,
}

impl Store {
    /// Reads both files. One that isn't there sets nothing; one that can't be
    /// read or understood is an error, as leaving out a client would open
    /// the gate to it.
    pub fn load(
        file: PathBuf,
        path: PathBuf,
        accounts: Accounts,
        gates_users: bool,
    ) -> Result<Self, ConfigError> {
        let (base, set) = Config::load_layer(&file)?;
        let wrong = |e: &dyn std::fmt::Display| ConfigError(format!("{}: {e}", path.display()));
        let own = match std::fs::read_to_string(&path) {
            Ok(text) => Own::parse(&text).map_err(|e| wrong(&e))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Own::default(),
            Err(e) => return Err(wrong(&e)),
        };
        Ok(Self {
            file,
            base,
            set,
            path,
            own,
            accounts,
            gates_users,
        })
    }

    /// The settings in force.
    pub fn effective(&self) -> Effective {
        self.effective_with(&self.own)
    }

    /// What they would be if the daemon's file held `own`.
    pub fn effective_with(&self, own: &Own) -> Effective {
        let mut config = self.base.clone();
        for ip in &own.sources {
            if !config.sources.contains(ip) {
                config.sources.push(*ip);
            }
        }
        for user in &own.users {
            if !config.users.contains(user) {
                config.users.push(user.clone());
            }
        }
        config.ports = self.ports(own);
        for number in Number::ALL {
            if !self.set.contains(number.name())
                && let Some(value) = own.number(number)
            {
                *match number {
                    Number::IdleMinutes => &mut config.idle_minutes,
                    Number::DrainSeconds => &mut config.drain_seconds,
                    Number::MinMemAvailableMib => &mut config.min_mem_available_mib,
                    Number::GpuResetCooldownMinutes => &mut config.gpu_reset_cooldown_minutes,
                } = value;
            }
        }
        let (gated, missing) = (self.accounts)(&config.users);
        let gate = Gate {
            ports: config.ports.clone(),
            v4: config.sources_v4(),
            v6: config.sources_v6(),
            uids: if self.gates_users {
                gated.clone()
            } else {
                Vec::new()
            },
            open_ttl: config.open_ttl,
            drain_seconds: config.drain_seconds,
        };
        Effective {
            config,
            gate,
            gated,
            missing,
        }
    }

    fn ports(&self, own: &Own) -> Vec<u16> {
        let Some(added) = &own.ports else {
            return self.base.ports.clone();
        };
        if !self.set.contains("ports") {
            return added.clone();
        }
        let mut ports = self.base.ports.clone();
        for port in added {
            if !ports.contains(port) {
                ports.push(*port);
            }
        }
        ports
    }

    /// What `change` would make of the daemon's file; `None` when it is so
    /// already. `desk` is the user whose session is at the desk, or `None`
    /// if that can't be told.
    pub fn changed(
        &self,
        change: &Change,
        desk: Option<Option<u32>>,
    ) -> Result<Option<Own>, String> {
        let mut own = self.own.clone();
        match change {
            Change::Add(list, value) => self.add(&mut own, *list, value, desk)?,
            Change::Remove(list, value) => self.remove(&mut own, *list, value)?,
            Change::Set(number, value) => {
                if self.set.contains(number.name()) {
                    return Err(self.managed(number.name()));
                }
                if let Some(value) = value {
                    in_range(*number, *value)?;
                }
                *own.number_mut(*number) = *value;
            }
        }
        Ok((own != self.own).then_some(own))
    }

    fn managed(&self, what: &str) -> String {
        format!(
            "{what} is set in {}, which comes first: change it there",
            self.file.display()
        )
    }

    fn add(
        &self,
        own: &mut Own,
        list: List,
        value: &str,
        desk: Option<Option<u32>>,
    ) -> Result<(), String> {
        let room = |held: usize| {
            if held < MOST {
                Ok(())
            } else {
                Err(format!("{} has {MOST} entries already", list.name()))
            }
        };
        match list {
            List::Sources => {
                let ip = address(value)?;
                if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
                    return Err(format!("{ip} is not another machine's address"));
                }
                if !self.base.sources.contains(&ip) && !own.sources.contains(&ip) {
                    room(own.sources.len())?;
                    own.sources.push(ip);
                }
            }
            List::Users => {
                let user = value.to_string();
                let (numbers, missing) = (self.accounts)(std::slice::from_ref(&user));
                if !missing.is_empty() || numbers.is_empty() {
                    return Err(format!("{value:?} is not an account here"));
                }
                // A gated user may ask the daemon for nothing: gating root,
                // or whoever is sitting here, would leave nobody who can
                // undo it or work the gate.
                if numbers.contains(&0) {
                    return Err("root can't be gated".to_string());
                }
                match desk {
                    None => {
                        return Err(
                            "can't tell who is at the desk just now, so no user can be gated"
                                .to_string(),
                        );
                    }
                    Some(Some(desk)) if numbers.contains(&desk) => {
                        return Err(format!(
                            "{value:?} is the user at the desk, and would no longer be able to work the gate"
                        ));
                    }
                    Some(_) => {}
                }
                if !self.base.users.contains(&user) && !own.users.contains(&user) {
                    room(own.users.len())?;
                    own.users.push(user);
                }
            }
            List::Ports => {
                let port = port(value)?;
                let mut ports = self.ports(own);
                if !ports.contains(&port) {
                    room(ports.len())?;
                    if self.set.contains("ports") {
                        own.ports.get_or_insert_default().push(port);
                    } else {
                        // The default port stays gated: adding must never
                        // let anything go.
                        ports.push(port);
                        own.ports = Some(ports);
                    }
                }
            }
        }
        Ok(())
    }

    fn remove(&self, own: &mut Own, list: List, value: &str) -> Result<(), String> {
        let absent = || format!("{value:?} is not in {}", list.name());
        match list {
            List::Sources => {
                let ip = address(value)?;
                if self.base.sources.contains(&ip) {
                    return Err(self.managed(value));
                }
                let at = own.sources.iter().position(|held| *held == ip);
                own.sources.remove(at.ok_or_else(absent)?);
            }
            List::Users => {
                if self.base.users.iter().any(|user| user == value) {
                    return Err(self.managed(value));
                }
                let at = own.users.iter().position(|held| held == value);
                own.users.remove(at.ok_or_else(absent)?);
            }
            List::Ports => {
                let port = port(value)?;
                let managed = self.set.contains("ports");
                if managed && self.base.ports.contains(&port) {
                    return Err(self.managed(value));
                }
                let mut ports = if managed {
                    own.ports.clone().unwrap_or_default()
                } else {
                    self.ports(own)
                };
                let at = ports.iter().position(|held| *held == port);
                ports.remove(at.ok_or_else(absent)?);
                if ports.is_empty() && !managed {
                    return Err("the last port can't be removed".to_string());
                }
                own.ports = (!ports.is_empty()).then_some(ports);
            }
        }
        Ok(())
    }

    /// Writes the daemon's file, whole or not at all, and holds to it.
    pub fn keep(&mut self, own: Own) -> Result<(), String> {
        let write = || -> std::io::Result<()> {
            let tmp = self.path.with_extension("toml.tmp");
            let mut file = std::fs::File::create(&tmp)?;
            std::io::Write::write_all(&mut file, own.text().as_bytes())?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&tmp, &self.path)
        };
        write().map_err(|e| format!("can't write {}: {e}", self.path.display()))?;
        self.own = own;
        Ok(())
    }

    /// The settings in force, and where each comes from.
    pub fn view(&self) -> Settings {
        let config = self.effective().config;
        let entry = |value: String, managed: bool| Entry { value, managed };
        let number = |number: Number| Value {
            value: number_of(&config, number),
            from: if self.set.contains(number.name()) {
                Origin::File
            } else if self.own.number(number).is_some() {
                Origin::Daemon
            } else {
                Origin::Default
            },
        };
        let ports_set = self.set.contains("ports");
        Settings {
            file: self.file.display().to_string(),
            sources: config
                .sources
                .iter()
                .map(|ip| entry(ip.to_string(), self.base.sources.contains(ip)))
                .collect(),
            users: config
                .users
                .iter()
                .map(|user| entry(user.clone(), self.base.users.contains(user)))
                .collect(),
            ports: config
                .ports
                .iter()
                .map(|port| {
                    entry(
                        port.to_string(),
                        ports_set && self.base.ports.contains(port),
                    )
                })
                .collect(),
            idle_minutes: number(Number::IdleMinutes),
            drain_seconds: number(Number::DrainSeconds),
            min_mem_available_mib: number(Number::MinMemAvailableMib),
            gpu_reset_cooldown_minutes: number(Number::GpuResetCooldownMinutes),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

fn address(text: &str) -> Result<IpAddr, String> {
    text.parse::<IpAddr>()
        // An IPv4 address in IPv6 clothing arrives as plain IPv4.
        .map(|ip| ip.to_canonical())
        .map_err(|_| format!("{text:?} is not an IPv4 or IPv6 address"))
}

fn port(text: &str) -> Result<u16, String> {
    match text.parse::<u16>() {
        Ok(port) if port != 0 => Ok(port),
        _ => Err(format!("{text:?} is not a port: a number from 1 to 65535")),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::control::tests::RunDir;

    /// ci-runner is 947, and the person at the desk 1000.
    fn accounts() -> Accounts {
        Box::new(|users| {
            let mut found = Vec::new();
            let mut missing = Vec::new();
            for user in users {
                match user.as_str() {
                    "root" => found.push(0),
                    "ci-runner" => found.push(947),
                    "desk" => found.push(1000),
                    other => match other.parse() {
                        Ok(uid) => found.push(uid),
                        Err(_) => missing.push(user.clone()),
                    },
                }
            }
            (found, missing)
        })
    }

    pub(crate) fn store(dir: &RunDir, file: &str) -> Store {
        let toml = dir.0.join("desk-gate.toml");
        std::fs::write(&toml, file).unwrap();
        load(dir).unwrap()
    }

    pub(crate) fn load(dir: &RunDir) -> Result<Store, ConfigError> {
        Store::load(
            dir.0.join("desk-gate.toml"),
            dir.0.join(FILE),
            accounts(),
            true,
        )
    }

    const DESK: Option<Option<u32>> = Some(Some(1000));

    fn make(store: &mut Store, change: Change) -> Result<(), String> {
        match store.changed(&change, DESK)? {
            Some(own) => store.keep(own),
            None => Ok(()),
        }
    }

    fn add(store: &mut Store, list: List, value: &str) -> Result<(), String> {
        make(store, Change::Add(list, value.to_string()))
    }

    fn remove(store: &mut Store, list: List, value: &str) -> Result<(), String> {
        make(store, Change::Remove(list, value.to_string()))
    }

    #[test]
    fn what_is_added_is_gated_with_what_the_file_has_and_survives_a_restart() {
        let dir = RunDir::new();
        let mut store = store(&dir, "sources = [\"192.0.2.10\"]\nports = [8080]\n");
        add(&mut store, List::Sources, "192.0.2.20").unwrap();
        add(&mut store, List::Sources, "2001:db8::20").unwrap();
        add(&mut store, List::Users, "ci-runner").unwrap();
        add(&mut store, List::Ports, "1234").unwrap();
        let again = load(&dir).unwrap();
        for store in [&store, &again] {
            let gate = store.effective().gate;
            assert_eq!(gate.v4.len(), 2);
            assert_eq!(gate.v6.len(), 1);
            assert_eq!(gate.uids, [947]);
            assert_eq!(gate.ports, [8080, 1234]);
        }
        assert_eq!(again.view(), store.view());
        assert!(again.view().sources[0].managed);
        assert!(!again.view().sources[1].managed);
    }

    #[test]
    fn what_the_file_sets_can_be_neither_changed_nor_removed() {
        let dir = RunDir::new();
        let text = "sources = [\"192.0.2.10\"]\nusers = [\"ci-runner\"]\nports = [8080]\nidle_minutes = 5\n";
        let mut store = store(&dir, text);
        for refused in [
            remove(&mut store, List::Sources, "192.0.2.10"),
            remove(&mut store, List::Users, "ci-runner"),
            remove(&mut store, List::Ports, "8080"),
            make(&mut store, Change::Set(Number::IdleMinutes, Some(20))),
            make(&mut store, Change::Set(Number::IdleMinutes, None)),
        ] {
            let error = refused.unwrap_err();
            assert!(error.contains("desk-gate.toml"), "{error}");
        }
        assert!(!store.path().exists());
        assert_eq!(
            std::fs::read_to_string(dir.0.join("desk-gate.toml")).unwrap(),
            text
        );
    }

    #[test]
    fn a_number_the_file_comes_to_set_wins_over_one_set_before() {
        let dir = RunDir::new();
        let mut first = store(&dir, "");
        make(&mut first, Change::Set(Number::IdleMinutes, Some(20))).unwrap();
        assert_eq!(first.effective().config.idle_minutes, 20);
        assert_eq!(first.view().idle_minutes.from, Origin::Daemon);
        let second = store(&dir, "idle_minutes = 5\n");
        assert_eq!(second.effective().config.idle_minutes, 5);
        assert_eq!(second.view().idle_minutes.from, Origin::File);
    }

    #[test]
    fn a_number_goes_back_to_the_default() {
        let dir = RunDir::new();
        let mut store = store(&dir, "");
        make(&mut store, Change::Set(Number::DrainSeconds, Some(5))).unwrap();
        make(&mut store, Change::Set(Number::DrainSeconds, None)).unwrap();
        let value = store.view().drain_seconds;
        assert_eq!((value.value, value.from), (120, Origin::Default));
    }

    // Adding needs no administrator, so it must never let anything go.
    #[test]
    fn adding_a_port_keeps_the_default_one() {
        let dir = RunDir::new();
        let mut store = store(&dir, "");
        add(&mut store, List::Ports, "8080").unwrap();
        assert_eq!(store.effective().gate.ports, [11434, 8080]);
        remove(&mut store, List::Ports, "11434").unwrap();
        assert_eq!(store.effective().gate.ports, [8080]);
        assert!(remove(&mut store, List::Ports, "8080").is_err());
    }

    #[test]
    fn nobody_can_be_locked_out_of_the_gate() {
        let dir = RunDir::new();
        let store = store(&dir, "");
        let try_user = |user: &str, desk| {
            store
                .changed(&Change::Add(List::Users, user.to_string()), desk)
                .map(|own| own.is_some())
        };
        for user in ["root", "0", "desk", "1000", "nobody-here"] {
            assert!(try_user(user, DESK).is_err(), "{user}");
        }
        assert!(try_user("ci-runner", None).is_err());
        assert_eq!(try_user("ci-runner", DESK), Ok(true));
        assert_eq!(try_user("ci-runner", Some(None)), Ok(true));
    }

    #[test]
    fn values_that_make_no_sense_are_refused() {
        let dir = RunDir::new();
        let mut store = store(&dir, "");
        for value in [
            "",
            "192.0.2.0/24",
            "box",
            "127.0.0.1",
            "::1",
            "0.0.0.0",
            "224.0.0.1",
        ] {
            assert!(add(&mut store, List::Sources, value).is_err(), "{value}");
        }
        for value in ["", "0", "65536", "http", "-1"] {
            assert!(add(&mut store, List::Ports, value).is_err(), "{value}");
        }
        for (number, value) in [(Number::IdleMinutes, 0), (Number::DrainSeconds, u64::MAX)] {
            assert!(make(&mut store, Change::Set(number, Some(value))).is_err());
        }
        assert!(remove(&mut store, List::Sources, "192.0.2.10").is_err());
        assert!(!store.path().exists());
    }

    #[test]
    fn adding_what_is_there_changes_nothing() {
        let dir = RunDir::new();
        let mut store = store(&dir, "sources = [\"192.0.2.10\"]\n");
        add(&mut store, List::Sources, "::ffff:192.0.2.10").unwrap();
        add(&mut store, List::Ports, "11434").unwrap();
        assert!(!store.path().exists());
    }

    #[test]
    fn a_list_does_not_grow_without_end() {
        let dir = RunDir::new();
        let mut store = store(&dir, "");
        for n in 0..MOST {
            add(&mut store, List::Sources, &format!("192.0.2.{n}")).unwrap();
        }
        assert!(add(&mut store, List::Sources, "198.51.100.1").is_err());
    }

    #[test]
    fn a_damaged_file_is_an_error_and_not_an_open_gate() {
        let dir = RunDir::new();
        drop(store(&dir, ""));
        for text in [
            "sources = [",
            "ports = []",
            "idle_minutes = 0",
            "colour = 1",
        ] {
            std::fs::write(dir.0.join(FILE), text).unwrap();
            let error = load(&dir).err().unwrap().to_string();
            assert!(error.contains(FILE), "{error}");
        }
    }

    #[test]
    fn a_name_with_a_backslash_is_written_so_it_can_be_read() {
        let own = Own {
            users: vec!["OFFICE\\ci \"x\"".to_string()],
            ..Own::default()
        };
        assert_eq!(Own::parse(&own.text()).unwrap(), own);
    }
}
