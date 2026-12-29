//! Running `desk-gate config` as an administrator, after the system has asked
//! for a password: polkit's `pkexec` on Linux, the User Account Control
//! prompt on Windows. The app never sees the password, and its own rights
//! never change.

/// Why it did not run, or did not work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotRun {
    /// The person closed the prompt.
    Dismissed,
    Failed(String),
}

/// What to type instead, where no password can be asked for.
#[cfg(not(windows))]
fn by_hand(args: &[String]) -> String {
    format!("In a terminal: sudo desk-gate config {}", args.join(" "))
}

/// Runs `desk-gate config ARGS...` as an administrator and waits for it.
pub fn config(args: &[String]) -> Result<(), NotRun> {
    // The command would reach the installed daemon, not the one this app was
    // pointed at.
    if std::env::var_os("DESK_GATE_RUN").is_some() {
        return Err(NotRun::Failed(
            "DESK_GATE_RUN is set, so this can only be changed with desk-gate config".to_string(),
        ));
    }
    imp::config(args)
}

#[cfg(target_os = "linux")]
mod imp {
    use std::path::Path;
    use std::process::{Command, Stdio};

    use super::{NotRun, by_hand};

    /// Where a package and `install.sh` put it. Never looked for on `PATH`:
    /// it is run as root.
    const PROGRAMS: [&str; 2] = ["/usr/bin/desk-gate", "/usr/local/bin/desk-gate"];
    /// The second is NixOS's.
    const PKEXEC: [&str; 2] = ["/usr/bin/pkexec", "/run/wrappers/bin/pkexec"];

    fn first(paths: [&'static str; 2]) -> Option<&'static str> {
        paths.into_iter().find(|path| Path::new(path).exists())
    }

    pub fn config(args: &[String]) -> Result<(), NotRun> {
        let program = first(PROGRAMS)
            .ok_or_else(|| NotRun::Failed("desk-gate is not installed here".to_string()))?;
        let pkexec = first(PKEXEC).ok_or_else(|| {
            NotRun::Failed(format!(
                "pkexec, which asks for the password, is not installed. {}",
                by_hand(args)
            ))
        })?;
        let output = Command::new(pkexec)
            // It would ask in the terminal the app was started from, if any.
            .arg("--disable-internal-agent")
            .args([program, "config"])
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| NotRun::Failed(format!("{pkexec}: {e}")))?;
        outcome(
            output.status.code(),
            &String::from_utf8_lossy(&output.stderr),
            args,
        )
    }

    /// `pkexec` ends with 126 when the prompt was closed and 127 when it could
    /// not get the rights; any other status is the command's own.
    pub(super) fn outcome(
        status: Option<i32>,
        stderr: &str,
        args: &[String],
    ) -> Result<(), NotRun> {
        match status {
            Some(0) => Ok(()),
            Some(126) => Err(NotRun::Dismissed),
            Some(127) => Err(NotRun::Failed(format!(
                "The system did not give administrator rights. {}",
                by_hand(args)
            ))),
            _ => {
                let said = stderr.trim();
                let said = said.strip_prefix("desk-gate: ").unwrap_or(said);
                Err(NotRun::Failed(if said.is_empty() {
                    "desk-gate config failed without saying why".to_string()
                } else {
                    said.to_string()
                }))
            }
        }
    }
}

#[cfg(windows)]
mod imp {
    use desk_gate::platform::windows::elevate::{Elevated, run};

    use super::NotRun;

    pub fn config(args: &[String]) -> Result<(), NotRun> {
        // The installer puts the two side by side.
        let program = std::env::current_exe()
            .map_err(|e| NotRun::Failed(e.to_string()))?
            .with_file_name("desk-gate.exe");
        if !program.exists() {
            return Err(NotRun::Failed(format!(
                "{} is not there",
                program.display()
            )));
        }
        let mut words = vec!["config".to_string()];
        words.extend_from_slice(args);
        match run(&program, &words) {
            Ok(Elevated::Ended(0)) => Ok(()),
            Ok(Elevated::Dismissed) => Err(NotRun::Dismissed),
            // An elevated program's output can't be read from here.
            Ok(Elevated::Ended(_)) => Err(NotRun::Failed(format!(
                "The daemon refused. To see why, in an administrator's terminal: desk-gate {}",
                words.join(" ")
            ))),
            Err(e) => Err(NotRun::Failed(e.to_string())),
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod imp {
    use super::{NotRun, by_hand};

    pub fn config(args: &[String]) -> Result<(), NotRun> {
        Err(NotRun::Failed(by_hand(args)))
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::NotRun;
    use super::imp::outcome;

    #[test]
    fn a_closed_prompt_is_not_a_failure_to_report() {
        assert_eq!(outcome(Some(126), "", &[]), Err(NotRun::Dismissed));
        assert_eq!(outcome(Some(0), "", &[]), Ok(()));
    }

    #[test]
    fn without_the_rights_it_says_what_to_type() {
        let args = ["remove", "users", "ci"].map(String::from);
        let Err(NotRun::Failed(why)) = outcome(Some(127), "Error executing…", &args) else {
            panic!("it should fail");
        };
        assert!(
            why.ends_with("sudo desk-gate config remove users ci"),
            "{why}"
        );
    }

    #[test]
    fn the_commands_own_refusal_is_passed_on() {
        assert_eq!(
            outcome(Some(1), "desk-gate: no such entry\n", &[]),
            Err(NotRun::Failed("no such entry".to_string()))
        );
        assert!(matches!(outcome(None, "", &[]), Err(NotRun::Failed(_))));
    }
}
