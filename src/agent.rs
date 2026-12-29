//! The agent: runs in the person's graphical session, unprivileged, and
//! tells the daemon when the desk goes idle and when the person is back.
//!
//! It holds one connection to the daemon and repeats its report every
//! [`IDLE_REPEAT`], from the same loop that waits on the idle source. If that
//! loop stops, so do the reports, and the daemon stops believing the last
//! one: a hung or dead agent leaves an unlocked desk "in use".

use std::time::Duration;

use crate::control::IDLE_REPEAT;
use crate::platform::{BackendError, IdleSource};
use crate::protocol::{Request, Response};

/// Why [`report`] returned.
#[derive(Debug)]
pub enum Ended {
    /// The daemon went away. Connect again.
    Daemon(std::io::Error),
    /// The idle source failed, most likely because the session is ending.
    Source(BackendError),
    /// The setting for what counts as idle has changed. Start over with it.
    Threshold,
}

/// The daemon's answer to an agent introducing itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hello {
    /// How long without input counts as idle.
    pub threshold: Duration,
    /// The daemon's version. A daemon before 0.2.0 final does not say.
    pub daemon_version: Option<String>,
}

/// Introduces the agent to the daemon.
pub fn hello(ask: &mut dyn FnMut(&Request) -> std::io::Result<Response>) -> std::io::Result<Hello> {
    let response = ask(&Request::Hello)?;
    let threshold = response
        .idle_seconds
        .map(Duration::from_secs)
        .ok_or_else(|| std::io::Error::other("the daemon did not say what counts as idle"))?;
    Ok(Hello {
        threshold,
        daemon_version: response.version,
    })
}

/// What an agent does about a daemon of another version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Upgrade {
    /// The same version, or a daemon that does not say: carry on.
    Current,
    /// Another version, and this agent is the one that is out of date: end,
    /// so that whatever started it starts the installed program.
    Leave,
    /// Another version, but ending would start this same program again: say
    /// so and carry on.
    Differs,
}

/// An upgrade restarts the daemon and cannot reach into each person's
/// session, so the agent there goes on running the program it was started
/// from. It learns of the upgrade from the daemon it reconnects to.
///
/// It ends only when ending helps. `replaced` is whether the file this
/// process runs from has been replaced; `reconnected` is whether this
/// process has spoken to a daemon before, which is how an upgrade looks
/// where `replaced` can't be told. An agent just started that meets another
/// version (the daemon not restarted yet, or two installs side by side)
/// would only be started again as itself, every few seconds.
pub fn upgrade(daemon: Option<&str>, own: &str, reconnected: bool, replaced: bool) -> Upgrade {
    match daemon {
        None => Upgrade::Current,
        Some(daemon) if daemon == own => Upgrade::Current,
        Some(_) if replaced || reconnected => Upgrade::Leave,
        Some(_) => Upgrade::Differs,
    }
}

/// Whether the file this process runs from has been replaced since it
/// started: an install renames the new program over the old one, and Linux
/// then shows the old one's path as deleted. Elsewhere it is not known.
pub fn program_replaced() -> bool {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_link("/proc/self/exe").is_ok_and(|exe| link_says_deleted(&exe))
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

#[cfg(any(target_os = "linux", test))]
fn link_says_deleted(exe: &std::path::Path) -> bool {
    exe.as_os_str().to_string_lossy().ends_with(" (deleted)")
}

/// Whether an installed copy remains at the path this process was started
/// from. Linux keeps the running inode alive after package removal, but marks
/// `/proc/self/exe` as deleted; an upgrade instead leaves a new file there.
pub fn installed_program_exists() -> bool {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_link("/proc/self/exe")
            .map(|exe| installed_path_exists(&exe))
            .unwrap_or(true)
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

#[cfg(any(target_os = "linux", test))]
fn installed_path_exists(exe: &std::path::Path) -> bool {
    let Some(path) = exe.to_str().and_then(|s| s.strip_suffix(" (deleted)")) else {
        return true;
    };
    std::path::Path::new(path).exists()
}

/// Reports `source`'s state to the daemon, through `ask`, until one of them
/// fails. `say` gets a line whenever the daemon's answer changes (a refusal
/// while someone else has the desk, say), not on every repeat.
///
/// It also returns when the daemon no longer counts `threshold`, which is
/// what `source` watches for, as idle.
pub fn report(
    source: &mut dyn IdleSource,
    threshold: Duration,
    ask: &mut dyn FnMut(&Request) -> std::io::Result<Response>,
    say: &mut dyn FnMut(&str),
) -> Ended {
    let mut idle = false;
    let mut last_answer: Option<Option<String>> = None;
    loop {
        let response = match ask(&Request::Idle { idle }) {
            Ok(response) => response,
            Err(e) => return Ended::Daemon(e),
        };
        if response
            .idle_seconds
            .is_some_and(|seconds| Duration::from_secs(seconds) != threshold)
        {
            return Ended::Threshold;
        }
        let answer = if response.ok { None } else { response.error };
        if last_answer.as_ref() != Some(&answer) {
            match &answer {
                Some(refusal) => say(&format!("the daemon is not taking idle reports: {refusal}")),
                None if last_answer.is_some() => say("the daemon is taking idle reports again"),
                None => {}
            }
            last_answer = Some(answer);
        }
        idle = match source.wait(IDLE_REPEAT) {
            Ok(idle) => idle,
            Err(e) => return Ended::Source(e),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::Result;

    /// Reports each of `states` in turn, then fails.
    struct Script(Vec<bool>);

    impl IdleSource for Script {
        fn wait(&mut self, _: Duration) -> Result<bool> {
            if self.0.is_empty() {
                return Err(BackendError::new("the compositor went away"));
            }
            Ok(self.0.remove(0))
        }

        fn name(&self) -> &'static str {
            "script"
        }
    }

    #[test]
    fn it_starts_over_when_another_length_of_time_counts_as_idle() {
        let mut answers = vec![600, 600, 1800];
        let ended = report(
            &mut Script(vec![false, true, true, true]),
            Duration::from_secs(600),
            &mut |_| {
                Ok(Response {
                    idle_seconds: Some(answers.remove(0)),
                    ..Response::ok()
                })
            },
            &mut |_| (),
        );
        assert!(matches!(ended, Ended::Threshold));
        assert!(answers.is_empty());
    }

    #[test]
    fn it_starts_as_in_use_then_reports_and_repeats_each_state() {
        let mut sent = Vec::new();
        let ended = report(
            &mut Script(vec![false, true, true, false]),
            Duration::from_secs(600),
            &mut |request| {
                sent.push(request.clone());
                Ok(Response::ok())
            },
            &mut |line| panic!("nothing to say, but said: {line}"),
        );
        assert!(matches!(ended, Ended::Source(_)));
        let idle: Vec<bool> = sent
            .iter()
            .map(|request| match request {
                Request::Idle { idle } => *idle,
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(idle, [false, false, true, true, false]);
    }

    #[test]
    fn a_refusal_is_said_once_and_does_not_stop_the_reports() {
        let mut answers = vec![
            Response::error("someone else has the desk"),
            Response::error("someone else has the desk"),
            Response::ok(),
        ]
        .into_iter();
        let mut said = Vec::new();
        report(
            &mut Script(vec![true, true]),
            Duration::from_secs(600),
            &mut |_| Ok(answers.next().unwrap()),
            &mut |line| said.push(line.to_string()),
        );
        assert_eq!(
            said,
            [
                "the daemon is not taking idle reports: someone else has the desk",
                "the daemon is taking idle reports again"
            ]
        );
    }

    #[test]
    fn it_ends_when_the_daemon_goes_away() {
        let ended = report(
            &mut Script(vec![true]),
            Duration::from_secs(600),
            &mut |_| Err(std::io::ErrorKind::BrokenPipe.into()),
            &mut |_| (),
        );
        assert!(matches!(ended, Ended::Daemon(_)));
    }

    #[test]
    fn hello_brings_the_threshold_and_the_daemons_version() {
        let hello = hello(&mut |request| {
            assert_eq!(*request, Request::Hello);
            Ok(Response {
                idle_seconds: Some(420),
                version: Some("0.2.0".to_string()),
                ..Response::ok()
            })
        })
        .unwrap();
        assert_eq!(hello.threshold, Duration::from_secs(420));
        assert_eq!(hello.daemon_version.as_deref(), Some("0.2.0"));
        assert!(super::hello(&mut |_| Ok(Response::ok())).is_err());
    }

    #[test]
    fn a_daemon_before_the_version_was_sent_still_answers() {
        let hello =
            hello(&mut |_| Ok(serde_json::from_str(r#"{"ok":true,"idle_seconds":600}"#).unwrap()))
                .unwrap();
        assert_eq!(hello.daemon_version, None);
        assert_eq!(upgrade(None, "0.2.0", true, true), Upgrade::Current);
    }

    #[test]
    fn an_agent_left_behind_by_an_upgrade_ends() {
        // The same version, however it got here.
        assert_eq!(
            upgrade(Some("0.2.0"), "0.2.0", true, true),
            Upgrade::Current
        );
        // The program was replaced under it.
        assert_eq!(upgrade(Some("0.2.1"), "0.2.0", false, true), Upgrade::Leave);
        // It reconnected to a daemon that is now another version.
        assert_eq!(upgrade(Some("0.2.1"), "0.2.0", true, false), Upgrade::Leave);
    }

    #[test]
    fn an_agent_just_started_does_not_end_over_a_daemon_of_another_version() {
        // Ending would start this same program again, and again.
        assert_eq!(
            upgrade(Some("0.2.1"), "0.2.0", false, false),
            Upgrade::Differs
        );
    }

    #[test]
    fn a_replaced_program_is_read_from_the_link() {
        use std::path::Path;
        assert!(link_says_deleted(Path::new(
            "/usr/local/bin/desk-gate (deleted)"
        )));
        assert!(!link_says_deleted(Path::new("/usr/bin/desk-gate")));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_uninstalled_program_is_missing_but_a_replaced_one_is_not() {
        use std::path::Path;
        // This test's own program stands for the file an upgrade put there.
        let there = std::env::current_exe().unwrap();
        let gone = there.with_file_name("no-such-program");
        let deleted =
            |path: &Path| std::path::PathBuf::from(format!("{} (deleted)", path.display()));
        assert!(!installed_path_exists(&deleted(&gone)));
        assert!(installed_path_exists(&deleted(&there)));
        assert!(installed_path_exists(&there));
        // If /proc cannot identify the executable, do not mistake uncertainty
        // for an uninstall and stop an otherwise healthy session agent.
        assert!(installed_path_exists(Path::new("")));
    }
}
