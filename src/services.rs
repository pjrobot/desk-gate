//! The model servers and other GPU services desk-gate knows by their usual
//! port, to offer a port for gating instead of asking for a number.
//!
//! It is a guess from the port alone: nothing here looks at which program is
//! listening. Several of these ports are shared with unrelated servers, so a
//! port is only ever offered, and the person says whether to gate it.

use std::collections::BTreeSet;

use serde::Serialize;

/// Each service and the port it listens on unless told otherwise, from its
/// own source or documentation.
const KNOWN: &[(u16, &str)] = &[
    (1234, "LM Studio"),
    (5000, "TabbyAPI"),
    (5001, "KoboldCpp"),
    (8000, "vLLM"),
    (8080, "llama-swap"),
    (8080, "LocalAI"),
    // What its Docker examples publish; the program itself uses 9931.
    (8080, "llama.cpp"),
    (8188, "ComfyUI"),
    (8443, "llama-swap"),
    (9931, "llama.cpp"),
    (11434, "Ollama"),
    (30000, "SGLang"),
];

/// A port something is listening on here, and what usually does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Candidate {
    pub port: u16,
    /// The services whose usual port it is; never empty.
    pub services: Vec<&'static str>,
}

/// The known services' ports among those being listened on, lowest first.
pub fn candidates(listening: &BTreeSet<u16>) -> Vec<Candidate> {
    listening
        .iter()
        .filter_map(|&port| {
            let services: Vec<_> = KNOWN
                .iter()
                .filter(|(known, _)| *known == port)
                .map(|(_, name)| *name)
                .collect();
            (!services.is_empty()).then_some(Candidate { port, services })
        })
        .collect()
}

/// The one service whose usual port this is, and how it is set to listen for
/// other machines, from its own documentation. A port that several share says
/// too little.
pub fn how_to_open(port: u16) -> Option<(&'static str, &'static str)> {
    let how = match port {
        5000 => "set host to 0.0.0.0 in its config.yml.",
        8188 => "start it with --listen 0.0.0.0.",
        9931 | 30000 => "start it with --host 0.0.0.0.",
        11434 => "set OLLAMA_HOST=0.0.0.0:11434 for it, and restart it.",
        _ => return None,
    };
    let (_, service) = KNOWN.iter().find(|(known, _)| *known == port)?;
    Some((service, how))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_known_port_with_something_listening_is_a_candidate() {
        assert_eq!(candidates(&BTreeSet::new()), []);
        assert_eq!(
            candidates(&BTreeSet::from([22, 11434, 631])),
            [Candidate {
                port: 11434,
                services: vec!["Ollama"]
            }]
        );
    }

    #[test]
    fn advice_names_the_service_it_is_for() {
        for (port, service) in [
            (5000, "TabbyAPI"),
            (8188, "ComfyUI"),
            (9931, "llama.cpp"),
            (11434, "Ollama"),
            (30000, "SGLang"),
        ] {
            assert_eq!(how_to_open(port).unwrap().0, service);
        }
        assert_eq!(how_to_open(8080), None);
    }

    #[test]
    fn a_shared_port_names_every_service_that_uses_it() {
        assert_eq!(
            candidates(&BTreeSet::from([8188, 8080])),
            [
                Candidate {
                    port: 8080,
                    services: vec!["llama-swap", "LocalAI", "llama.cpp"]
                },
                Candidate {
                    port: 8188,
                    services: vec!["ComfyUI"]
                },
            ]
        );
    }
}
