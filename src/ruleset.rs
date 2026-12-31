//! The nftables rulesets, as the text `nft -f -` reads.
//!
//! Text, not `nft -j`: the text syntax is the one nftables documents and
//! every build of `nft` accepts (JSON needs a build with libjansson), it is
//! what an operator sees in `nft list table inet desk_gate`. One thing is read
//! back from that listing: who was refused ([`refused`]).
//!
//! The table is desk-gate's own, `inet desk_gate`, hooked before a distro
//! firewall (priority `filter - 5`). Two sets carry the state, and both only
//! ever hold one element, `tcp`, with a timeout:
//!
//! - `open` holds it while the gate is open. Without it, new connections from
//!   the gated clients are refused.
//! - `drain` holds it while established connections are still tolerated:
//!   whenever the gate is open, and for the drain time after it shuts.
//!   Without it, the gated clients' established connections are reset.
//!
//! A port that Docker or Podman publishes for a container is redirected before
//! any of these chains see it: from another machine the packets are forwarded,
//! and never reach `input`; from this one they pass `output` with the
//! container's port on them. So redirected connections (`ct status dnat`) are
//! matched by the port the client asked for, in `forward` and in `output`.
//! What this machine only routes is not redirected, and is left alone.
//!
//! Each rule that refuses has one before it that only counts, in the sets
//! `refused4`, `refused6` and `refused_uids`: an element for each client and
//! port, with a counter, that expires a day after the last refusal. It is a
//! rule of its own because a set that can't take an element ends the rule it
//! is in, and the refusal must not depend on that.
//!
//! `open` and `drain` expire by themselves, so a daemon that dies or hangs, open or
//! mid-drain, leaves the clients first blocked and then cut off, with no
//! further help from it.

use std::fmt::Write as _;
use std::net::{Ipv4Addr, Ipv6Addr};

use crate::protocol::Client;

pub const TABLE: &str = "inet desk_gate";

/// How long a refusal is remembered, in seconds.
pub const REMEMBERED: u64 = 86_400;

/// Who is gated, and on which ports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gate {
    pub ports: Vec<u16>,
    pub v4: Vec<Ipv4Addr>,
    pub v6: Vec<Ipv6Addr>,
    pub uids: Vec<u32>,
    /// Seconds an allow lasts unless renewed.
    pub open_ttl: u64,
    /// Seconds established connections are left after the gate shuts.
    pub drain_seconds: u64,
}

fn join<T: ToString>(items: &[T]) -> String {
    items
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

fn elements<T: ToString>(items: &[T]) -> String {
    if items.is_empty() {
        String::new()
    } else {
        format!("\n        elements = {{ {} }}", join(items))
    }
}

impl Gate {
    fn port_match(&self) -> String {
        match self.ports.as_slice() {
            [port] => port.to_string(),
            ports => format!("{{ {} }}", join(ports)),
        }
    }

    /// (Re)creates the table whole, with the clients blocked, so a restart
    /// puts back a known state. Established connections get the drain time
    /// from now, as they do after any other block.
    pub fn load(&self) -> String {
        let ports = self.port_match();
        let draining = if self.drain_seconds > 0 {
            format!(
                "\n        elements = {{ tcp timeout {}s }}",
                self.drain_seconds
            )
        } else {
            String::new()
        };
        // Redirected here, by the port the client asked for.
        let redirected = format!("meta l4proto tcp ct status dnat ct original proto-dst {ports}");
        // `tcp flags & rst != rst`: a reset is never answered with a reset,
        // so rejecting one only drops it, and the resets these rules send
        // pass through the other chain on their way.
        let refuse = |matched: String, set: &str, client: &str, port: &str| {
            let new = format!("{matched} meta l4proto != @open ct state new");
            format!(
                "{new} update @{set} {{ {client} . {port} counter }}
        {new} reject with tcp reset"
            )
        };
        let here = "tcp dport";
        let asked = "ct original proto-dst";
        let counted =
            format!("size 65535\n        flags dynamic,timeout\n        timeout {REMEMBERED}s");
        let old = "meta l4proto != @drain tcp flags & rst != rst ct state established reject with tcp reset";
        format!(
            "table {TABLE}
delete table {TABLE}
table {TABLE} {{
    set gated4 {{
        type ipv4_addr{v4}
    }}
    set gated6 {{
        type ipv6_addr{v6}
    }}
    set gated_uids {{
        typeof meta skuid{uids}
    }}
    set open {{
        type inet_proto
        flags timeout
    }}
    set drain {{
        type inet_proto
        flags timeout{draining}
    }}
    set refused4 {{
        type ipv4_addr . inet_service
        {counted}
    }}
    set refused6 {{
        type ipv6_addr . inet_service
        {counted}
    }}
    set refused_uids {{
        typeof meta skuid . tcp dport
        {counted}
    }}
    chain input {{
        type filter hook input priority filter - 5; policy accept;
        {input4}
        {input6}
        tcp dport {ports} ip saddr @gated4 {old}
        tcp dport {ports} ip6 saddr @gated6 {old}
    }}
    chain forward {{
        type filter hook forward priority filter - 5; policy accept;
        {forward4}
        {forward6}
        {redirected} ip saddr @gated4 {old}
        {redirected} ip6 saddr @gated6 {old}
        {redirected} ip daddr @gated4 {old}
        {redirected} ip6 daddr @gated6 {old}
    }}
    chain output {{
        type filter hook output priority filter - 5; policy accept;
        {output}
        tcp dport {ports} meta skuid @gated_uids {old}
        {output_redirected}
        {redirected} meta skuid @gated_uids {old}
        tcp sport {ports} ip daddr @gated4 {old}
        tcp sport {ports} ip6 daddr @gated6 {old}
    }}
}}
",
            v4 = elements(&self.v4),
            v6 = elements(&self.v6),
            uids = elements(&self.uids),
            input4 = refuse(
                format!("tcp dport {ports} ip saddr @gated4"),
                "refused4",
                "ip saddr",
                here
            ),
            input6 = refuse(
                format!("tcp dport {ports} ip6 saddr @gated6"),
                "refused6",
                "ip6 saddr",
                here
            ),
            forward4 = refuse(
                format!("{redirected} ip saddr @gated4"),
                "refused4",
                "ip saddr",
                asked
            ),
            forward6 = refuse(
                format!("{redirected} ip6 saddr @gated6"),
                "refused6",
                "ip6 saddr",
                asked
            ),
            output = refuse(
                format!("tcp dport {ports} meta skuid @gated_uids"),
                "refused_uids",
                "meta skuid",
                here
            ),
            output_redirected = refuse(
                format!("{redirected} meta skuid @gated_uids"),
                "refused_uids",
                "meta skuid",
                asked
            ),
        )
    }

    /// Opens the gate, or keeps it open: both sets get a fresh timeout, in
    /// one transaction. `drain` outlives `open` by the drain time, so that
    /// when the renewals stop the clients are refused first and cut off
    /// later.
    pub fn hold_open(&self) -> String {
        let mut batch = String::new();
        set_flag(&mut batch, "open", self.open_ttl);
        set_flag(
            &mut batch,
            "drain",
            self.open_ttl.saturating_add(self.drain_seconds),
        );
        batch
    }

    /// Shuts the gate, leaving established connections `drain_left` more
    /// seconds; with none left, they are reset from now on.
    pub fn close(&self, drain_left: u64) -> String {
        let mut batch = String::new();
        set_flag(&mut batch, "open", 0);
        set_flag(&mut batch, "drain", drain_left);
        batch
    }
}

/// What the table counted of one client at one port.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Count {
    pub client: Client,
    pub port: u16,
    pub times: u64,
    /// Seconds since the last one, by a clock that stops while the machine
    /// is suspended.
    pub ago: u64,
}

/// The refusals in what `nft -n list table inet desk_gate` prints. An element
/// is `192.0.2.10 . 11434 counter packets 3 bytes 180 expires 86397s`; what
/// doesn't read as one is left out.
pub fn refused(listing: &str) -> Vec<Count> {
    listing
        .split("set refused")
        .skip(1)
        .filter_map(|set| {
            // The set's own block, and in it the elements.
            let set = set.split("chain ").next()?;
            let (_, elements) = set.split_once("elements = {")?;
            Some(elements.split('}').next()?.split(','))
        })
        .flatten()
        .filter_map(count)
        .collect()
}

fn count(element: &str) -> Option<Count> {
    let words: Vec<&str> = element.split_whitespace().collect();
    let after = |name| words.iter().skip_while(|word| **word != name).nth(1);
    let &[client, ".", port, ..] = words.as_slice() else {
        return None;
    };
    let client = match client.parse() {
        Ok(uid) => Client::Uid(uid),
        Err(_) => Client::Address(client.parse().ok()?),
    };
    let left: u64 = after("expires")?.strip_suffix('s')?.parse().ok()?;
    Some(Count {
        client,
        port: port.parse().ok()?,
        times: after("packets")?.parse().ok()?,
        ago: REMEMBERED.saturating_sub(left),
    })
}

/// Empties `set`, and with a timeout puts `tcp` back for that long. Emptying
/// first is what gives an element already there a fresh timeout: `add` alone
/// leaves it as it was.
fn set_flag(batch: &mut String, set: &str, seconds: u64) {
    let _ = writeln!(batch, "flush set {TABLE} {set}");
    if seconds > 0 {
        let _ = writeln!(
            batch,
            "add element {TABLE} {set} {{ tcp timeout {seconds}s }}"
        );
    }
}

#[cfg(test)]
mod tests {
    //! The rendered text. Whether nft accepts the text, and what the rules do to packets,
    //! is checked in a network namespace by `tests/netns/run`.

    use super::*;

    fn gate() -> Gate {
        Gate {
            ports: vec![11434],
            v4: vec!["192.0.2.10".parse().unwrap()],
            v6: Vec::new(),
            uids: Vec::new(),
            open_ttl: 60,
            drain_seconds: 120,
        }
    }

    #[test]
    fn load_gates_users_by_uid() {
        let rules = Gate {
            uids: vec![947],
            ..gate()
        }
        .load();
        assert!(
            rules.contains("typeof meta skuid\n        elements = { 947 }"),
            "{rules}"
        );
        assert!(rules.contains(
            "tcp dport 11434 meta skuid @gated_uids meta l4proto != @open ct state new reject with tcp reset"
        ));
        assert!(rules.contains("type ipv4_addr\n        elements = { 192.0.2.10 }"));
    }

    /// A rule ends where a set can't take an element, so counting in the
    /// rule that refuses would let the client in then.
    #[test]
    fn every_refusal_is_counted_in_a_rule_of_its_own_before_it() {
        let rules = Gate {
            v6: vec!["2001:db8::10".parse().unwrap()],
            uids: vec![947],
            ..gate()
        }
        .load();
        let lines: Vec<&str> = rules.lines().collect();
        let mut refusals = 0;
        for (at, line) in lines.iter().enumerate() {
            let Some(matched) = line.strip_suffix(" ct state new reject with tcp reset") else {
                assert!(
                    !line.contains("update @") || !line.contains("reject"),
                    "{line}"
                );
                continue;
            };
            refusals += 1;
            let counted = lines[at - 1]
                .strip_prefix(matched)
                .and_then(|rest| rest.strip_prefix(" ct state new update @refused"));
            assert!(counted.is_some(), "{line}");
        }
        assert_eq!(refusals, 6);
    }

    #[test]
    fn the_refusals_are_read_from_the_listing() {
        // nft 1.1.6's, which adds the comment; the rest is the same from 1.0.2.
        let listing = "table inet desk_gate {
\tset gated4 {
\t\ttype ipv4_addr
\t\telements = { 192.0.2.10, 192.0.2.11 }
\t}

\tset drain {
\t\ttype inet_proto
\t\tflags timeout
\t\telements = { 6 timeout 120s expires 90s }
\t}

\tset refused4 {
\t\ttype ipv4_addr . inet_service
\t\tsize 65535\t# count 2
\t\tflags dynamic,timeout
\t\ttimeout 86400s
\t\telements = { 192.0.2.10 . 11434 counter packets 3 bytes 180 expires 86397s,
\t\t\t     192.0.2.11 . 8080 counter packets 1 bytes 60 expires 0s }
\t}

\tset refused6 {
\t\ttype ipv6_addr . inet_service
\t\tsize 65535
\t\tflags dynamic,timeout
\t\ttimeout 86400s
\t}

\tset refused_uids {
\t\ttypeof meta skuid . tcp dport
\t\tsize 65535
\t\tflags dynamic,timeout
\t\ttimeout 86400s
\t\telements = { 947 . 11434 counter packets 2 bytes 120 expires 86400s }
\t}

\tchain input {
\t\ttcp dport { 8080, 11434 } ip saddr @gated4 update @refused4 { ip saddr . tcp dport counter }
\t}
}
";
        let count = |client: Client, port, times, ago| Count {
            client,
            port,
            times,
            ago,
        };
        let address = |text: &str| Client::Address(text.parse().unwrap());
        assert_eq!(
            refused(listing),
            [
                count(address("192.0.2.10"), 11434, 3, 3),
                count(address("192.0.2.11"), 8080, 1, 86_400),
                count(Client::Uid(947), 11434, 2, 0),
            ]
        );
        assert_eq!(refused(""), []);
        assert_eq!(
            refused("set refused4 {\nelements = { 192.0.2.10 . 80 }\n}"),
            []
        );
    }

    #[test]
    fn load_without_users_leaves_the_uid_set_empty() {
        let rules = gate().load();
        assert!(
            rules.contains("set gated_uids {\n        typeof meta skuid\n    }"),
            "{rules}"
        );
    }

    #[test]
    fn load_gates_every_listed_port() {
        let rules = Gate {
            ports: vec![11434, 3003],
            uids: vec![947],
            ..gate()
        }
        .load();
        assert!(
            rules.contains("tcp dport { 11434, 3003 } ip saddr @gated4"),
            "{rules}"
        );
        assert!(rules.contains("tcp dport { 11434, 3003 } meta skuid @gated_uids"));
        assert!(rules.contains("tcp sport { 11434, 3003 } ip daddr @gated4"));
    }

    #[test]
    fn load_replaces_the_table_whole_so_a_restart_starts_blocked() {
        let rules = gate().load();
        assert!(rules.starts_with("table inet desk_gate\ndelete table inet desk_gate\n"));
        assert!(
            rules.contains("set open {\n        type inet_proto\n        flags timeout\n    }")
        );
    }

    #[test]
    fn load_starts_the_drain_clock_for_established_connections() {
        assert!(
            gate()
                .load()
                .contains("flags timeout\n        elements = { tcp timeout 120s }")
        );
        let no_drain = Gate {
            drain_seconds: 0,
            ..gate()
        }
        .load();
        assert!(!no_drain.contains("tcp timeout"), "{no_drain}");
    }

    #[test]
    fn load_gates_ipv6_sources_in_the_same_table() {
        let rules = Gate {
            v6: vec![
                "2001:db8::10".parse().unwrap(),
                "2001:db8::11".parse().unwrap(),
            ],
            ..gate()
        }
        .load();
        assert!(
            rules.contains("type ipv6_addr\n        elements = { 2001:db8::10, 2001:db8::11 }")
        );
        assert!(rules.contains(
            "tcp dport 11434 ip6 saddr @gated6 meta l4proto != @open ct state new reject with tcp reset"
        ));
        assert!(rules.contains("tcp sport 11434 ip6 daddr @gated6 meta l4proto != @drain"));
    }

    #[test]
    fn established_connections_are_reset_only_once_the_drain_has_lapsed() {
        let rules = gate().load();
        for line in rules.lines().filter(|l| l.contains("ct state established")) {
            assert!(line.contains("meta l4proto != @drain"), "{line}");
            assert!(line.contains("tcp flags & rst != rst"), "{line}");
            assert!(!line.contains("@open"), "{line}");
        }
        assert_eq!(rules.matches("ct state established").count(), 10);
        assert_eq!(rules.matches("ct state new reject").count(), 6);
    }

    #[test]
    fn forwarded_connections_are_gated_only_when_redirected_here() {
        let rules = gate().load();
        let forward = rules
            .split("chain forward {")
            .nth(1)
            .and_then(|rest| rest.split("chain output {").next())
            .unwrap();
        for line in forward.lines().filter(|l| l.contains("ct state")) {
            assert!(
                line.contains("ct status dnat ct original proto-dst 11434 "),
                "{line}"
            );
        }
        assert_eq!(forward.matches("reject").count(), 6);
    }

    #[test]
    fn holding_open_renews_both_sets_in_one_batch() {
        let batch = Gate {
            open_ttl: 45,
            ..gate()
        }
        .hold_open();
        assert_eq!(
            batch,
            "flush set inet desk_gate open\n\
             add element inet desk_gate open { tcp timeout 45s }\n\
             flush set inet desk_gate drain\n\
             add element inet desk_gate drain { tcp timeout 165s }\n"
        );
    }

    #[test]
    fn closing_empties_open_and_leaves_the_drain_time() {
        assert_eq!(
            gate().close(77),
            "flush set inet desk_gate open\n\
             flush set inet desk_gate drain\n\
             add element inet desk_gate drain { tcp timeout 77s }\n"
        );
    }

    #[test]
    fn closing_with_no_drain_left_cuts_established_connections() {
        assert_eq!(
            gate().close(0),
            "flush set inet desk_gate open\nflush set inet desk_gate drain\n"
        );
    }
}
