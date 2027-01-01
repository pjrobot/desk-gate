//! Why a client can't get to a model: what stands between a gated client and
//! the service behind the gate, looked at from this machine, in the order a
//! request meets it. It explains and changes nothing.
//!
//! It runs in whoever asks (the command line, the tray app), not in the
//! daemon: none of it needs privileges, and the daemon makes no requests to
//! the services it guards.

use std::io::{Read as _, Write as _};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::clock::{self, LocalTime};
use crate::platform::{self, Connection};
use crate::protocol::{Client, Refusals, Settings, Status};
use crate::{clients, config, services};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Fine,
    /// Worth knowing, and not wrong in itself.
    Note,
    /// This keeps a client from its answer.
    Problem,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    /// Absent for what is true of the gate as a whole.
    pub port: Option<u16>,
    pub outcome: Outcome,
    pub says: String,
    /// What to do about it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub advice: Option<String>,
}

impl Finding {
    fn new(port: Option<u16>, outcome: Outcome, says: impl Into<String>) -> Self {
        Self {
            port,
            outcome,
            says: says.into(),
            advice: None,
        }
    }

    fn advise(mut self, advice: impl Into<String>) -> Self {
        self.advice = Some(advice.into());
        self
    }
}

/// What came of asking a service for a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// The status and as much of the body as was asked for.
    Http(u16, String),
    /// It took the connection, and ended it or spoke something else.
    NotHttp,
    /// It took the connection, and said nothing in time.
    Silent,
    /// There was no connection, in the system's words.
    Refused(String),
}

/// Everything there is to say about the gate and the ports behind it. Each
/// port's findings end at its first problem. `refusals` is `None` where the
/// daemon doesn't count them.
pub fn run(
    status: &Status,
    settings: &Settings,
    refusals: Option<&Refusals>,
    time: &dyn LocalTime,
) -> Vec<Finding> {
    let mut findings = vec![gate(status, settings)];
    let listeners = match platform::listeners() {
        Ok(listeners) => listeners,
        Err(e) => {
            findings.push(Finding::new(None, Outcome::Problem, e.to_string()));
            return findings;
        }
    };
    let connections = platform::open_connections().unwrap_or_default();
    #[cfg(target_os = "linux")]
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    #[cfg(not(target_os = "linux"))]
    let passwd = String::new();
    let now = clock::now();
    // A service that doesn't answer takes a while to give up on, so they are
    // asked side by side.
    std::thread::scope(|scope| {
        let ports: Vec<_> = settings
            .ports
            .iter()
            .filter_map(|port| port.parse().ok())
            .map(|port| {
                let (listeners, connections, passwd) = (&listeners, &connections, &passwd);
                let refused = refusals.map(|all| Refused {
                    since: moment(all.since, now, time),
                    clients: refused(all, passwd, settings, port, now, time),
                });
                scope.spawn(move || {
                    let seen = Seen {
                        listeners: listeners
                            .iter()
                            .filter(|l| l.port() == port)
                            .copied()
                            .collect(),
                        connected: connected(connections, passwd, settings, port),
                        shut: status.verdict != "allowed",
                        refused,
                    };
                    behind(port, &seen, settings, &ask)
                })
            })
            .collect();
        for port in ports {
            findings.extend(port.join().unwrap_or_default());
        }
    });
    findings
}

fn gate(status: &Status, settings: &Settings) -> Finding {
    if !gates_machines(settings) && !gates_accounts(settings) {
        return Finding::new(
            None,
            Outcome::Note,
            "Nobody is gated, so the gate stops no one.",
        );
    }
    if status.verdict == "allowed" {
        Finding::new(
            None,
            Outcome::Fine,
            format!("The gate is open: {}.", status.reason),
        )
    } else {
        Finding::new(
            None,
            Outcome::Note,
            format!(
                "The gate is shut: {}. Gated clients are refused until it opens.",
                status.reason
            ),
        )
    }
}

fn gates_machines(settings: &Settings) -> bool {
    !settings.sources.is_empty()
}

fn gates_accounts(settings: &Settings) -> bool {
    settings.gates_users && !settings.users.is_empty()
}

/// The gated clients with a connection open to `port`, as the settings name
/// and label them.
fn connected(
    connections: &[Connection],
    passwd: &str,
    settings: &Settings,
    port: u16,
) -> Vec<String> {
    let machines = clients::machines(connections, &[], &[port])
        .into_iter()
        .map(|machine| machine.address.to_string())
        .filter(|address| settings.sources.contains(address));
    let accounts = clients::accounts(passwd, connections, &[port], 0)
        .into_iter()
        .filter(|account| account.connected)
        .map(|account| account.name)
        .filter(|name| settings.users.contains(name));
    machines
        .chain(accounts)
        .map(|client| settings.called(&client))
        .collect()
}

/// Whom the gate refused at `port`, how often and when, a line for each.
fn refused(
    refusals: &Refusals,
    passwd: &str,
    settings: &Settings,
    port: u16,
    now: u64,
    time: &dyn LocalTime,
) -> Vec<String> {
    refusals
        .refused
        .iter()
        .filter(|refused| refused.port == port)
        .map(|refused| {
            let client = match refused.client {
                Client::Address(address) => address.to_string(),
                // As the settings name it.
                Client::Uid(uid) => settings
                    .users
                    .iter()
                    .find(|user| {
                        config::resolve_uids(std::slice::from_ref(user), passwd).contains(&uid)
                    })
                    .cloned()
                    .unwrap_or_else(|| format!("uid {uid}")),
            };
            let client = settings.called(&client);
            let last = moment(refused.last, now, time);
            match refused.times {
                1 => format!("{client} was refused once, at {last}."),
                times => format!("{client} was refused {times} times, last at {last}."),
            }
        })
        .collect()
}

/// A time in the last day: `18:08`, or `Mon 18:08` if it was not today.
fn moment(at: u64, now: u64, time: &dyn LocalTime) -> String {
    let (hhmm, day) = (time.hhmm(at), time.day_hhmm(at));
    let weekday = |text: &str| text.split(' ').next().map(str::to_string);
    if weekday(&day) == weekday(&time.day_hhmm(now)) {
        hhmm
    } else {
        day
    }
}

/// Whom the gate refused at one port.
struct Refused {
    /// Since when it has counted.
    since: String,
    clients: Vec<String>,
}

/// What this machine shows of one port.
struct Seen {
    listeners: Vec<SocketAddr>,
    connected: Vec<String>,
    shut: bool,
    /// Absent where refusals aren't counted.
    refused: Option<Refused>,
}

fn behind(
    port: u16,
    seen: &Seen,
    settings: &Settings,
    ask: &dyn Fn(SocketAddr, &str, usize) -> Answer,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    let finding = |outcome, says: String| Finding::new(Some(port), outcome, says);

    // The gate comes before the service, so this is true whatever is behind.
    if let Some(refused) = &seen.refused {
        for says in &refused.clients {
            findings.push(finding(Outcome::Note, says.clone()));
        }
    }

    let Some(&first) = seen.listeners.first() else {
        findings.push(
            finding(Outcome::Problem, "Nothing is listening on it.".to_string())
                .advise("Start the service, or gate the port it really uses."),
        );
        return findings;
    };

    let reach = reachable(port, &seen.listeners, settings);
    let stuck = reach.outcome == Outcome::Problem;
    findings.push(reach);
    if stuck {
        return findings;
    }

    if !seen.connected.is_empty() {
        findings.push(finding(
            Outcome::Fine,
            format!("Connected now: {}.", seen.connected.join(", ")),
        ));
    } else if gates_machines(settings) || gates_accounts(settings) {
        let none = |says: &str| finding(Outcome::Note, says.to_string());
        let look = "check the address it uses, any other firewall here, and the network.";
        findings.push(match &seen.refused {
            // They do get this far.
            Some(refused) if !refused.clients.is_empty() => {
                none("No gated client is connected to it now.")
            }
            Some(refused) if seen.shut => none(&format!(
                "No gated client is connected to it now, and none has been refused since {}.",
                refused.since
            ))
            .advise(format!(
                "If one has tried since then, it didn't get this far: {look}"
            )),
            None if seen.shut => none("No gated client is connected to it now."),
            _ => none("No gated client is connected to it now.")
                .advise(format!("If one is trying, it doesn't get this far: {look}")),
        });
    }

    let at = SocketAddr::new(
        match first.ip() {
            IpAddr::V4(ip) if ip.is_unspecified() => Ipv4Addr::LOCALHOST.into(),
            IpAddr::V6(ip) if ip.is_unspecified() => Ipv6Addr::LOCALHOST.into(),
            ip => ip,
        },
        port,
    );
    match ask(at, "/", 4096) {
        Answer::Http(code, body) => {
            findings.push(if code >= 500 {
                finding(
                    Outcome::Problem,
                    format!("It answers with an error ({code})."),
                )
                .advise("Its own log should say why.")
            } else {
                finding(Outcome::Fine, "It answers requests.".to_string())
            });
            if code < 500 && body.contains("Ollama is running") {
                findings.extend(where_models_run(port, &ask(at, "/api/ps", 1 << 20)));
            }
        }
        Answer::NotHttp => findings.push(finding(
            Outcome::Note,
            "It takes connections, but doesn't speak plain HTTP, so there is no more to ask it. \
             A service with TLS does this."
                .to_string(),
        )),
        Answer::Silent => findings.push(
            finding(
                Outcome::Problem,
                "It takes connections and doesn't answer.".to_string(),
            )
            .advise("It may be busy or stuck. Its own log should say."),
        ),
        Answer::Refused(error) => findings.push(finding(
            Outcome::Problem,
            format!("It can't be reached from this machine: {error}."),
        )),
    }
    findings
}

/// Whether what listens on `port` is open to the clients there are.
fn reachable(port: u16, listeners: &[SocketAddr], settings: &Settings) -> Finding {
    let finding = |outcome, says: String| Finding::new(Some(port), outcome, says);
    if listeners.iter().all(|l| l.ip().is_loopback()) {
        if !gates_machines(settings) {
            return finding(
                Outcome::Fine,
                "Something is listening, for programs on this machine only.".to_string(),
            );
        }
        let how = services::how_to_open(port).map_or_else(
            || "Set it to listen on 0.0.0.0, or on this machine's own address.".to_string(),
            |(service, how)| format!("If it is {service}: {how}"),
        );
        return finding(
            Outcome::Problem,
            "It listens for programs on this machine only, so no other machine can reach it."
                .to_string(),
        )
        .advise(format!(
            "{how} Everyone on your network can use it then: desk-gate stops only the clients \
             you list."
        ));
    }
    if listeners.iter().any(|l| l.ip().is_unspecified()) {
        return finding(
            Outcome::Fine,
            "Something is listening, and open to other machines.".to_string(),
        );
    }
    let mut at: Vec<String> = listeners
        .iter()
        .filter(|l| !l.ip().is_loopback())
        .map(|l| l.ip().to_string())
        .collect();
    at.dedup();
    finding(
        Outcome::Fine,
        format!(
            "Something is listening, for other machines at {} only.",
            at.join(" and ")
        ),
    )
}

/// Ollama's answer to which models are loaded, as far as it is needed.
#[derive(Deserialize)]
struct Loaded {
    #[serde(default)]
    models: Vec<Model>,
}

#[derive(Deserialize)]
struct Model {
    name: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    size_vram: u64,
}

fn where_models_run(port: u16, answer: &Answer) -> Vec<Finding> {
    let finding = |outcome, says: String| Finding::new(Some(port), outcome, says);
    let loaded = match answer {
        Answer::Http(200, body) => serde_json::from_str::<Loaded>(body).ok(),
        _ => None,
    };
    let Some(loaded) = loaded else {
        return vec![finding(
            Outcome::Note,
            "Ollama didn't say which models are loaded.".to_string(),
        )];
    };
    if loaded.models.is_empty() {
        return vec![finding(
            Outcome::Note,
            "Ollama has no model loaded now, so there is no telling whether one fits on the GPU."
                .to_string(),
        )];
    }
    loaded
        .models
        .iter()
        .map(|model| {
            let name = &model.name;
            if model.size > 0 && model.size_vram >= model.size {
                return finding(Outcome::Fine, format!("{name} is on the GPU."));
            }
            let says = if model.size_vram == 0 {
                format!("{name} runs on the CPU, not the GPU.")
            } else {
                let share = u128::from(model.size_vram) * 100 / u128::from(model.size.max(1));
                format!("{name} is {share}% on the GPU, and the rest runs on the CPU.")
            };
            finding(Outcome::Note, says).advise(
                "Answers are slow that way. A smaller model or context may fit, or something \
                 else is using the GPU's memory.",
            )
        })
        .collect()
}

/// How long a service gets to answer.
const PATIENCE: Duration = Duration::from_secs(3);

/// Asks for `path` and reads up to `limit` bytes of the answer. It is a GET
/// without side effects, in HTTP/1.0 so that the answer is not in chunks and
/// ends with the connection.
fn ask(at: SocketAddr, path: &str, limit: usize) -> Answer {
    let deadline = Instant::now() + PATIENCE;
    let mut stream = match TcpStream::connect_timeout(&at, PATIENCE) {
        Ok(stream) => stream,
        Err(e) => return Answer::Refused(e.to_string()),
    };
    let request = format!(
        "GET {path} HTTP/1.0\r\nHost: {at}\r\nUser-Agent: desk-gate/{}\r\nConnection: close\r\n\r\n",
        crate::VERSION
    );
    let _ = stream.set_write_timeout(Some(PATIENCE));
    if stream.write_all(request.as_bytes()).is_err() {
        return Answer::NotHttp;
    }
    let (answer, late) = read_until(deadline, limit, |buffer, left| {
        stream.set_read_timeout(Some(left))?;
        stream.read(buffer)
    });
    if answer.is_empty() && late {
        return Answer::Silent;
    }
    http(&answer).unwrap_or(Answer::NotHttp)
}

/// Reads up to `limit` bytes, and says whether the time ran out first.
fn read_until(
    deadline: Instant,
    limit: usize,
    mut read: impl FnMut(&mut [u8], Duration) -> std::io::Result<usize>,
) -> (Vec<u8>, bool) {
    use std::io::ErrorKind::{Interrupted, TimedOut, WouldBlock};
    let mut answer = Vec::new();
    let mut buffer = [0; 4096];
    while answer.len() < limit {
        let left = deadline.saturating_duration_since(Instant::now());
        // A timeout of zero is refused, and would mean none.
        if left.is_zero() {
            return (answer, true);
        }
        match read(&mut buffer, left) {
            Ok(0) => break,
            Ok(read) => answer.extend_from_slice(&buffer[..read]),
            // A signal, which says nothing about the service.
            Err(e) if e.kind() == Interrupted => {}
            Err(e) => return (answer, matches!(e.kind(), WouldBlock | TimedOut)),
        }
    }
    (answer, false)
}

/// The status and body of an HTTP answer.
fn http(answer: &[u8]) -> Option<Answer> {
    let text = String::from_utf8_lossy(answer);
    let code = text
        .strip_prefix("HTTP/1.")?
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()?;
    let body = text.split_once("\r\n\r\n").map_or("", |(_, body)| body);
    Some(Answer::Http(code, body.to_string()))
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;
    use crate::clock::Utc;
    use crate::protocol::{self, Value};

    fn settings(sources: &[&str], users: &[&str]) -> Settings {
        let own = |list: &[&str]| list.iter().map(ToString::to_string).collect();
        let value = Value {
            value: 1,
            default: 1,
        };
        Settings {
            file: String::new(),
            sources: own(sources),
            users: own(users),
            gates_users: true,
            ports: own(&["11434"]),
            labels: None,
            idle_minutes: value,
            drain_seconds: value,
            min_mem_available_mib: value,
            gpu_reset_cooldown_minutes: value,
        }
    }

    fn seen(listeners: &[&str], connected: &[&str], shut: bool) -> Seen {
        Seen {
            listeners: listeners.iter().map(|l| l.parse().unwrap()).collect(),
            connected: connected.iter().map(ToString::to_string).collect(),
            shut,
            refused: None,
        }
    }

    /// Each finding as its outcome's first letter and what it says.
    fn said(findings: &[Finding]) -> Vec<String> {
        findings
            .iter()
            .map(|f| format!("{:?} {}", f.outcome, f.says))
            .collect()
    }

    fn never(_: SocketAddr, path: &str, _: usize) -> Answer {
        panic!("asked for {path}")
    }

    fn page(body: &str) -> Answer {
        Answer::Http(200, body.to_string())
    }

    #[test]
    fn it_stops_at_a_port_nothing_listens_on() {
        let machines = settings(&["192.0.2.10"], &[]);
        let found = behind(11434, &seen(&[], &[], false), &machines, &never);
        assert_eq!(said(&found), ["Problem Nothing is listening on it."]);
    }

    #[test]
    fn a_service_for_this_machine_only_is_a_problem_when_machines_are_gated() {
        let loopback = seen(&["127.0.0.1:11434", "[::1]:11434"], &[], true);
        let machines = settings(&["192.0.2.10"], &[]);
        let found = behind(11434, &loopback, &machines, &never);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].outcome, Outcome::Problem);
        let advice = found[0].advice.as_deref().unwrap();
        assert!(advice.contains("OLLAMA_HOST=0.0.0.0:11434"), "{advice}");
        assert!(advice.contains("Everyone on your network"), "{advice}");
        // Ports that several services share get no one service's advice.
        let found = behind(8080, &loopback, &machines, &never);
        assert!(found[0].advice.as_deref().unwrap().starts_with("Set it to"));
        // Where only accounts here are gated it is as it should be.
        let accounts = settings(&[], &["ci-runner"]);
        let found = behind(11434, &loopback, &accounts, &|_, _, _| page("hello"));
        assert_eq!(
            said(&found),
            [
                "Fine Something is listening, for programs on this machine only.",
                "Note No gated client is connected to it now.",
                "Fine It answers requests.",
            ]
        );
    }

    #[test]
    fn a_service_is_asked_where_it_listens() {
        let machines = settings(&["192.0.2.10"], &[]);
        for (listens, asked) in [
            ("0.0.0.0:11434", "127.0.0.1:11434"),
            ("[::]:11434", "[::1]:11434"),
            ("192.0.2.1:11434", "192.0.2.1:11434"),
        ] {
            let found = behind(
                11434,
                &seen(&[listens], &["192.0.2.10"], false),
                &machines,
                &|at, _, _| {
                    assert_eq!(at.to_string(), asked);
                    page("hello")
                },
            );
            assert_eq!(found.len(), 3, "{found:?}");
            assert_eq!(found[1].says, "Connected now: 192.0.2.10.");
        }
    }

    #[test]
    fn an_absent_client_is_worth_looking_into_only_with_the_gate_open() {
        let machines = settings(&["192.0.2.10"], &[]);
        for (shut, advised) in [(true, false), (false, true)] {
            let seen = seen(&["0.0.0.0:11434"], &[], shut);
            let found = behind(11434, &seen, &machines, &|_, _, _| page("hello"));
            assert_eq!(found[1].outcome, Outcome::Note);
            assert_eq!(found[1].advice.is_some(), advised);
        }
    }

    #[test]
    fn a_refused_client_has_arrived_and_one_that_was_not_may_never_have() {
        let machines = settings(&["192.0.2.10"], &[]);
        let look = |shut, listeners: &[&str], clients: &[&str]| {
            let seen = Seen {
                refused: Some(Refused {
                    since: "18:00".to_string(),
                    clients: clients.iter().map(ToString::to_string).collect(),
                }),
                ..seen(listeners, &[], shut)
            };
            behind(11434, &seen, &machines, &|_, _, _| page("hello"))
        };
        let open = ["0.0.0.0:11434"];
        for shut in [true, false] {
            let found = look(shut, &open, &["It was refused once, at 18:08."]);
            assert_eq!(found[0].says, "It was refused once, at 18:08.");
            assert_eq!(found[2].says, "No gated client is connected to it now.");
            assert_eq!(found[2].advice, None);
        }
        let found = look(true, &open, &[]);
        assert_eq!(
            found[1].says,
            "No gated client is connected to it now, and none has been refused since 18:00."
        );
        assert!(found[1].advice.is_some());
        // An open gate refuses nobody, so that says nothing.
        let found = look(false, &open, &[]);
        assert_eq!(found[1].says, "No gated client is connected to it now.");
        assert!(found[1].advice.is_some());
        // It is said even where nothing is listening.
        let found = look(true, &[], &["It was refused once, at 18:08."]);
        assert_eq!(found.len(), 2);
    }

    #[test]
    fn a_refusal_is_worded_with_its_client_count_and_time() {
        const NOW: u64 = 1_797_844_320; // Mon 09:12 UTC
        let refused_one = |client, port, times, last| protocol::Refused {
            client,
            port,
            times,
            last,
        };
        let refusals = Refusals {
            since: NOW - 60,
            refused: vec![
                refused_one(
                    Client::Address("192.0.2.10".parse().unwrap()),
                    11434,
                    3,
                    NOW - 240,
                ),
                refused_one(Client::Uid(969), 11434, 1, NOW - 36_000),
                refused_one(Client::Uid(5), 11434, 2, NOW),
                refused_one(Client::Uid(969), 8188, 9, NOW),
            ],
        };
        assert_eq!(
            refused(
                &refusals,
                "ci-runner:x:969:969::/:/usr/bin/nologin\n",
                &settings(&["192.0.2.10"], &["ci-runner"]),
                11434,
                NOW,
                &Utc
            ),
            [
                "192.0.2.10 was refused 3 times, last at 09:08.",
                "ci-runner was refused once, at Sun 23:12.",
                "uid 5 was refused 2 times, last at 09:12.",
            ]
        );
    }

    #[test]
    fn a_service_that_does_not_answer_well_is_told_apart() {
        let machines = settings(&["192.0.2.10"], &[]);
        for (answer, outcome) in [
            (Answer::Http(401, String::new()), Outcome::Fine),
            (Answer::Http(503, String::new()), Outcome::Problem),
            (Answer::NotHttp, Outcome::Note),
            (Answer::Silent, Outcome::Problem),
            (Answer::Refused("no".to_string()), Outcome::Problem),
        ] {
            let seen = seen(&["0.0.0.0:11434"], &[], false);
            let found = behind(11434, &seen, &machines, &|_, _, _| answer.clone());
            assert_eq!(found.last().unwrap().outcome, outcome, "{answer:?}");
        }
    }

    #[test]
    fn ollama_is_asked_where_its_models_run() {
        let models = r#"{"models":[
            {"name":"small","size":100,"size_vram":100,"other":1},
            {"name":"big","size":200,"size_vram":124},
            {"name":"slow","size":100,"size_vram":0}]}"#;
        let ask = |body: &'static str| {
            move |_: SocketAddr, path: &str, _: usize| match path {
                "/" => page("Ollama is running"),
                "/api/ps" => page(body),
                other => panic!("{other}"),
            }
        };
        let machines = settings(&["192.0.2.10"], &[]);
        let seen = seen(&["0.0.0.0:11434"], &["192.0.2.10"], false);
        let found = behind(11434, &seen, &machines, &ask(models));
        assert_eq!(
            said(&found)[3..],
            [
                "Fine small is on the GPU.",
                "Note big is 62% on the GPU, and the rest runs on the CPU.",
                "Note slow runs on the CPU, not the GPU.",
            ]
        );
        for body in [r#"{"models":[]}"#, "nonsense"] {
            let found = behind(11434, &seen, &machines, &ask(body));
            assert_eq!(found.last().unwrap().outcome, Outcome::Note);
        }
    }

    #[test]
    fn only_gated_clients_of_that_port_are_named() {
        let connection = |local: &str, remote: &str, uid| Connection {
            local: local.parse().unwrap(),
            remote: remote.parse().unwrap(),
            uid: Some(uid),
        };
        let connections = [
            connection("192.0.2.1:11434", "192.0.2.10:50000", 5),
            connection("192.0.2.1:11434", "192.0.2.11:50000", 5),
            connection("192.0.2.1:8188", "192.0.2.12:50000", 5),
            connection("127.0.0.1:50000", "127.0.0.1:11434", 969),
        ];
        let settings = settings(&["192.0.2.10", "192.0.2.12"], &["ci-runner"]);
        let passwd = "ci-runner:x:969:969::/:/usr/bin/nologin\n";
        assert_eq!(
            connected(&connections, passwd, &settings, 11434),
            ["192.0.2.10", "ci-runner"]
        );
        let labels = [("192.0.2.10".to_string(), "NAS".to_string())];
        let settings = Settings {
            labels: Some(labels.into()),
            ..settings
        };
        assert_eq!(
            connected(&connections, passwd, &settings, 11434),
            ["NAS (192.0.2.10)", "ci-runner"]
        );
    }

    /// The answer to a request of a listener that does `serve`.
    fn asked(serve: fn(TcpStream)) -> Answer {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = listener.local_addr().unwrap();
        std::thread::spawn(move || serve(listener.accept().unwrap().0));
        ask(at, "/", 4096)
    }

    #[test]
    fn a_signal_does_not_end_an_answer() {
        use std::io::{Error, ErrorKind};
        let soon = || Instant::now() + PATIENCE;
        let mut reads = vec![
            Ok(0),
            Ok(3),
            Err(Error::from(ErrorKind::Interrupted)),
            Ok(2),
            Err(Error::from(ErrorKind::Interrupted)),
        ];
        let read = read_until(soon(), 4096, |_, _| reads.pop().unwrap());
        assert_eq!(read, (vec![0; 5], false));
        for (kind, late) in [
            (ErrorKind::WouldBlock, true),
            (ErrorKind::TimedOut, true),
            (ErrorKind::ConnectionReset, false),
        ] {
            let read = read_until(soon(), 4096, |_, _| Err(Error::from(kind)));
            assert_eq!(read, (Vec::new(), late));
        }
        // Interrupted without end, it still gives up in time.
        let read = read_until(Instant::now() + Duration::from_millis(20), 4096, |_, _| {
            Err(Error::from(ErrorKind::Interrupted))
        });
        assert_eq!(read, (Vec::new(), true));
    }

    #[test]
    fn real_answers_are_read() {
        assert_eq!(
            asked(|mut stream| {
                let _ = stream.read(&mut [0; 1024]);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nServer: x\r\n\r\nhello");
            }),
            page("hello")
        );
        assert_eq!(
            asked(|mut stream| {
                let _ = stream.read(&mut [0; 1024]);
                let _ = stream.write_all(b"\x15\x03\x01\x00\x02\x02\x46");
            }),
            Answer::NotHttp
        );
        assert_eq!(
            asked(|stream| {
                std::thread::sleep(PATIENCE * 2);
                drop(stream);
            }),
            Answer::Silent
        );
        let gone = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        assert!(matches!(ask(gone, "/", 4096), Answer::Refused(_)));
    }
}
