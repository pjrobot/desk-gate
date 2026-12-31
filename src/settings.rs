//! The settings in force, and changing them while the daemon runs.
//!
//! They are `desk-gate.toml`'s, and there is no other file: a change made
//! through the socket (`desk-gate config`, an app) is written into it, and
//! the rest of it, comments too, is left as it was. The file is read again
//! for each change, so what someone has typed there since is kept, and comes
//! into force with it.
//!
//! [`Store::changed`] is what a change would make of the file, or why it is
//! refused. It changes nothing: the daemon first puts the gate it describes
//! in place, and writes the file only if that worked. Who may ask for a
//! change is `control`'s business.

use std::net::IpAddr;
use std::path::PathBuf;

use toml_edit::{Array, DocumentMut, Item, RawString, Value as TomlValue};

use crate::config::{self, Config, ConfigError};
use crate::decide::Limits;
use crate::protocol::{List, Number, Request, Settings, Value};
use crate::ruleset::Gate;

/// Entries one list may be given here. Nobody has this many; it bounds the
/// file and the answer to `settings`.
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

/// `floor` is the memory floor where the file sets none.
fn number_of(config: &Config, number: Number, floor: u64) -> u64 {
    match number {
        Number::IdleMinutes => config.idle_minutes,
        Number::DrainSeconds => config.drain_seconds,
        Number::MinMemAvailableMib => config.min_mem_available_mib.unwrap_or(floor),
        Number::GpuResetCooldownMinutes => config.gpu_reset_cooldown_minutes,
    }
}

/// The file as a change would leave it, and what it then says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    text: String,
    config: Config,
}

/// Settings, and the gate they describe.
#[derive(Debug, Clone)]
pub struct Effective {
    pub config: Config,
    pub limits: Limits,
    pub gate: Gate,
    /// The gated users' numbers. Not the gate's `uids`, which are empty
    /// where local users can't be gated.
    pub gated: Vec<u32>,
    /// Gated names that no account has.
    pub missing: Vec<String>,
}

pub struct Store {
    /// `desk-gate.toml`.
    file: PathBuf,
    config: Config,
    accounts: Accounts,
    /// Whether the firewall here can tell local users apart.
    gates_users: bool,
    /// The memory floor in MiB where the file sets none.
    floor: u64,
}

impl Store {
    /// Reads the file. One that isn't there sets nothing; one that can't be
    /// read or understood is an error, as leaving out a client would open
    /// the gate to it.
    pub fn load(
        file: PathBuf,
        accounts: Accounts,
        gates_users: bool,
        automatic_floor_mib: u64,
    ) -> Result<Self, ConfigError> {
        Ok(Self {
            config: Config::load(&file)?,
            file,
            accounts,
            gates_users,
            floor: automatic_floor_mib,
        })
    }

    /// The settings in force.
    pub fn effective(&self) -> Effective {
        self.described_by(self.config.clone())
    }

    /// What they would be with `edit` made.
    pub fn effective_with(&self, edit: &Edit) -> Effective {
        self.described_by(self.at_run_time(edit.config.clone()))
    }

    /// The daemon's own rhythm is what it was started with: how often it
    /// looks, and how long an allow lasts between looks, go together.
    fn at_run_time(&self, config: Config) -> Config {
        Config {
            poll_seconds: self.config.poll_seconds,
            open_ttl: self.config.open_ttl,
            ..config
        }
    }

    fn described_by(&self, config: Config) -> Effective {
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
            limits: config.limits(self.floor),
            config,
            gate,
            gated,
            missing,
        }
    }

    /// What `change` would make of the file; `None` when it is so already.
    /// `desk` is the user whose session is at the desk, or `None` if that
    /// can't be told.
    pub fn changed(
        &self,
        change: &Change,
        desk: Option<Option<u32>>,
    ) -> Result<Option<Edit>, String> {
        let text = match std::fs::read_to_string(&self.file) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(self.at(&e)),
        };
        let now = Config::parse(&text).map_err(|e| self.at(&e))?;
        let edited = match change {
            Change::Add(list, value) => self.add(&text, &now, *list, value, desk)?,
            Change::Remove(list, value) => remove(&text, &now, *list, value)?,
            Change::Set(number, value) => set(&text, &now, *number, *value, self.floor)?,
        };
        let Some(edited) = edited else {
            return Ok(None);
        };
        // What was asked for is in the words of the file, or it is not done.
        let config = Config::parse(&edited).map_err(|e| self.at(&e))?;
        Ok(Some(Edit {
            text: edited,
            config,
        }))
    }

    fn at(&self, error: &dyn std::fmt::Display) -> String {
        format!("{}: {error}", self.file.display())
    }

    fn add(
        &self,
        text: &str,
        now: &Config,
        list: List,
        value: &str,
        desk: Option<Option<u32>>,
    ) -> Result<Option<String>, String> {
        let (there, value) = match list {
            List::Sources => {
                let ip = address(value)?;
                if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
                    return Err(format!("{ip} is not another machine's address"));
                }
                (holds(now, ip), TomlValue::from(ip.to_string()))
            }
            List::Users => {
                self.may_be_gated(value, desk)?;
                (
                    now.users.iter().any(|user| user == value),
                    TomlValue::from(value),
                )
            }
            List::Ports => {
                let port = port(value)?;
                (now.ports.contains(&port), TomlValue::from(i64::from(port)))
            }
        };
        if there {
            return Ok(None);
        }
        if entries(now, list).len() >= MOST {
            return Err(format!("{} has {MOST} entries already", list.name()));
        }
        edit_list(text, now, list, |array| push(array, value)).map(Some)
    }

    /// A gated user may ask the daemon for nothing: gating root, or whoever
    /// is sitting here, would leave nobody who can undo it or work the gate.
    fn may_be_gated(&self, user: &str, desk: Option<Option<u32>>) -> Result<(), String> {
        if !self.gates_users {
            return Err(
                "users of this machine can't be gated on Windows yet: only other machines, by address"
                    .to_string(),
            );
        }
        let (numbers, missing) = (self.accounts)(std::slice::from_ref(&user.to_string()));
        if !missing.is_empty() || numbers.is_empty() {
            return Err(format!("{user:?} is not an account here"));
        }
        if numbers.contains(&0) {
            return Err("root can't be gated".to_string());
        }
        match desk {
            None => {
                Err("can't tell who is at the desk just now, so no user can be gated".to_string())
            }
            Some(Some(desk)) if numbers.contains(&desk) => Err(format!(
                "{user:?} is the user at the desk, and would no longer be able to work the gate"
            )),
            Some(_) => Ok(()),
        }
    }

    /// Writes the file, whole or not at all, and holds to it.
    pub fn keep(&mut self, edit: Edit) -> Result<(), String> {
        let write = || -> std::io::Result<()> {
            // A link stays one: what it points to is replaced.
            let file = match self.file.canonicalize() {
                Ok(file) => file,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => self.file.clone(),
                Err(e) => return Err(e),
            };
            let tmp = file.with_extension("toml.tmp");
            let mut out = std::fs::File::create(&tmp)?;
            if let Ok(before) = std::fs::metadata(&file) {
                std::fs::set_permissions(&tmp, before.permissions())?;
            }
            std::io::Write::write_all(&mut out, edit.text.as_bytes())?;
            out.sync_all()?;
            drop(out);
            std::fs::rename(&tmp, &file)
        };
        write().map_err(|e| format!("can't write {}: {e}", self.file.display()))?;
        self.config = self.at_run_time(edit.config);
        Ok(())
    }

    /// The settings in force, as a person is shown them.
    pub fn view(&self) -> Settings {
        let defaults = Config::default();
        let number = |number: Number| Value {
            value: number_of(&self.config, number, self.floor),
            default: number_of(&defaults, number, self.floor),
        };
        Settings {
            file: self.file.display().to_string(),
            sources: entries(&self.config, List::Sources),
            users: entries(&self.config, List::Users),
            gates_users: self.gates_users,
            ports: entries(&self.config, List::Ports),
            idle_minutes: number(Number::IdleMinutes),
            drain_seconds: number(Number::DrainSeconds),
            min_mem_available_mib: number(Number::MinMemAvailableMib),
            gpu_reset_cooldown_minutes: number(Number::GpuResetCooldownMinutes),
        }
    }
}

fn entries(config: &Config, list: List) -> Vec<String> {
    match list {
        List::Sources => config.sources.iter().map(ToString::to_string).collect(),
        List::Users => config.users.clone(),
        List::Ports => config.ports.iter().map(ToString::to_string).collect(),
    }
}

/// Whether `ip` is gated, whichever way the file writes it.
fn holds(config: &Config, ip: IpAddr) -> bool {
    config.sources.iter().any(|held| held.to_canonical() == ip)
}

fn remove(text: &str, now: &Config, list: List, value: &str) -> Result<Option<String>, String> {
    let at = match list {
        List::Sources => {
            let ip = address(value)?;
            now.sources
                .iter()
                .position(|held| held.to_canonical() == ip)
        }
        List::Users => now.users.iter().position(|held| held == value),
        List::Ports => {
            let port = port(value)?;
            now.ports.iter().position(|held| *held == port)
        }
    };
    let at = at.ok_or_else(|| format!("{value:?} is not in {}", list.name()))?;
    if list == List::Ports && now.ports.len() == 1 {
        return Err("the last port can't be removed".to_string());
    }
    edit_list(text, now, list, |array| take(array, at)).map(Some)
}

fn set(
    text: &str,
    now: &Config,
    number: Number,
    value: Option<u64>,
    floor: u64,
) -> Result<Option<String>, String> {
    if let Some(value) = value {
        in_range(number, value)?;
    }
    // The memory floor's default is the machine's, so a number in the file
    // is never the same as none, even when they agree today.
    let (wanted, so_already) = match (number, value) {
        (Number::MinMemAvailableMib, None) => {
            return now
                .min_mem_available_mib
                .map(|_| without(text, number.name()))
                .transpose();
        }
        (Number::MinMemAvailableMib, Some(value)) => {
            (value, now.min_mem_available_mib == Some(value))
        }
        _ => {
            let wanted = value.unwrap_or_else(|| number_of(&Config::default(), number, floor));
            (wanted, wanted == number_of(now, number, floor))
        }
    };
    if so_already {
        return Ok(None);
    }
    let mut document = document(text)?;
    let name = number.name();
    if let Some(held) = document.get_mut(name).and_then(Item::as_value_mut) {
        let around = held.decor().clone();
        *held = TomlValue::from(i64::try_from(wanted).map_err(|e| e.to_string())?);
        *held.decor_mut() = around;
        return Ok(Some(document.to_string()));
    }
    Ok(Some(with_new_line(text, name, &wanted.to_string())))
}

fn document(text: &str) -> Result<DocumentMut, String> {
    text.parse::<DocumentMut>()
        .map_err(|e| e.message().to_string())
}

/// `text` with `list` changed by `edit`. A list the file does not have
/// starts out as the one in force, which is the default.
fn edit_list(
    text: &str,
    now: &Config,
    list: List,
    edit: impl FnOnce(&mut Array),
) -> Result<String, String> {
    let mut document = document(text)?;
    if let Some(array) = document.get_mut(list.name()).and_then(Item::as_array_mut) {
        edit(array);
        return Ok(document.to_string());
    }
    let mut array = Array::new();
    for entry in entries(now, list) {
        array.push(match list {
            List::Ports => TomlValue::from(i64::from(port(&entry)?)),
            _ => TomlValue::from(entry),
        });
    }
    edit(&mut array);
    Ok(with_new_line(text, list.name(), array.to_string().trim()))
}

/// `text` with the line that sets `name` made a comment, which is how the
/// example shows a setting left at its default. A line that isn't written
/// plainly (a quoted name) is taken out.
fn without(text: &str, name: &str) -> Result<String, String> {
    let Some(at) = config::line_of(text, name) else {
        let mut document = document(text)?;
        document.remove(name);
        return Ok(document.to_string());
    };
    Ok(text
        .split_inclusive('\n')
        .zip(1..)
        .map(|(line, number)| {
            if number == at {
                format!("#{}", line.trim_start())
            } else {
                line.to_string()
            }
        })
        .collect())
}

/// `text` with a setting it does not have yet: in place of the example's
/// `#name = ...` where that is there, under the words that explain it, and
/// otherwise at the end.
fn with_new_line(text: &str, name: &str, value: &str) -> String {
    let line = format!("{name} = {value}");
    let example = text.lines().position(|line| {
        line.strip_prefix('#')
            .and_then(|rest| rest.trim_start().strip_prefix(name))
            .is_some_and(|rest| rest.trim_start().starts_with('='))
    });
    let mut lines: Vec<&str> = text.lines().collect();
    match example {
        Some(at) => lines[at] = &line,
        None => lines.push(&line),
    }
    lines.join("\n") + "\n"
}

fn raw(text: Option<&RawString>) -> String {
    text.and_then(RawString::as_str)
        .unwrap_or_default()
        .to_string()
}

/// Adds `value` last. In a list with a line for each entry it gets its own,
/// and a comment after the entry before it stays with that one.
fn push(array: &mut Array, value: TomlValue) {
    let trailing = raw(Some(array.trailing()));
    if array.is_empty() || !trailing.contains('\n') {
        array.push(value);
        return;
    }
    let first = raw(array.get(0).and_then(|first| first.decor().prefix()));
    let indent = first.rsplit('\n').next().unwrap_or_default().to_string();
    let before = format!("{}\n{indent}", trailing.trim_end());
    array.push_formatted(value.decorated(before, ""));
    array.set_trailing("\n");
    array.set_trailing_comma(true);
}

/// Takes out the entry at `at`, with the comment after it on its line. What
/// the line before it ends with is kept.
fn take(array: &mut Array, at: usize) {
    let removed = array.remove(at);
    let before = raw(removed.decor().prefix());
    let after = match array.get(at) {
        Some(next) => raw(next.decor().prefix()),
        None => raw(Some(array.trailing())),
    };
    // Up to its first line break, what follows an entry belongs to the one
    // before it.
    let kept = match (before.split_once('\n'), after.split_once('\n')) {
        (Some((ends, _)), Some((_, rest))) => format!("{ends}\n{rest}"),
        _ if at == 0 && array.get(0).is_some() => before,
        _ => return,
    };
    match array.get_mut(at) {
        Some(next) => next.decor_mut().set_prefix(kept),
        None => array.set_trailing(kept),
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
        std::fs::write(dir.0.join("desk-gate.toml"), file).unwrap();
        load(dir).unwrap()
    }

    fn load(dir: &RunDir) -> Result<Store, ConfigError> {
        Store::load(dir.0.join("desk-gate.toml"), accounts(), true, 3072)
    }

    fn text(dir: &RunDir) -> String {
        std::fs::read_to_string(dir.0.join("desk-gate.toml")).unwrap()
    }

    const DESK: Option<Option<u32>> = Some(Some(1000));

    fn make(store: &mut Store, change: Change) -> Result<(), String> {
        match store.changed(&change, DESK)? {
            Some(edit) => store.keep(edit),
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
    fn a_change_is_in_the_file_and_survives_a_restart() {
        let dir = RunDir::new();
        let mut store = store(&dir, "sources = [\"192.0.2.10\"]\nports = [8080]\n");
        add(&mut store, List::Sources, "192.0.2.20").unwrap();
        add(&mut store, List::Sources, "2001:db8::20").unwrap();
        add(&mut store, List::Users, "ci-runner").unwrap();
        add(&mut store, List::Ports, "1234").unwrap();
        remove(&mut store, List::Sources, "192.0.2.10").unwrap();
        make(&mut store, Change::Set(Number::IdleMinutes, Some(20))).unwrap();
        assert_eq!(
            text(&dir),
            "sources = [\"192.0.2.20\", \"2001:db8::20\"]\nports = [8080, 1234]\nusers = [\"ci-runner\"]\nidle_minutes = 20\n"
        );
        let again = load(&dir).unwrap();
        for store in [&store, &again] {
            let effective = store.effective();
            assert_eq!(effective.gate.uids, [947]);
            assert_eq!(effective.gate.ports, [8080, 1234]);
            assert_eq!(effective.config.idle_minutes, 20);
        }
        assert_eq!(again.view(), store.view());
    }

    #[test]
    fn where_users_cannot_be_gated_none_is_added() {
        let dir = RunDir::new();
        std::fs::write(dir.0.join("desk-gate.toml"), "users = [\"ci-runner\"]\n").unwrap();
        let mut store = Store::load(dir.0.join("desk-gate.toml"), accounts(), false, 3072).unwrap();
        assert!(!store.view().gates_users);
        let error = add(&mut store, List::Users, "ci-runner").unwrap_err();
        assert!(error.contains("can't be gated on Windows"), "{error}");
        add(&mut store, List::Sources, "192.0.2.20").unwrap();
        remove(&mut store, List::Users, "ci-runner").unwrap();
        assert_eq!(store.view().users, [""; 0]);
    }

    #[test]
    fn the_rest_of_the_file_is_left_as_it_was() {
        let dir = RunDir::new();
        let mut store = store(
            &dir,
            "# Mine.\nsources = [\n  \"192.0.2.10\", # the CI host\n  \"192.0.2.11\", # the NAS\n]\n\n# Lunch.\nidle_minutes = 5 # short\npoll_seconds = 20\n",
        );
        add(&mut store, List::Sources, "192.0.2.12").unwrap();
        make(&mut store, Change::Set(Number::IdleMinutes, Some(30))).unwrap();
        assert_eq!(
            text(&dir),
            "# Mine.\nsources = [\n  \"192.0.2.10\", # the CI host\n  \"192.0.2.11\", # the NAS\n  \"192.0.2.12\",\n]\n\n# Lunch.\nidle_minutes = 30 # short\npoll_seconds = 20\n"
        );
        remove(&mut store, List::Sources, "192.0.2.11").unwrap();
        assert!(
            text(&dir).contains("[\n  \"192.0.2.10\", # the CI host\n  \"192.0.2.12\",\n]\n"),
            "{}",
            text(&dir)
        );
        remove(&mut store, List::Sources, "192.0.2.10").unwrap();
        remove(&mut store, List::Sources, "192.0.2.12").unwrap();
        assert!(store.view().sources.is_empty());
        assert!(!text(&dir).contains("the CI host"), "{}", text(&dir));
    }

    #[test]
    fn the_example_is_filled_in_where_it_explains_the_setting() {
        let dir = RunDir::new();
        let example = include_str!("../desk-gate.toml.example");
        let mut store = store(&dir, example);
        add(&mut store, List::Sources, "192.0.2.20").unwrap();
        make(&mut store, Change::Set(Number::DrainSeconds, Some(5))).unwrap();
        add(&mut store, List::Ports, "8080").unwrap();
        assert_eq!(
            text(&dir),
            example
                .replace("#sources = []", "sources = [\"192.0.2.20\"]")
                .replace("#drain_seconds = 120", "drain_seconds = 5")
                .replace("#ports = [11434]", "ports = [11434, 8080]")
        );
    }

    #[test]
    fn what_was_typed_in_the_file_since_is_kept_and_comes_into_force() {
        let dir = RunDir::new();
        let mut store = store(&dir, "poll_seconds = 15\n");
        std::fs::write(
            dir.0.join("desk-gate.toml"),
            "poll_seconds = 5\nopen_ttl = 8\nusers = [\"ci-runner\"]\n",
        )
        .unwrap();
        add(&mut store, List::Sources, "192.0.2.20").unwrap();
        let effective = store.effective();
        assert_eq!(effective.gate.uids, [947]);
        // The daemon goes on looking every 15 seconds until it is restarted,
        // and an allow of 8 would run out in between.
        assert_eq!(effective.gate.open_ttl, 60);
        assert_eq!(load(&dir).unwrap().effective().gate.open_ttl, 8);
    }

    #[test]
    fn a_file_that_makes_no_sense_is_not_written_to() {
        let dir = RunDir::new();
        let mut store = store(&dir, "");
        std::fs::write(dir.0.join("desk-gate.toml"), "sources = [\n").unwrap();
        let error = add(&mut store, List::Sources, "192.0.2.20").unwrap_err();
        assert!(error.contains("desk-gate.toml"), "{error}");
        assert_eq!(text(&dir), "sources = [\n");
        assert!(load(&dir).is_err());
    }

    #[test]
    fn a_file_that_is_not_there_is_made() {
        let dir = RunDir::new();
        let mut store = load(&dir).unwrap();
        add(&mut store, List::Sources, "192.0.2.20").unwrap();
        assert_eq!(text(&dir), "sources = [\"192.0.2.20\"]\n");
    }

    #[cfg(unix)]
    #[test]
    fn the_files_mode_and_a_link_to_it_are_kept() {
        use std::os::unix::fs::PermissionsExt;
        let dir = RunDir::new();
        let real = dir.0.join("real.toml");
        std::fs::write(&real, "").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o640)).unwrap();
        std::os::unix::fs::symlink(&real, dir.0.join("desk-gate.toml")).unwrap();
        let mut store = load(&dir).unwrap();
        add(&mut store, List::Sources, "192.0.2.20").unwrap();
        let link = std::fs::symlink_metadata(dir.0.join("desk-gate.toml")).unwrap();
        assert!(link.is_symlink());
        let mode = std::fs::metadata(&real).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o640);
        assert!(text(&dir).contains("192.0.2.20"));
    }

    #[test]
    fn a_number_goes_back_to_the_default() {
        let dir = RunDir::new();
        let mut store = store(&dir, "");
        make(&mut store, Change::Set(Number::DrainSeconds, Some(5))).unwrap();
        make(&mut store, Change::Set(Number::DrainSeconds, None)).unwrap();
        let value = store.view().drain_seconds;
        assert_eq!((value.value, value.default), (120, 120));
    }

    #[test]
    fn the_memory_floor_is_the_machines_until_the_file_sets_one() {
        let dir = RunDir::new();
        let example = include_str!("../desk-gate.toml.example");
        let mut store = store(&dir, example);
        let floor = |store: &Store| {
            let value = store.view().min_mem_available_mib;
            assert_eq!(store.effective().limits.min_mem_mib, value.value);
            (value.value, value.default)
        };
        let set = |store: &mut Store, value| {
            make(store, Change::Set(Number::MinMemAvailableMib, value)).unwrap();
        };
        assert_eq!(floor(&store), (3072, 3072));
        set(&mut store, None);
        assert_eq!(text(&dir), example);

        // Asked for by number, it stays that number on any machine.
        set(&mut store, Some(3072));
        assert!(text(&dir).contains("\nmin_mem_available_mib = 3072\n"));
        set(&mut store, Some(4096));
        assert_eq!(floor(&store), (4096, 3072));

        // Back to the default is back to the machine's, not to a number.
        set(&mut store, None);
        assert_eq!(floor(&store), (3072, 3072));
        assert_eq!(
            text(&dir),
            example.replace(
                "#min_mem_available_mib = 8192",
                "#min_mem_available_mib = 4096"
            )
        );
        assert_eq!(floor(&load(&dir).unwrap()), (3072, 3072));
    }

    #[test]
    fn a_floor_written_in_an_unusual_way_goes_back_to_the_default() {
        for file in [
            "\"min_mem_available_mib\" = 4096\nidle_minutes = 5\n",
            "  min_mem_available_mib=4096 # mine\nidle_minutes = 5",
        ] {
            let dir = RunDir::new();
            let mut store = store(&dir, file);
            make(&mut store, Change::Set(Number::MinMemAvailableMib, None)).unwrap();
            assert_eq!(store.view().min_mem_available_mib.value, 3072, "{file}");
            assert_eq!(store.view().idle_minutes.value, 5, "{file}");
        }
    }

    #[test]
    fn adding_a_port_keeps_the_default_one() {
        let dir = RunDir::new();
        let mut store = store(&dir, "");
        add(&mut store, List::Ports, "8080").unwrap();
        assert_eq!(store.effective().gate.ports, [11434, 8080]);
        remove(&mut store, List::Ports, "11434").unwrap();
        assert_eq!(text(&dir), "ports = [8080]\n");
        assert!(remove(&mut store, List::Ports, "8080").is_err());
    }

    #[test]
    fn nobody_can_be_locked_out_of_the_gate() {
        let dir = RunDir::new();
        let store = store(&dir, "");
        let try_user = |user: &str, desk| {
            store
                .changed(&Change::Add(List::Users, user.to_string()), desk)
                .map(|edit| edit.is_some())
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
        assert_eq!(text(&dir), "");
    }

    #[test]
    fn adding_what_is_there_changes_nothing() {
        let dir = RunDir::new();
        let file = "sources = [\"192.0.2.10\"]\n";
        let mut store = store(&dir, file);
        add(&mut store, List::Sources, "::ffff:192.0.2.10").unwrap();
        add(&mut store, List::Ports, "11434").unwrap();
        make(&mut store, Change::Set(Number::IdleMinutes, Some(10))).unwrap();
        assert_eq!(text(&dir), file);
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
    fn a_name_with_a_backslash_is_written_so_it_can_be_read() {
        let user = "OFFICE\\ci \"x\"";
        let text = edit_list("", &Config::default(), List::Users, |array| {
            push(array, TomlValue::from(user));
        })
        .unwrap();
        assert_eq!(Config::parse(&text).unwrap().users, [user]);
    }
}
