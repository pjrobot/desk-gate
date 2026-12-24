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
}

/// Asks the daemon how long without input counts as idle.
pub fn idle_threshold(
    ask: &mut dyn FnMut(&Request) -> std::io::Result<Response>,
) -> std::io::Result<Duration> {
    let response = ask(&Request::Hello)?;
    response
        .idle_seconds
        .map(Duration::from_secs)
        .ok_or_else(|| std::io::Error::other("the daemon did not say what counts as idle"))
}

/// Reports `source`'s state to the daemon, through `ask`, until one of them
/// fails. `say` gets a line whenever the daemon's answer changes (a refusal
/// while someone else has the desk, say), not on every repeat.
pub fn report(
    source: &mut dyn IdleSource,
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
    fn it_starts_as_in_use_then_reports_and_repeats_each_state() {
        let mut sent = Vec::new();
        let ended = report(
            &mut Script(vec![false, true, true, false]),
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
            &mut |_| Err(std::io::ErrorKind::BrokenPipe.into()),
            &mut |_| (),
        );
        assert!(matches!(ended, Ended::Daemon(_)));
    }

    #[test]
    fn the_threshold_comes_from_the_daemon() {
        let threshold = idle_threshold(&mut |request| {
            assert_eq!(*request, Request::Hello);
            Ok(Response {
                idle_seconds: Some(420),
                ..Response::ok()
            })
        })
        .unwrap();
        assert_eq!(threshold, Duration::from_secs(420));
        assert!(idle_threshold(&mut |_| Ok(Response::ok())).is_err());
    }
}
