//! `desk-gate migrate-config`: the bash version's `desk-gate.conf` as TOML.
//!
//! The old file is a shell script that the bash version sourced. It is read
//! here as text and never run: only plain `DESK_GATE_NAME=value` lines are
//! understood. Anything else (a command substitution, a variable expansion,
//! any other shell) is an error naming the line, because guessing what a
//! script would have computed could gate the wrong clients. Such a value has
//! to be carried over by hand.

use std::fmt;

use crate::config::Config;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrateError {
    /// The line of the old file at fault; 0 when it is the result as a whole.
    pub line: usize,
    pub message: String,
}

impl fmt::Display for MigrateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            0 => f.write_str(&self.message),
            line => write!(f, "line {line}: {}", self.message),
        }
    }
}

impl std::error::Error for MigrateError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Migrated {
    /// The new file's text.
    pub toml: String,
    /// What was not carried over, and why. Never empty silently: every line
    /// of the old file that set something is either in `toml` or here.
    pub notes: Vec<String>,
}

/// How an old setting's value becomes a TOML value.
#[derive(Clone, Copy)]
enum Shape {
    Number,
    /// Space-separated numbers, to an array.
    Numbers,
    /// Space-separated words, to an array of strings.
    Words,
}

/// Every setting the bash version reads from its file, in the order the new
/// file lists them.
const SETTINGS: [(&str, &str, Shape); 11] = [
    ("DESK_GATE_PORTS", "ports", Shape::Numbers),
    ("DESK_GATE_SOURCES", "sources", Shape::Words),
    ("DESK_GATE_USERS", "users", Shape::Words),
    ("DESK_GATE_IDLE_MINUTES", "idle_minutes", Shape::Number),
    ("DESK_GATE_POLL_SECONDS", "poll_seconds", Shape::Number),
    (
        "DESK_GATE_MIN_MEM_AVAILABLE_MIB",
        "min_mem_available_mib",
        Shape::Number,
    ),
    (
        "DESK_GATE_MEM_RESUME_MARGIN_MIB",
        "mem_resume_margin_mib",
        Shape::Number,
    ),
    (
        "DESK_GATE_GPU_RESET_COOLDOWN_MINUTES",
        "gpu_reset_cooldown_minutes",
        Shape::Number,
    ),
    ("DESK_GATE_OPEN_TTL", "open_ttl", Shape::Number),
    ("DESK_GATE_DRAIN_SECONDS", "drain_seconds", Shape::Number),
    (
        "DESK_GATE_HEARTBEAT_MINUTES",
        "heartbeat_minutes",
        Shape::Number,
    ),
];

/// The bash version took these from the environment, for its tests; they
/// were never settings, and the port's equivalents are environment variables
/// too.
const TEST_ONLY: [&str; 3] = ["DESK_GATE_CONFIG", "DESK_GATE_RUN", "DESK_GATE_MEMINFO"];

fn fail<T>(line: usize, message: impl Into<String>) -> Result<T, MigrateError> {
    Err(MigrateError {
        line,
        message: message.into(),
    })
}

/// One line of the old file: nothing, or a name and its literal value.
fn assignment(number: usize, line: &str) -> Result<Option<(&str, String)>, MigrateError> {
    let text = line.trim();
    if text.is_empty() || text.starts_with('#') {
        return Ok(None);
    }
    let text = text.strip_prefix("export ").map_or(text, str::trim_start);
    let Some((name, rest)) = text.split_once('=') else {
        return fail(
            number,
            "not a NAME=value assignment; desk-gate.conf was a shell script, and only plain assignments can be migrated",
        );
    };
    let is_name = !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !is_name {
        return fail(
            number,
            format!(
                "'{name}' is not a variable name; only plain NAME=value assignments can be migrated"
            ),
        );
    }
    let (value, after) = match rest.chars().next() {
        Some('"') => {
            let Some(end) = rest[1..].find('"') else {
                return fail(number, "the double quote is not closed on this line");
            };
            let value = &rest[1..=end];
            if let Some(shell) = value.chars().find(|c| matches!(c, '$' | '`' | '\\')) {
                return fail(
                    number,
                    format!(
                        "'{shell}' inside double quotes is shell (an expansion, a substitution or an escape); work the value out and set it by hand"
                    ),
                );
            }
            (value, &rest[end + 2..])
        }
        Some('\'') => {
            let Some(end) = rest[1..].find('\'') else {
                return fail(number, "the single quote is not closed on this line");
            };
            (&rest[1..=end], &rest[end + 2..])
        }
        _ => {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let value = &rest[..end];
            let plain = |c: char| {
                c.is_ascii_alphanumeric()
                    || matches!(c, '.' | ':' | '_' | '-' | '/' | ',' | '+' | '@' | '%')
            };
            if let Some(shell) = value.chars().find(|c| !plain(*c)) {
                return fail(
                    number,
                    format!(
                        "'{shell}' in an unquoted value is shell syntax; only a literal value can be migrated"
                    ),
                );
            }
            (value, &rest[end..])
        }
    };
    // After the value: nothing, or a comment set off by whitespace. More
    // text would be a second word (a command to run with the variable set)
    // or a value glued together from several quoted parts.
    let trailing = after.trim_start();
    if !(trailing.is_empty() || (trailing.starts_with('#') && trailing.len() < after.len())) {
        return fail(
            number,
            format!(
                "unexpected '{trailing}' after the value; only one literal value per line can be migrated"
            ),
        );
    }
    Ok(Some((name, value.to_string())))
}

fn number(line: usize, name: &str, word: &str) -> Result<u64, MigrateError> {
    word.parse().or_else(|_| {
        fail(line, format!("{name}: '{word}' is not a whole number (the bash version would have evaluated it as arithmetic; work it out and set it by hand)"))
    })
}

fn render(line: usize, name: &str, value: &str, shape: Shape) -> Result<String, MigrateError> {
    Ok(match shape {
        Shape::Number => {
            if value.split_whitespace().count() != 1 {
                return fail(
                    line,
                    format!("{name}: expected one number, found '{value}'"),
                );
            }
            number(line, name, value.trim())?.to_string()
        }
        Shape::Numbers => {
            let numbers = value
                .split_whitespace()
                .map(|word| number(line, name, word).map(|n| n.to_string()))
                .collect::<Result<Vec<_>, _>>()?;
            format!("[{}]", numbers.join(", "))
        }
        Shape::Words => {
            let words: Vec<String> = value
                .split_whitespace()
                .map(|word| toml::Value::String(word.to_string()).to_string())
                .collect();
            format!("[{}]", words.join(", "))
        }
    })
}

/// Turns the text of a `desk-gate.conf` into the text of a
/// `desk-gate.toml`, checked with the daemon's own loader. `from` names the
/// old file in the new one's first line.
pub fn migrate(conf: &str, from: &str) -> Result<Migrated, MigrateError> {
    // As in the shell, the last assignment of a name is the one that counts.
    let mut set: Vec<(usize, &str, String)> = Vec::new();
    let mut notes = Vec::new();
    for (index, line) in conf.lines().enumerate() {
        let number = index + 1;
        if line.trim_end().ends_with('\\') && !line.trim_start().starts_with('#') {
            return fail(
                number,
                "a line continued with a backslash can't be migrated; put the assignment on one line",
            );
        }
        let Some((name, value)) = assignment(number, line)? else {
            continue;
        };
        if SETTINGS.iter().any(|(old, _, _)| *old == name) {
            set.retain(|(_, earlier, _)| *earlier != name);
            set.push((number, name, value));
        } else if TEST_ONLY.contains(&name) {
            notes.push(format!(
                "line {number}: {name} was only ever read from the environment, for tests; it has no setting in the new file and is left out"
            ));
        } else if name.starts_with("DESK_GATE_") {
            notes.push(format!(
                "line {number}: {name} is not a setting desk-gate knows; it has no equivalent and is left out"
            ));
        } else {
            notes.push(format!(
                "line {number}: {name} is not a desk-gate setting; it is left out (nothing can refer to it: expansions are not migrated)"
            ));
        }
    }

    let mut toml = format!(
        "# Migrated from {from} by `desk-gate migrate-config`.\n\
         # Settings that file left at their defaults are not listed; see\n\
         # desk-gate.toml.example for every setting and its default.\n"
    );
    for (old, new, shape) in SETTINGS {
        let Some((line, _, value)) = set.iter().find(|(_, name, _)| *name == old) else {
            continue;
        };
        // The bash version read every setting as ${NAME:-default}: set but
        // empty meant the default. The same here, except for the two lists
        // whose default is empty anyway.
        if value.trim().is_empty() && !matches!(new, "sources" | "users") {
            notes.push(format!(
                "line {line}: {old} is empty, which meant the default; left out"
            ));
            continue;
        }
        toml.push_str(&format!("{new} = {}\n", render(*line, old, value, shape)?));
    }
    if let Err(e) = Config::parse(&toml) {
        return fail(
            0,
            format!("the migrated settings are not a valid configuration: {e}"),
        );
    }
    Ok(Migrated { toml, notes })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::IpAddr;

    fn config(conf: &str) -> Config {
        let migrated = migrate(conf, "old.conf").unwrap();
        assert!(migrated.notes.is_empty(), "{:?}", migrated.notes);
        Config::parse(&migrated.toml).unwrap()
    }

    fn error(conf: &str) -> MigrateError {
        migrate(conf, "old.conf").unwrap_err()
    }

    #[test]
    fn the_shipped_example_migrates_to_the_defaults() {
        let example = include_str!("../desk-gate.conf.example");
        assert_eq!(config(example), Config::default());
        // And with every setting it documents switched on, at the value shown.
        let uncommented: String = example
            .lines()
            .map(|line| {
                line.strip_prefix("#DESK_GATE_")
                    .map_or(line.to_string(), |rest| format!("DESK_GATE_{rest}"))
            })
            .collect::<Vec<_>>()
            .join("\n");
        let migrated = migrate(&uncommented, "old.conf").unwrap();
        assert_eq!(migrated.notes, Vec::<String>::new());
        assert_eq!(
            migrated.toml.lines().filter(|l| l.contains(" = ")).count(),
            SETTINGS.len()
        );
        assert_eq!(Config::parse(&migrated.toml).unwrap(), Config::default());
    }

    #[test]
    fn every_setting_the_bash_version_reads_is_mapped() {
        let script = include_str!("../desk-gate");
        for (old, _, _) in SETTINGS {
            assert!(
                script.contains(&format!("${{{old}:-")),
                "{old} is not read by the script"
            );
        }
        // Nothing the script reads from its file is missing here.
        let mut read: Vec<&str> = script
            .match_indices("${DESK_GATE_")
            .map(|(at, _)| {
                let name = &script[at + 2..];
                &name[..name
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .unwrap()]
            })
            .filter(|name| !TEST_ONLY.contains(name))
            .collect();
        read.sort_unstable();
        read.dedup();
        let mut mapped: Vec<&str> = SETTINGS.iter().map(|(old, _, _)| *old).collect();
        mapped.sort_unstable();
        assert_eq!(read, mapped);
    }

    #[test]
    fn each_setting_round_trips() {
        let migrated = config(
            "DESK_GATE_PORTS=\"11434 3003\"\n\
             DESK_GATE_SOURCES=\"192.0.2.10 2001:db8::10\"\n\
             DESK_GATE_USERS='ci-runner batch'\n\
             DESK_GATE_IDLE_MINUTES=7\n\
             DESK_GATE_POLL_SECONDS=5\n\
             DESK_GATE_MIN_MEM_AVAILABLE_MIB=4096\n\
             DESK_GATE_MEM_RESUME_MARGIN_MIB=512\n\
             DESK_GATE_GPU_RESET_COOLDOWN_MINUTES=45\n\
             DESK_GATE_OPEN_TTL=90\n\
             DESK_GATE_DRAIN_SECONDS=30\n\
             DESK_GATE_HEARTBEAT_MINUTES=0\n",
        );
        let expected = Config {
            ports: vec![11434, 3003],
            sources: vec![
                "192.0.2.10".parse::<IpAddr>().unwrap(),
                "2001:db8::10".parse().unwrap(),
            ],
            users: vec!["ci-runner".to_string(), "batch".to_string()],
            idle_minutes: 7,
            poll_seconds: 5,
            min_mem_available_mib: 4096,
            mem_resume_margin_mib: 512,
            gpu_reset_cooldown_minutes: 45,
            open_ttl: 90,
            drain_seconds: 30,
            heartbeat_minutes: 0,
        };
        assert_eq!(migrated, expected);
    }

    #[test]
    fn quoting_comments_blank_lines_and_export_are_read_as_the_shell_reads_them() {
        let migrated = config(
            "# a comment\n\
             \n\
             \tDESK_GATE_PORTS=11434   # Ollama\n\
             export DESK_GATE_USERS=\"ci-runner\"\t# the runner\n\
             DESK_GATE_SOURCES='192.0.2.10'\n\
             DESK_GATE_IDLE_MINUTES=\"7\"\n",
        );
        assert_eq!(migrated.ports, [11434]);
        assert_eq!(migrated.users, ["ci-runner"]);
        assert_eq!(migrated.sources.len(), 1);
        assert_eq!(migrated.idle_minutes, 7);
    }

    #[test]
    fn the_last_assignment_of_a_name_wins() {
        assert_eq!(
            config("DESK_GATE_OPEN_TTL=45\nDESK_GATE_OPEN_TTL=90\n").open_ttl,
            90
        );
    }

    #[test]
    fn an_empty_value_means_the_default_and_is_said() {
        let migrated = migrate(
            "DESK_GATE_POLL_SECONDS=\nDESK_GATE_PORTS=\"\"\nDESK_GATE_SOURCES=\"\"\n",
            "old.conf",
        )
        .unwrap();
        assert_eq!(Config::parse(&migrated.toml).unwrap(), Config::default());
        assert_eq!(migrated.notes.len(), 2);
        assert!(
            migrated.notes[0].contains("DESK_GATE_PORTS is empty")
                || migrated.notes[1].contains("DESK_GATE_PORTS is empty")
        );
        assert!(migrated.toml.contains("sources = []"));
    }

    #[test]
    fn what_has_no_equivalent_is_reported_not_dropped() {
        let migrated = migrate(
            "DESK_GATE_RUN=/tmp/run\nDESK_GATE_COLOUR=blue\nPATH=/usr/bin\nDESK_GATE_OPEN_TTL=90\n",
            "old.conf",
        )
        .unwrap();
        assert_eq!(migrated.notes.len(), 3);
        assert!(migrated.notes[0].starts_with("line 1: DESK_GATE_RUN "));
        assert!(migrated.notes[1].starts_with("line 2: DESK_GATE_COLOUR is not a setting"));
        assert!(migrated.notes[2].starts_with("line 3: PATH is not a desk-gate setting"));
        assert!(migrated.toml.contains("open_ttl = 90"));
        assert!(!migrated.toml.contains("blue") && !migrated.toml.contains("/usr/bin"));
    }

    #[test]
    fn each_shell_construct_is_refused_with_its_line_number() {
        for (conf, line, says) in [
            (
                "DESK_GATE_PORTS=11434\nDESK_GATE_SOURCES=\"$(getent hosts runner | cut -d' ' -f1)\"\n",
                2,
                "'$' inside double quotes",
            ),
            (
                "DESK_GATE_SOURCES=$(cat /etc/sources)\n",
                1,
                "'$' in an unquoted value",
            ),
            (
                "\n\nDESK_GATE_SOURCES=`cat /etc/sources`\n",
                3,
                "'`' in an unquoted value",
            ),
            (
                "DESK_GATE_SOURCES=\"`cat /etc/sources`\"\n",
                1,
                "'`' inside double quotes",
            ),
            (
                "DESK_GATE_USERS=\"$RUNNER_USER\"\n",
                1,
                "'$' inside double quotes",
            ),
            (
                "DESK_GATE_USERS=${RUNNER_USER:-ci}\n",
                1,
                "'$' in an unquoted value",
            ),
            (
                "DESK_GATE_USERS=\"ci\\ runner\"\n",
                1,
                "'\\' inside double quotes",
            ),
            (
                "# fine\nif [ -e /etc/gate ]; then\n",
                2,
                "not a NAME=value assignment",
            ),
            (
                "source /etc/desk-gate/extra.conf\n",
                1,
                "not a NAME=value assignment",
            ),
            (
                ". /etc/desk-gate/extra.conf\n",
                1,
                "not a NAME=value assignment",
            ),
            (
                "DESK_GATE_PORTS=11434; rm -rf /tmp/x\n",
                1,
                "';' in an unquoted value",
            ),
            (
                "DESK_GATE_PORTS=11434 3003\n",
                1,
                "unexpected '3003' after the value",
            ),
            (
                "DESK_GATE_PORTS=11434 && true\n",
                1,
                "unexpected '&& true' after the value",
            ),
            (
                "DESK_GATE_SOURCES=\"192.0.2.10\"\" 192.0.2.11\"\n",
                1,
                "after the value",
            ),
            (
                "DESK_GATE_SOURCES='192.0.2.10'# no space\n",
                1,
                "after the value",
            ),
            (
                "DESK_GATE_SOURCES=\"192.0.2.10\n",
                1,
                "double quote is not closed",
            ),
            (
                "DESK_GATE_SOURCES='192.0.2.10\n",
                1,
                "single quote is not closed",
            ),
            (
                "DESK_GATE_SOURCES=\"192.0.2.10 \\\n192.0.2.11\"\n",
                1,
                "continued with a backslash",
            ),
            ("DESK_GATE_USERS=~runner\n", 1, "'~' in an unquoted value"),
            ("DESK_GATE_USERS=ci*\n", 1, "'*' in an unquoted value"),
            ("DESK_GATE_USERS+=more\n", 1, "is not a variable name"),
            ("DESK_GATE_USERS =ci\n", 1, "is not a variable name"),
            (
                "DESK_GATE_USERS=(ci batch)\n",
                1,
                "'(' in an unquoted value",
            ),
            ("DESK_GATE_IDLE_MINUTES=5+5\n", 1, "not a whole number"),
            ("DESK_GATE_IDLE_MINUTES=ten\n", 1, "not a whole number"),
            (
                "DESK_GATE_IDLE_MINUTES=\"5 10\"\n",
                1,
                "expected one number",
            ),
            (
                "DESK_GATE_PORTS=\"11434 ollama\"\n",
                1,
                "not a whole number",
            ),
        ] {
            let error = error(conf);
            assert_eq!(error.line, line, "{conf:?}: {error}");
            assert!(error.message.contains(says), "{conf:?}: {error}");
            assert!(error.to_string().starts_with(&format!("line {line}: ")));
        }
    }

    #[test]
    fn a_result_the_daemon_would_refuse_is_not_written() {
        // The bash version took any address family nft did; a network was
        // never valid, and the port's loader says so.
        let error = error("DESK_GATE_SOURCES=\"192.0.2.0/24\"\n");
        assert_eq!(error.line, 0);
        assert!(
            error.message.contains("not a valid configuration"),
            "{error}"
        );
        assert!(
            migrate("DESK_GATE_OPEN_TTL=10\n", "old.conf")
                .unwrap_err()
                .message
                .contains("open_ttl")
        );
    }

    #[test]
    fn single_quotes_keep_everything_literal() {
        // No shell meaning inside single quotes, so nothing to refuse; the
        // loader then judges the value.
        let error = error("DESK_GATE_SOURCES='$(hostname)'\n");
        assert_eq!(error.line, 0);
    }

    #[test]
    fn the_new_file_says_where_it_came_from() {
        let migrated = migrate("DESK_GATE_OPEN_TTL=90\n", "/etc/desk-gate/desk-gate.conf").unwrap();
        assert!(
            migrated
                .toml
                .starts_with("# Migrated from /etc/desk-gate/desk-gate.conf by")
        );
    }
}
