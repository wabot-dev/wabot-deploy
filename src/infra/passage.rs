//! What a container sends and is sent, let through a machine that
//! refuses by default.
//!
//! ## The node turned forwarding on and wrote nothing to let it pass
//!
//! A container reaches past its bridge through `FORWARD`, and the node
//! only ever wrote rules that drop there (`isolation`). With that chain's
//! policy at `ACCEPT` everything else passed, and every machine this was
//! tried on had it so. Docker sets the policy to `DROP` when it is the
//! one that turns forwarding on, and ufw always does: a node installed
//! beside either started its containers, which then reached their gateway
//! and the node's own address and nothing past them, and were reached by
//! no edge on another node. Met on a real node on 2026-12-25 and
//! reproduced on both VMs with `iptables -P FORWARD DROP`.
//!
//! ## Through the node: three rules, after everybody else's
//!
//! - whatever comes from a project's bridge;
//! - every reply on its way back to one;
//! - what a published port sent on to a container, which is the only
//!   way anything new reaches one: `portmap`'s DNAT, from the internet or
//!   from another node over the overlay.
//!
//! ## Into the node: its own ports, from its own networks
//!
//! ufw refuses in `INPUT` as well, and three things the node does for a
//! container end there, because the node redirects them to itself: a
//! name whose copies run elsewhere, a closed project's DNS, and a
//! project that leaves through another node. So does what another node
//! sends this one over the overlay: the door a carried connection comes
//! in by, and the node's own API. Those ports, from those interfaces, and
//! nothing else: SSH from the overlay, or a port of somebody's own, is
//! still whatever the machine's rules say. Seen on the VM under ufw the
//! same day, where a database on another node stopped answering by name.
//!
//! What the internet reaches — the web ports, the tunnel's — is not
//! opened here: that is the operator's to open, as it is on every
//! machine with a firewall.
//!
//! ## Asked last, and never before `isolation`
//!
//! Each chain asks `isolation`'s first, so it lets through nothing that
//! one refuses whatever order the jumps end up in. And each is jumped to
//! from the **end** of its chain: whoever keeps rules on the machine is
//! asked before it, and it stands in only for the policy.
//!
//! ## A policy written as a rule
//!
//! Some machines close a chain with a last rule that refuses everything
//! instead of a policy: `iptables-services` does, ufw does when its
//! policy is `REJECT`, and so does many a script. After that rule nothing
//! is ever read, so the jump goes just before the first rule that refuses
//! everything and stays there: a rule somebody appends later moves it
//! down again at the next pass.
//!
//! ## What it cannot answer for
//!
//! A packet passes every table hooked where it goes, and an accept in
//! one is no answer to a drop in another. firewalld keeps a table of its
//! own, and a machine can carry rules in both of iptables' backends.
//! Nothing here writes to those: `doctor` says they are there.

use std::collections::HashMap;

use crate::infra::network::tunnel::INTERFACE as OVERLAY;
use crate::infra::runtime::network::BRIDGE_PREFIX;

pub const THROUGH: &str = "WABOT-FORWARD";
pub const INTO: &str = "WABOT-INPUT";

/// Each chain of ours, and the chain of the kernel's it is jumped to from.
const JUMPS: [(&str, &str); 2] = [("FORWARD", THROUGH), ("INPUT", INTO)];

const SWITCH: &str = "/proc/sys/net/ipv4/ip_forward";

/// Both chains' rules, for the transaction that writes `isolation`'s.
/// `api` is the port other nodes reach this one's API on.
pub fn rules(apart: &str, apart_into_the_node: &str, api: u16) -> Vec<String> {
    let every_bridge = format!("{BRIDGE_PREFIX}+");
    let mut rules = vec![
        format!("-A {THROUGH} -j {apart}"),
        format!("-A {THROUGH} -i {every_bridge} -j ACCEPT"),
        format!(
            "-A {THROUGH} -o {every_bridge} -m conntrack --ctstate ESTABLISHED,RELATED -j ACCEPT"
        ),
        format!("-A {THROUGH} -o {every_bridge} -m conntrack --ctstate DNAT -j ACCEPT"),
        format!("-A {INTO} -i {every_bridge} -j {apart_into_the_node}"),
    ];
    for (protocol, port) in [
        ("tcp", crate::infra::reach::NAMES_PORT),
        ("tcp", crate::infra::egress::EXIT_PORT),
        ("udp", crate::infra::egress::RESOLVER_PORT),
        ("tcp", crate::infra::egress::RESOLVER_PORT),
    ] {
        rules.push(format!(
            "-A {INTO} -i {every_bridge} -p {protocol} --dport {port} -j ACCEPT"
        ));
    }
    for port in [crate::infra::reach::DOOR_PORT, api] {
        rules.push(format!(
            "-A {INTO} -i {OVERLAY} -p tcp --dport {port} -j ACCEPT"
        ));
    }
    rules
}

fn jump(from: &str, to: &str) -> String {
    format!("-A {from} -j {to}")
}

/// A line of `iptables -S` as its words, a quoted comment being one.
fn words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    for character in line.chars() {
        match character {
            '"' => quoted = !quoted,
            space if space.is_whitespace() && !quoted => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            }
            other => word.push(other),
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

/// Where a rule sends every packet that reaches it, when it asks nothing
/// of the packet first. `None` is a rule that matches on something.
fn sends_everything_to(rule: &[String]) -> Option<&str> {
    let mut rest = rule.get(2..)?;
    while rest.first().map(String::as_str) == Some("-m")
        && rest.get(1).map(String::as_str) == Some("comment")
        && rest.get(2).map(String::as_str) == Some("--comment")
    {
        rest = rest.get(4..)?;
    }
    match rest.first().map(String::as_str) {
        Some("-j") => rest.get(1).map(String::as_str),
        _ => None,
    }
}

/// Where a rule sends what it matches, whatever it asks of it first.
fn target(rule: &[String]) -> Option<&str> {
    let at = rule.iter().position(|word| word == "-j" || word == "-g")?;
    rule.get(at + 1).map(String::as_str)
}

/// Whether nothing is read after this rule: it refuses every packet, or
/// sends every packet to a chain that does.
///
/// A chain refuses every packet when it comes to a rule that does before
/// any rule that lets something go, matched on or not. ufw's
/// `ufw-not-local` ends in a `DROP` of everything and is no such chain:
/// the rules before it return what is for this machine, which in `INPUT`
/// is all of it. Read as one that closes, it put the jump ahead of every
/// rule ufw keeps, on the VM.
fn closes(rule: &[String], chains: &HashMap<String, Vec<Vec<String>>>, depth: u8) -> bool {
    match sends_everything_to(rule) {
        Some("DROP" | "REJECT") => true,
        Some(chain) if depth < 4 => chains.get(chain).is_some_and(|rules| {
            rules
                .iter()
                .find_map(|rule| match target(rule) {
                    Some("ACCEPT" | "RETURN") => Some(false),
                    _ if closes(rule, chains, depth + 1) => Some(true),
                    _ => None,
                })
                .unwrap_or(false)
        }),
        _ => false,
    }
}

/// What to do about one jump, read off the filter table as `iptables -S`
/// prints it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placing {
    Kept,
    /// Take away the ones there are, then put one at this rule number,
    /// or after the last.
    Put {
        taken: usize,
        at: Option<usize>,
        /// The rule it goes in front of, for whoever reads why.
        before: Option<String>,
    },
}

pub fn placing(listing: &str, from: &str, to: &str) -> Placing {
    let mut chains: HashMap<String, Vec<Vec<String>>> = HashMap::new();
    let mut read = Vec::new();
    for line in listing.lines() {
        let rule = words(line);
        if rule.first().map(String::as_str) != Some("-A") {
            continue;
        }
        let Some(chain) = rule.get(1).cloned() else {
            continue;
        };
        if chain == from {
            read.push((line.trim().to_string(), rule.clone()));
        }
        chains.entry(chain).or_default().push(rule);
    }
    let ours = jump(from, to);
    let held: Vec<usize> = read
        .iter()
        .enumerate()
        .filter(|(_, (line, _))| *line == ours)
        .map(|(index, _)| index)
        .collect();
    let others: Vec<&(String, Vec<String>)> =
        read.iter().filter(|(line, _)| *line != ours).collect();
    let closing = others.iter().position(|(_, rule)| closes(rule, &chains, 0));
    let wanted = closing.unwrap_or(others.len());
    if held.len() == 1 && held[0] == wanted {
        return Placing::Kept;
    }
    Placing::Put {
        taken: held.len(),
        at: closing.map(|index| index + 1),
        before: closing.map(|index| others[index].0.clone()),
    }
}

fn iptables(args: &[&str]) -> Result<String, String> {
    let output = std::process::Command::new("iptables")
        .args(["-w", "5", "-t", "filter"])
        .args(args)
        .output()
        .map_err(|error| format!("iptables: {error}"))?;
    match output.status.success() {
        true => Ok(String::from_utf8_lossy(&output.stdout).into_owned()),
        false => Err(format!(
            "iptables: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )),
    }
}

/// Both jumps put where they belong, once the chains exist. Only a
/// caller that is armed reaches this (`isolation::pass`).
pub fn settle() -> Result<(), String> {
    let listing = iptables(&["-S"])?;
    for (from, to) in JUMPS {
        let Placing::Put { taken, at, before } = placing(&listing, from, to) else {
            continue;
        };
        for _ in 0..taken {
            iptables(&["-D", from, "-j", to])?;
        }
        match at {
            Some(number) => iptables(&["-I", from, &number.to_string(), "-j", to])?,
            None => iptables(&["-A", from, "-j", to])?,
        };
        tracing::info!(
            chain = from,
            before = before.as_deref().unwrap_or("nothing: it is the last rule"),
            "the node's own networks are let through"
        );
    }
    Ok(())
}

/// Whether the kernel forwards. `None` is a machine that does not say.
pub fn on() -> Option<bool> {
    std::fs::read_to_string(SWITCH)
        .ok()
        .map(|value| value.trim() == "1")
}

/// Forwarding turned on again where something turned it off. `install`
/// turns it on once and writes it to `/etc/sysctl.d`; a file read after
/// that one, or a hand, can turn it off under a running node, and every
/// container then reaches its bridge and nothing else.
pub fn keep_on() -> Result<(), String> {
    if on() != Some(false) {
        return Ok(());
    }
    std::fs::write(SWITCH, "1\n").map_err(|error| format!("{SWITCH}: {error}"))?;
    tracing::warn!("ip forwarding was off, and is on again");
    Ok(())
}

/// The other tables hooked where a container's packets go that refuse
/// what they do not accept, read off `nft list chains`. `mine` is whether
/// the node's own rules are in nftables, where `ip filter` is the table
/// they are in. Containers have IPv4 addresses, so a table for another
/// family is no concern of theirs.
pub fn other_tables(listing: &str, mine: bool) -> Vec<String> {
    let mut found = Vec::new();
    let (mut table, mut chain) = (String::new(), String::new());
    for line in listing.lines() {
        let line = line.trim();
        if let Some(named) = line.strip_prefix("table ") {
            table = named.trim_end_matches('{').trim().to_string();
            if table.ends_with(" firewalld")
                && !found
                    .iter()
                    .any(|said: &String| said.starts_with("firewalld"))
            {
                found.push(format!(
                    "firewalld keeps a table of its own ({table}), and what it does not let \
                     through is refused whatever iptables says: put the bridges {BRIDGE_PREFIX}+ \
                     and {OVERLAY} in a zone that forwards and is let into the node"
                ));
            }
            continue;
        }
        if let Some(named) = line.strip_prefix("chain ") {
            chain = named.trim_end_matches('{').trim().to_string();
            continue;
        }
        let Some(hook) = ["forward", "input"]
            .into_iter()
            .find(|hook| line.contains(&format!("hook {hook} ")))
        else {
            continue;
        };
        let theirs = !table.ends_with(" firewalld")
            && (table.starts_with("ip ") || table.starts_with("inet "))
            && !(mine && table == "ip filter" && JUMPS.iter().any(|(from, _)| chain == *from));
        if theirs && line.contains("policy drop") {
            found.push(format!(
                "the nftables table \"{table}\" drops in its chain \"{chain}\", hooked on {hook}, \
                 what it does not accept, and nothing here writes to it: it has to let \
                 {BRIDGE_PREFIX}+ through"
            ));
        }
    }
    found
}

fn said(program: &str, args: &[&str]) -> Option<String> {
    let output = std::process::Command::new(program)
        .args(args)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// What `iptables` did not write and still decides, as far as it can be
/// read without loading anything into the kernel.
fn elsewhere() -> Vec<String> {
    let mine = said("iptables", &["-V"]).is_some_and(|version| version.contains("nf_tables"));
    let mut found = said("nft", &["list", "chains"])
        .map(|listing| other_tables(&listing, mine))
        .unwrap_or_default();
    // Read from /proc and not by asking the other backend: asking loads
    // its tables into a kernel that did not have them.
    let legacy = std::fs::read_to_string("/proc/net/ip_tables_names")
        .is_ok_and(|names| names.lines().any(|name| name.trim() == "filter"));
    if mine && legacy {
        let closed = said("iptables-legacy", &["-w", "5", "-S", "FORWARD"]).is_some_and(|rules| {
            rules.lines().any(|line| line.trim() == "-P FORWARD DROP")
                || matches!(
                    placing(&rules, "FORWARD", THROUGH),
                    Placing::Put {
                        before: Some(_),
                        ..
                    }
                )
        });
        if closed {
            found.push(
                "this machine also keeps rules in iptables' older backend, and their FORWARD \
                 refuses what it does not accept: `iptables-legacy -S FORWARD` shows them, and \
                 nothing here writes there"
                    .to_string(),
            );
        }
    }
    found
}

/// What stands between a container and anything past its bridge, for
/// `doctor`: each a sentence somebody can act on. Empty is nothing.
pub fn in_the_way() -> Vec<String> {
    let mut found = Vec::new();
    if on() == Some(false) {
        found.push(format!(
            "ip forwarding is off ({SWITCH} reads 0). The node turns it on again within ten \
             seconds while it runs: where it reads 0 again after that, something keeps turning \
             it off"
        ));
    }
    match iptables(&["-S"]) {
        Ok(listing) => {
            for (from, to) in JUMPS {
                match placing(&listing, from, to) {
                    Placing::Kept => {}
                    Placing::Put { taken: 0, .. } => found.push(format!(
                        "{from} does not jump to {to}: where this machine refuses there by \
                         default, {}",
                        match from {
                            "FORWARD" =>
                                "a container reaches its gateway and nothing past it, and no \
                                 other node reaches a copy here",
                            _ =>
                                "a name of a copy on another node, a closed project's DNS and \
                                 what other nodes carry here are refused",
                        }
                    )),
                    Placing::Put { before, .. } => found.push(format!(
                        "the jump from {from} to {to} is not where it is read{}",
                        match before {
                            Some(rule) => format!(": `{rule}` refuses everything first"),
                            None => " last".to_string(),
                        }
                    )),
                }
            }
        }
        Err(reason) => found.push(reason),
    }
    found.extend(elsewhere());
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOCKER: &str = "-P INPUT ACCEPT\n-P FORWARD DROP\n-P OUTPUT ACCEPT\n-N DOCKER\n\
        -N DOCKER-FORWARD\n-N DOCKER-USER\n-N WABOT-PROJECTS\n-N WABOT-FORWARD\n\
        -A FORWARD -j WABOT-PROJECTS\n-A FORWARD -j DOCKER-USER\n-A FORWARD -j DOCKER-FORWARD\n\
        -A DOCKER ! -i docker0 -o docker0 -j DROP\n\
        -A DOCKER-FORWARD -i docker0 -j ACCEPT\n\
        -A WABOT-PROJECTS -i wd-+ -o wd-+ -m comment --comment \"wabot-deploy another project\" -j DROP\n";

    fn through(listing: &str) -> Placing {
        placing(listing, "FORWARD", THROUGH)
    }

    fn put(at: Option<usize>, before: Option<&str>, taken: usize) -> Placing {
        Placing::Put {
            taken,
            at,
            before: before.map(str::to_string),
        }
    }

    fn written() -> Vec<String> {
        rules("WABOT-PROJECTS", "WABOT-PROJECTS-IN", 443)
    }

    fn of(chain: &str) -> Vec<String> {
        written()
            .into_iter()
            .filter(|rule| rule.starts_with(&format!("-A {chain} ")))
            .collect()
    }

    /// The node wrote only rules that drop in `FORWARD` until 2026-12-25,
    /// and a machine whose policy there is `DROP` — one with Docker, or
    /// ufw — left every container reaching its gateway and nothing past
    /// it.
    #[test]
    fn what_leaves_a_bridge_what_answers_it_and_what_a_published_port_sent_are_let_through() {
        assert_eq!(
            of(THROUGH),
            [
                "-A WABOT-FORWARD -j WABOT-PROJECTS",
                "-A WABOT-FORWARD -i wd-+ -j ACCEPT",
                "-A WABOT-FORWARD -o wd-+ -m conntrack --ctstate ESTABLISHED,RELATED -j ACCEPT",
                "-A WABOT-FORWARD -o wd-+ -m conntrack --ctstate DNAT -j ACCEPT",
            ]
        );
    }

    /// Under ufw, which refuses in `INPUT` too, a database on another node
    /// stopped answering by its name from both sides: the name is
    /// redirected to the node, and the other node comes in by the door.
    #[test]
    fn the_node_lets_in_its_own_ports_from_its_own_networks_and_no_other() {
        assert_eq!(
            of(INTO),
            [
                "-A WABOT-INPUT -i wd-+ -j WABOT-PROJECTS-IN",
                "-A WABOT-INPUT -i wd-+ -p tcp --dport 31100 -j ACCEPT",
                "-A WABOT-INPUT -i wd-+ -p tcp --dport 31102 -j ACCEPT",
                "-A WABOT-INPUT -i wd-+ -p udp --dport 31103 -j ACCEPT",
                "-A WABOT-INPUT -i wd-+ -p tcp --dport 31103 -j ACCEPT",
                "-A WABOT-INPUT -i wabot0 -p tcp --dport 31101 -j ACCEPT",
                "-A WABOT-INPUT -i wabot0 -p tcp --dport 443 -j ACCEPT",
            ]
        );
        for rule in of(INTO) {
            if rule.ends_with("ACCEPT") {
                assert!(
                    rule.contains(" -i ") && rule.contains("--dport"),
                    "an interface and a port, each time: {rule}"
                );
            }
        }
    }

    #[test]
    fn nothing_is_let_through_before_the_rules_that_keep_projects_apart_were_asked() {
        for chain in [THROUGH, INTO] {
            let rules = of(chain);
            assert!(
                rules[0].ends_with("-j WABOT-PROJECTS")
                    || rules[0].ends_with("-j WABOT-PROJECTS-IN"),
                "{rules:?}"
            );
            assert!(
                rules[1..].iter().all(|rule| rule.ends_with("ACCEPT")),
                "{rules:?}"
            );
        }
    }

    #[test]
    fn nothing_new_reaches_a_container_but_what_a_published_port_sent_on() {
        for rule in of(THROUGH) {
            if rule.contains("-o wd-+") {
                assert!(rule.contains("--ctstate"), "{rule}");
            }
        }
    }

    #[test]
    fn the_jump_goes_last_on_a_machine_whose_policy_refuses() {
        assert_eq!(through(DOCKER), put(None, None, 0));
        let settled = format!("{DOCKER}-A FORWARD -j WABOT-FORWARD\n");
        assert_eq!(through(&settled), Placing::Kept);
        assert_eq!(
            placing(&settled, "INPUT", INTO),
            put(None, None, 0),
            "each chain has its own"
        );
    }

    #[test]
    fn a_rule_somebody_appends_after_it_is_read_before_it_again() {
        let appended = format!(
            "{DOCKER}-A FORWARD -j WABOT-FORWARD\n-A FORWARD -i wd-+ -d 192.168.1.0/24 -j DROP\n"
        );
        assert_eq!(through(&appended), put(None, None, 1));
    }

    #[test]
    fn it_goes_in_front_of_a_last_rule_that_refuses_everything() {
        let closed = "-P FORWARD ACCEPT\n-A FORWARD -j WABOT-PROJECTS\n\
            -A FORWARD -m conntrack --ctstate RELATED,ESTABLISHED -j ACCEPT\n\
            -A FORWARD -j REJECT --reject-with icmp-host-prohibited\n";
        assert_eq!(
            through(closed),
            put(
                Some(3),
                Some("-A FORWARD -j REJECT --reject-with icmp-host-prohibited"),
                0
            )
        );
        let behind = format!("{closed}-A FORWARD -j WABOT-FORWARD\n");
        assert!(matches!(
            through(&behind),
            Placing::Put {
                taken: 1,
                at: Some(3),
                ..
            }
        ));
        let settled = "-A FORWARD -j WABOT-PROJECTS\n\
            -A FORWARD -m conntrack --ctstate RELATED,ESTABLISHED -j ACCEPT\n\
            -A FORWARD -j WABOT-FORWARD\n\
            -A FORWARD -m comment --comment \"the end\" -j DROP\n";
        assert_eq!(through(settled), Placing::Kept);
    }

    #[test]
    fn a_chain_that_refuses_everything_closes_as_a_rule_does() {
        let ufw = "-P FORWARD DROP\n-A FORWARD -j WABOT-PROJECTS\n\
            -A FORWARD -j ufw-before-forward\n-A FORWARD -j ufw-after-logging-forward\n\
            -A FORWARD -j ufw-reject-forward\n-A FORWARD -j ufw-track-forward\n\
            -A ufw-before-forward -m conntrack --ctstate RELATED,ESTABLISHED -j ACCEPT\n\
            -A ufw-before-forward -j ufw-user-forward\n\
            -A ufw-after-logging-forward -m limit --limit 3/min -j LOG --log-prefix \"[UFW BLOCK] \"\n";
        assert_eq!(through(ufw), put(None, None, 0), "a forward policy of DROP");
        let rejecting =
            format!("{ufw}-A ufw-reject-forward -j REJECT --reject-with icmp-port-unreachable\n");
        assert_eq!(
            through(&rejecting),
            put(Some(4), Some("-A FORWARD -j ufw-reject-forward"), 0)
        );
    }

    #[test]
    fn a_chain_that_lets_some_of_it_go_before_it_refuses_the_rest_does_not_close() {
        let ufw = "-P INPUT DROP\n-A INPUT -i wd-+ -j WABOT-PROJECTS-IN\n\
            -A INPUT -j ufw-before-input\n-A INPUT -j ufw-reject-input\n\
            -A ufw-before-input -i lo -j ACCEPT\n-A ufw-before-input -j ufw-not-local\n\
            -A ufw-not-local -m addrtype --dst-type LOCAL -j RETURN\n\
            -A ufw-not-local -m limit --limit 3/min -j LOG\n-A ufw-not-local -j DROP\n";
        assert_eq!(placing(ufw, "INPUT", INTO), put(None, None, 0));
        let only =
            "-A INPUT -j site\n-A site -m limit --limit 3/min -j LOG\n-A site -j ufw-not-local\n\
            -A ufw-not-local -m addrtype --dst-type LOCAL -j RETURN\n-A ufw-not-local -j DROP\n";
        assert_eq!(placing(only, "INPUT", INTO), put(None, None, 0));
    }

    #[test]
    fn a_chain_that_lets_everything_back_out_does_not_close() {
        let returning = "-A FORWARD -j WABOT-PROJECTS\n-A FORWARD -j site\n\
            -A site -j RETURN\n-A site -j DROP\n";
        assert_eq!(through(returning), put(None, None, 0));
    }

    #[test]
    fn two_of_them_become_one() {
        let twice = "-A FORWARD -j WABOT-FORWARD\n-A FORWARD -j WABOT-PROJECTS\n\
            -A FORWARD -j WABOT-FORWARD\n";
        assert_eq!(through(twice), put(None, None, 2));
    }

    const NFT: &str = "table ip filter {\n\tchain INPUT {\n\t\ttype filter hook input priority \
        filter; policy drop;\n\t}\n\tchain FORWARD {\n\t\ttype filter hook forward \
        priority filter; policy drop;\n\t}\n\tchain WABOT-FORWARD {\n\t}\n}\n";

    #[test]
    fn the_nodes_own_table_is_not_another_firewall() {
        assert!(other_tables(NFT, true).is_empty());
        assert_eq!(
            other_tables(NFT, false).len(),
            2,
            "on the older backend that table is somebody else's"
        );
    }

    /// ufw sets the policy of IPv6's `FORWARD` to `DROP` as it does
    /// IPv4's, and the first `doctor` to run beside it on the VM called
    /// every container cut off while each was reaching the internet.
    #[test]
    fn a_table_for_another_family_is_no_concern_of_a_container() {
        let six = "table ip6 filter {\n\tchain FORWARD {\n\t\ttype filter hook forward priority \
            filter; policy drop;\n\t}\n}\ntable bridge site {\n\tchain through {\n\t\ttype filter \
            hook forward priority 0; policy drop;\n\t}\n}\n";
        assert!(other_tables(six, true).is_empty());
    }

    #[test]
    fn firewalld_and_a_table_that_drops_are_each_said() {
        let listing = format!(
            "{NFT}table inet firewalld {{\n\tchain filter_FORWARD {{\n\t\ttype filter hook \
             forward priority filter + 10; policy accept;\n\t}}\n}}\ntable inet site {{\n\tchain \
             through {{\n\t\ttype filter hook forward priority filter; policy drop;\n\t}}\n\tchain \
             out {{\n\t\ttype filter hook output priority filter; policy drop;\n\t}}\n}}\n"
        );
        let found = other_tables(&listing, true);
        assert_eq!(found.len(), 2, "{found:#?}");
        assert!(found[0].contains("firewalld"), "{found:#?}");
        assert!(
            found[1].contains("\"inet site\"") && found[1].contains("\"through\""),
            "{found:#?}"
        );
    }
}
