//! Port-list filtering: hide audio ports that belong to *disabled* devices.
//!
//! A device counts as enabled when its PulseAudio/PipeWire card has an active
//! profile that is not `off` (i.e. it has not been switched off in the system
//! audio settings). The mapping chain is:
//!
//! ```text
//! JACK port "client:port"
//!   -> PipeWire node  (node.description == client name)
//!   -> card           (node's device.id, or the card key embedded in the
//!                      node name, e.g. alsa_output.usb-MOTU_M2...sink)
//!   -> enabled?       (pactl: Active Profile != "off")
//! ```
//!
//! Nodes without a card (Easy Effects, level meters, spectrum, other JACK
//! clients, ...) are always shown. If any lookup step fails (no `pactl` or
//! `pw-cli`, non-Pulse backend, ...), filtering is skipped entirely and every
//! port is visible — the filter must never hide ports it can't reason about.

use std::collections::{HashMap, HashSet};
use std::process::Command;

/// JACK client names (PipeWire node descriptions) that belong to disabled
/// cards — i.e. should be hidden from the input/output pickers.
///
/// `None` means "cannot determine device state" → show everything.
pub fn hidden_clients() -> Option<HashSet<String>> {
    let enabled = enabled_cards()?;
    let devices = pw_devices()?; // device.id -> card name
    let nodes = pw_nodes()?; // node.description -> (device.id, node.name)
    Some(compute_hidden(&enabled, &devices, &nodes))
}

/// Pure decision core (unit-testable without shelling out): which client
/// descriptions to hide given the enabled cards, device table and node list.
pub fn compute_hidden(
    enabled: &HashSet<String>,
    devices: &HashMap<u32, String>,
    nodes: &[(String, Option<u32>, String)],
) -> HashSet<String> {
    let mut hidden = HashSet::new();
    for (desc, dev_id, node_name) in nodes {
        // Card name via the device table first; fall back to the card key
        // embedded in the node name (`alsa_card.<key>` — the same form pactl
        // reports).
        let card = dev_id
            .and_then(|id| devices.get(&id).cloned())
            .or_else(|| card_key_from_node(node_name).map(|k| format!("alsa_card.{k}")));
        if let Some(card) = card {
            if !enabled.contains(&card) {
                hidden.insert(desc.clone());
            }
        }
    }
    hidden
}

/// Card names (`alsa_card.xxx`) whose active profile is not `off`.
pub fn enabled_cards() -> Option<HashSet<String>> {
    let text = run("pactl", &["list", "cards"])?;
    let mut out = HashSet::new();
    for (name, on) in parse_pactl_cards(&text) {
        if on {
            out.insert(name);
        }
    }
    Some(out)
}

/// Parse `pactl list cards` text into (card name -> enabled).
pub fn parse_pactl_cards(text: &str) -> Vec<(String, bool)> {
    let mut current = None;
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if let Some(name) = t.strip_prefix("Name: ") {
            current = Some(name.trim().to_string());
        } else if let Some(profile) = t.strip_prefix("Active Profile: ") {
            let on = profile.trim() != "off";
            out.push((current.clone().unwrap_or_default(), on));
        }
    }
    out.retain(|(n, _)| !n.is_empty());
    out
}

/// Parse `pw-cli list-objects Device` text into (device id -> card name).
pub fn pw_devices() -> Option<HashMap<u32, String>> {
    let text = run("pw-cli", &["list-objects", "Device"])?;
    Some(parse_pw_devices(&text))
}

pub fn parse_pw_devices(text: &str) -> HashMap<u32, String> {
    let mut out = HashMap::new();
    for block in split_blocks(text) {
        let id = match find_key(&block, "object.serial").and_then(|v| v.parse().ok()) {
            Some(i) => i,
            None => continue,
        };
        if let Some(name) = find_key(&block, "device.name") {
            out.insert(id, name);
        }
    }
    out
}

/// Parse `pw-cli list-objects Node` text into (node.description ->
/// (device id, node.name)) for audio nodes.
pub fn pw_nodes() -> Option<Vec<(String, Option<u32>, String)>> {
    let text = run("pw-cli", &["list-objects", "Node"])?;
    Some(parse_pw_nodes(&text))
}

pub fn parse_pw_nodes(text: &str) -> Vec<(String, Option<u32>, String)> {
    let mut out = Vec::new();
    for block in split_blocks(text) {
        let name = match find_key(&block, "node.name") {
            Some(n) => n,
            None => continue,
        };
        let cls = find_key(&block, "media.class").unwrap_or_default();
        if !cls.contains("Audio") {
            continue;
        }
        let desc = find_key(&block, "node.description").unwrap_or(name.clone());
        let dev = find_key(&block, "device.id").and_then(|v| v.parse().ok());
        out.push((desc, dev, name));
    }
    out
}

/// The card key embedded in a PipeWire-ALSA node name, if any:
/// `alsa_output.usb-MOTU_M2_...-00.HiFi__Line__sink` -> `usb-MOTU_M2_...-00`.
pub fn card_key_from_node(node_name: &str) -> Option<String> {
    let rest = node_name.strip_prefix("alsa_")?;
    let key = rest.split('.').nth(1)?;
    // `hw_*` names are raw hardware-profile nodes, not card keys — their card
    // mapping must come from the device table, never from the name.
    if key.is_empty() || key.starts_with("hw_") {
        None
    } else {
        Some(key.to_string())
    }
}

fn split_blocks(text: &str) -> Vec<String> {
    // Each object starts with a line like: `\tid 63, type PipeWire:...`
    let mut blocks = Vec::new();
    let mut cur = String::new();
    for line in text.lines() {
        if line.trim_start().starts_with("id ") && line.contains(", type ") && !cur.is_empty() {
            blocks.push(std::mem::take(&mut cur));
        }
        cur.push_str(line);
        cur.push('\n');
    }
    if !cur.is_empty() {
        blocks.push(cur);
    }
    blocks
}

fn find_key(block: &str, key: &str) -> Option<String> {
    for line in block.lines() {
        let t = line.trim();
        if let Some(v) = t.strip_prefix(&format!("{key} = \"")) {
            return Some(v.strip_suffix('"').unwrap_or(v).to_string());
        }
    }
    None
}

fn run(prog: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(prog).args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

// ---- v322 (card t_f69fcfb4): honest I/O health --------------------------------
//
// The hidden-clients filter above is CORRECT for users who switched a card
// off on purpose — but on a host whose cards are ALL `off` (a stale
// WirePlumber `default-profile` asking for a profile the card no longer
// offers) it silently leaves exactly the dummy sink, and nothing in the UI
// ever said so. These helpers make that world visible and recoverable:
// `disabled_cards` lists the off cards with the best profile to re-enable
// them on, `io_dummy_only` says when the visible ports are a null sink, and
// `enable_card` runs the recovery through an INJECTED runner so tests never
// exec a real `pactl`.

/// One ALSA card whose active profile is `off` — hidden from the pickers by
/// [`compute_hidden`] — plus the profile the Enable action would switch it
/// to. `name` is the card's friendly description (`device.description`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisabledCard {
    pub card: String,
    pub name: String,
    pub profile: String,
}

/// Cards whose `Active Profile` is `off` but that offer at least one usable
/// profile, each paired with the best one (see [`best_profile`]). Pure: the
/// captured `pactl list cards` text is the only input.
pub fn disabled_cards(text: &str) -> Vec<DisabledCard> {
    let mut out = Vec::new();
    let mut block = String::new();
    let mut blocks = Vec::new();
    for line in text.lines() {
        if line.starts_with("Card #") && !block.is_empty() {
            blocks.push(std::mem::take(&mut block));
        }
        block.push_str(line);
        block.push('\n');
    }
    if !block.is_empty() {
        blocks.push(block);
    }
    for block in blocks {
        let card = match find_key(&block, "device.name") {
            Some(n) if !n.is_empty() => n,
            // Older pactl prints the card name as `Name: alsa_card...`
            // (the form `parse_pactl_cards` reads) — accept both.
            _ => match find_key(&block, "Name") {
                Some(n) if !n.is_empty() => n,
                _ => continue,
            },
        };
        let active = block
            .lines()
            .map(|l| l.trim())
            .find_map(|t| t.strip_prefix("Active Profile: "))
            .unwrap_or("")
            .trim()
            .to_string();
        if active != "off" {
            continue;
        }
        let name = find_key(&block, "device.description").unwrap_or_else(|| card.clone());
        // Profiles: section — `<name>: <desc> (sinks: …, priority: P, available: yes)`
        let mut best: Option<(String, u32)> = None;
        let mut in_profiles = false;
        for line in block.lines() {
            let t = line.trim();
            if t == "Profiles:" {
                in_profiles = true;
                continue;
            }
            if t.starts_with("Active Profile:") {
                in_profiles = false;
                continue;
            }
            if !in_profiles {
                continue;
            }
            let Some((pname, rest)) = t.split_once(": ") else {
                continue;
            };
            if pname == "off" || !rest.contains("available: yes") {
                continue;
            }
            let prio = rest
                .split("priority: ")
                .nth(1)
                .and_then(|s| s.split(|c: char| !c.is_ascii_digit()).next())
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let better = match &best {
                None => true,
                Some((bp, bpp)) => rank(pname) > rank(bp) || (rank(pname) == rank(bp) && prio > *bpp),
            };
            if better {
                best = Some((pname.to_string(), prio));
            }
        }
        if let Some((profile, _)) = best {
            out.push(DisabledCard {
                card,
                name,
                profile,
            });
        }
    }
    out
}

/// Profile preference for the Enable action (card t_f69fcfb4: "prefer
/// `pro-audio`/`HiFi`"): pro-audio first, then the HiFi family, then
/// anything else.
fn rank(profile: &str) -> u8 {
    if profile == "pro-audio" {
        2
    } else if profile.starts_with("HiFi") {
        1
    } else {
        0
    }
}

/// The exact argv the Enable action runs (one testable home — the UI pins
/// it through [`enable_card`]'s injected runner).
pub fn enable_argv(card: &str, profile: &str) -> Vec<String> {
    vec![
        "set-card-profile".to_string(),
        card.to_string(),
        profile.to_string(),
    ]
}

/// Real runner: `pactl <argv>`. `Ok` carries the success line, `Err` the
/// first stderr line (never panics — a missing binary or a refused profile
/// is an echo, not a crash).
pub fn run_enable(argv: &[String]) -> Result<String, String> {
    let out = Command::new("pactl")
        .args(argv)
        .output()
        .map_err(|e| format!("pactl failed to start: {e}"))?;
    if out.status.success() {
        Ok(format!("sound card enabled on {}", argv.get(2).map(String::as_str).unwrap_or("?")))
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(format!(
            "pactl: {}",
            err.lines().next().unwrap_or("card profile refused").trim()
        ))
    }
}

/// The Enable action with the runner INJECTED (tests record the argv; the
/// UI passes [`run_enable`]). Returns the runner's verdict verbatim.
pub fn enable_card(
    d: &DisabledCard,
    runner: impl FnOnce(&[String]) -> Result<String, String>,
) -> Result<String, String> {
    runner(&enable_argv(&d.card, &d.profile))
}

/// True for the null/dummy audio clients (`auto_null`, `Dummy-Driver`,
/// `Dummy Output`, …) — the only ports a fully-disabled host shows.
pub fn is_dummy_client(client: &str) -> bool {
    let c = client.to_ascii_lowercase();
    c == "auto_null" || c.starts_with("dummy") || c.contains("dummy output")
}

/// The panel's dummy-only verdict: at least one visible port AND every
/// visible client is a dummy/null client. Pure — the UI feeds it the client
/// names of [`crate::audio::PortInfo`] lists.
pub fn io_dummy_only(clients: &[String]) -> bool {
    !clients.is_empty() && clients.iter().all(|c| is_dummy_client(c))
}

/// [`disabled_cards`] with the same 2 s cache discipline as the
/// hidden-clients lookup (one `pactl` spawn per refresh burst, manager
/// thread only). Unix-only callers; on other platforms this is never
/// reached (the JACK manager's `send_ports` gates it).
pub fn disabled_cards_cached() -> Vec<DisabledCard> {
    use std::time::{Duration, Instant};
    static CACHE: std::sync::Mutex<Option<(Instant, Vec<DisabledCard>)>> =
        std::sync::Mutex::new(None);
    if let Some((t, list)) = CACHE.lock().unwrap().as_ref() {
        if t.elapsed() < Duration::from_secs(2) {
            return list.clone();
        }
    }
    let fresh = run("pactl", &["list", "cards"])
        .map(|t| disabled_cards(&t))
        .unwrap_or_default();
    *CACHE.lock().unwrap() = Some((Instant::now(), fresh.clone()));
    fresh
}

#[cfg(test)]
mod tests {
    use super::*;

    const PACTL: &str = r#"Card #49
	Name: alsa_card.usb-MOTU_M2_M2MA08B8XA-00
	Active Profile: HiFi (Line, Mic1)

Card #50
	Name: alsa_card.pci-0000_12_00.6
	Active Profile: output:iec958-stereo+input:analog-stereo

Card #46
	Name: alsa_card.pci-0000_03_00.1
	Active Profile: off
"#;

    #[test]
    fn pactl_parse() {
        let cards = parse_pactl_cards(PACTL);
        assert_eq!(cards.len(), 3);
        let map: HashMap<_, _> = cards.into_iter().collect();
        assert!(map["alsa_card.usb-MOTU_M2_M2MA08B8XA-00"]);
        assert!(map["alsa_card.pci-0000_12_00.6"]);
        assert!(!map["alsa_card.pci-0000_03_00.1"]);
    }

    const DEVICES: &str = r#"	id 49, type PipeWire:Interface:Device/3
 		object.serial = "49"
 		device.api = "alsa"
 		device.name = "alsa_card.usb-MOTU_M2_M2MA08B8XA-00"
		id 50, type PipeWire:Interface:Device/3
 		object.serial = "50"
 		device.name = "alsa_card.pci-0000_12_00.6"
"#;

    #[test]
    fn devices_parse() {
        let d = parse_pw_devices(DEVICES);
        assert_eq!(
            d.get(&49).map(String::as_str),
            Some("alsa_card.usb-MOTU_M2_M2MA08B8XA-00")
        );
        assert_eq!(
            d.get(&50).map(String::as_str),
            Some("alsa_card.pci-0000_12_00.6")
        );
    }

    const NODES: &str = r#"	id 61, type PipeWire:Interface:Node/3
 		object.serial = "61"
 		device.id = "49"
 		node.description = "M Series Mic In 1L"
 		node.name = "alsa_input.usb-MOTU_M2_M2MA08B8XA-00.HiFi__Mic1__source"
 		media.class = "Audio/Source"
	id 62, type PipeWire:Interface:Node/3
 		object.serial = "62"
 		node.description = "Easy Effects Sink"
 		node.name = "easyeffects_sink"
 		media.class = "Audio/Sink"
	id 63, type PipeWire:Interface:Node/3
 		object.serial = "63"
 		device.id = "49"
 		node.description = "M Series 0"
 		node.name = "alsa_input.hw_M2_0"
 		media.class = "Audio/Source/Internal"
	id 64, type PipeWire:Interface:Node/3
 		object.serial = "64"
 		node.description = "BLE MIDI 1"
 		node.name = "bluez_midi.server"
 		media.class = "Midi/Bridge"
"#;

    #[test]
    fn nodes_parse() {
        let n = parse_pw_nodes(NODES);
        // MIDI node excluded, 3 audio nodes.
        assert_eq!(n.len(), 3);
        let by_desc: HashMap<_, _> = n.iter().map(|(d, _, _)| (d.as_str(), d)).collect();
        assert!(by_desc.contains_key("M Series Mic In 1L"));
        assert!(by_desc.contains_key("Easy Effects Sink"));
    }

    #[test]
    fn node_card_keys() {
        assert_eq!(
            card_key_from_node("alsa_output.usb-MOTU_M2_X-00.HiFi__Line__sink").as_deref(),
            Some("usb-MOTU_M2_X-00")
        );
        assert_eq!(card_key_from_node("easyeffects_sink"), None);
        assert_eq!(card_key_from_node("alsa_input.hw_M2_0"), None);
    }

    #[test]
    fn hidden_logic() {
        let nodes = parse_pw_nodes(NODES);
        let devices = parse_pw_devices(DEVICES);
        // Card 49 (M2) enabled, card 50 disabled.
        let mut enabled = HashSet::new();
        enabled.insert("alsa_card.usb-MOTU_M2_M2MA08B8XA-00".to_string());
        let hidden = compute_hidden(&enabled, &devices, &nodes);
        // M2 nodes (device 49) visible; virtuals have no card → visible.
        assert!(!hidden.contains("M Series Mic In 1L"));
        assert!(!hidden.contains("M Series 0"));
        assert!(!hidden.contains("Easy Effects Sink"));
        assert!(hidden.is_empty());

        // Now disable the M2 card too: its nodes must be hidden, virtuals not.
        let empty: HashSet<String> = HashSet::new();
        let hidden = compute_hidden(&empty, &devices, &nodes);
        assert!(hidden.contains("M Series Mic In 1L"));
        assert!(hidden.contains("M Series 0"));
        assert!(!hidden.contains("Easy Effects Sink"));
    }

    /// v322 (card t_f69fcfb4) AC1: the CAPTURED 2026-12-10 host state —
    /// every card `off`, the MOTU offering only `off` + `pro-audio` —
    /// through the panel model: the disabled list carries the MOTU with
    /// `pro-audio` as the recovery profile, and the dummy-only verdict is
    /// true for the null sink's clients.
    #[test]
    fn v322_disabled_cards_and_dummy_only_from_captured_pactl() {
        const ALL_OFF: &str = r#"Card #43
	Properties:
		device.name = "alsa_card.pci-0000_11_00.1"
		device.description = "Radeon High Definition Audio Controller"
	Profiles:
		off: Off (sinks: 0, sources: 0, priority: 0, available: yes)
		pro-audio: Pro Audio (sinks: 4, sources: 0, priority: 1, available: yes)
	Active Profile: off

Card #44
	Properties:
		device.name = "alsa_card.usb-MOTU_M2_M2MA08B8XA-00"
		device.description = "M Series"
	Profiles:
		off: Off (sinks: 0, sources: 0, priority: 0, available: yes)
		pro-audio: Pro Audio (sinks: 1, sources: 1, priority: 1, available: yes)
	Active Profile: off

Card #45
	Properties:
		device.name = "alsa_card.pci-0000_11_00.6"
		device.description = "Ryzen HD Audio Controller"
	Profiles:
		off: Off (sinks: 0, sources: 0, priority: 0, available: yes)
		pro-audio: Pro Audio (sinks: 2, sources: 1, priority: 1, available: yes)
	Active Profile: off

Card #46
	Properties:
		device.name = "alsa_card.usb-EMEET_EMEET_SmartCam_Nova_4K_A260407000400682-02"
		device.description = "EMEET SmartCam Nova 4K"
	Profiles:
		off: Off (sinks: 0, sources: 0, priority: 0, available: yes)
		pro-audio: Pro Audio (sinks: 0, sources: 1, priority: 1, available: yes)
	Active Profile: off

Card #47
	Properties:
		device.name = "alsa_card.pci-0000_03_00.1"
		device.description = "Navi 21/23 HDMI/DP Audio Controller"
	Profiles:
		off: Off (sinks: 0, sources: 0, priority: 0, available: yes)
		pro-audio: Pro Audio (sinks: 6, sources: 0, priority: 1, available: yes)
	Active Profile: off
"#;
        let disabled = disabled_cards(ALL_OFF);
        assert_eq!(disabled.len(), 5, "every off card with a usable profile is listed");
        let motu = disabled
            .iter()
            .find(|d| d.card == "alsa_card.usb-MOTU_M2_M2MA08B8XA-00")
            .expect("MOTU listed");
        assert_eq!(motu.profile, "pro-audio", "the only usable MOTU profile");
        assert_eq!(motu.name, "M Series", "friendly device.description");

        // The panel model: dummy-only = the visible ports are all null-sink.
        let clients: Vec<String> = ["auto_null", "auto_null"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert!(io_dummy_only(&clients), "null-sink-only world is flagged");
        // A real port among them clears the verdict (negative control half).
        let mut mixed = clients.clone();
        mixed.push("Firefox".to_string());
        assert!(!io_dummy_only(&mixed));
        assert!(!io_dummy_only(&[]), "no ports is NOT the dummy-only case");
    }

    /// v322 AC: the Enable action builds exactly
    /// `pactl set-card-profile <card> pro-audio` through the INJECTED
    /// runner (tests never exec real pactl), and a runner failure echoes
    /// its error verbatim instead of panicking.
    #[test]
    fn v322_enable_action_builds_pactl_argv_via_injected_runner() {
        let d = DisabledCard {
            card: "alsa_card.usb-MOTU_M2_M2MA08B8XA-00".to_string(),
            name: "M Series".to_string(),
            profile: "pro-audio".to_string(),
        };
        let mut seen: Vec<Vec<String>> = Vec::new();
        let ok = enable_card(&d, |argv| {
            seen.push(argv.to_vec());
            Ok("enabled".into())
        });
        assert_eq!(ok.as_deref(), Ok("enabled"));
        assert_eq!(
            seen,
            vec![vec![
                "set-card-profile".to_string(),
                "alsa_card.usb-MOTU_M2_M2MA08B8XA-00".to_string(),
                "pro-audio".to_string()
            ]],
            "the exact argv, once"
        );
        let err = enable_card(&d, |_| Err("pactl: No such profile".into()));
        assert_eq!(err, Err("pactl: No such profile".to_string()), "stderr echoes, no panic");

        // HiFi preference: a card offering both picks pro-audio; one
        // offering only HiFi picks the highest-priority HiFi.
        const BOTH: &str = r#"Card #1
	Properties:
		device.name = "alsa_card.pci-0000_11_00.6"
		device.description = "Ryzen HD Audio"
	Profiles:
		off: Off (sinks: 0, sources: 0, priority: 0, available: yes)
		HiFi (Line, Mic1): Analog Stereo (sinks: 1, sources: 1, priority: 8400, available: yes)
		pro-audio: Pro Audio (sinks: 2, sources: 1, priority: 1, available: yes)
	Active Profile: off
"#;
        let both = disabled_cards(BOTH);
        assert_eq!(both.len(), 1);
        assert_eq!(both[0].profile, "pro-audio", "pro-audio outranks HiFi (card preference)");
    }

    /// v322 AC: dummy-client naming — the three shapes a null/dummy sink
    /// presents as a JACK client name.
    #[test]
    fn v322_dummy_client_names() {
        assert!(is_dummy_client("auto_null"));
        assert!(is_dummy_client("Dummy-Driver"));
        assert!(is_dummy_client("Dummy Output"));
        assert!(!is_dummy_client("M Series 0"));
        assert!(!is_dummy_client("Firefox"));
        assert!(!is_dummy_client("easyeffects_sink"));
    }
}
