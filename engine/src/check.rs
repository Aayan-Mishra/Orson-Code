//! `orson check`: what the installer wants to know about this computer. It looks the same way the
//! app does, so the two never disagree about an agent. Nothing is changed or started.
//!
//! One line for each agent, and for `vm`, as soon as it's known. The fields are separated by the
//! character made for that, since a tab next to a tab counts as one in a shell.

use crate::agents::{self, Agent};
use crate::proc::quick;
use crate::types::{AgentInfo, Fix, Need};
use crate::{local, setup, vm};
use serde_json::Value;
use std::io::Write;
use std::path::Path;
use std::sync::OnceLock;

const SEPARATOR: &str = "\u{1f}";
/// Where the makers list their newest versions.
const NPM: &str = "https://registry.npmjs.org";
const REGISTRY: &str = "https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json";

/// The numbers in a version, wherever they are in the text.
pub(crate) fn numbers(s: &str) -> Option<(String, [u64; 3])> {
    s.split(|c: char| !c.is_ascii_digit() && c != '.').map(|w| w.trim_matches('.')).find_map(|w| {
        let mut n = w.split('.').map(|x| x.parse().ok());
        let parts = [n.next()??, n.next()??, n.next().flatten().unwrap_or(0)];
        Some((w.to_string(), parts))
    })
}
fn text(v: &Value) -> Option<String> { v.as_str().map(String::from) }
fn from_npm(package: &str) -> Option<String> { text(&local::get(&format!("{NPM}/{package}/latest"), 6)?["version"]) }
fn from_registry(id: &str) -> Option<String> {
    static LIST: OnceLock<Option<Value>> = OnceLock::new();
    text(&LIST.get_or_init(|| local::get(REGISTRY, 8)).as_ref()?["agents"].as_array()?.iter().find(|a| a["id"] == id)?["version"])
}
/// The newest version there is, if that can be found out without installing it.
fn newest(id: &str, have: [u64; 3]) -> Option<String> {
    match id {
        "claude" => from_npm("@anthropic-ai/claude-code"),
        "codex" => from_npm("@openai/codex"),
        // The first version is still looked after separately.
        "opencode" => if have[0] < 2 { from_npm("opencode-ai") } else { from_registry("opencode") },
        "grok" => text(&serde_json::from_str::<Value>(quick(&["grok", "update", "--check", "--json"], 12).text.trim()).ok()?["latestVersion"]),
        "devin" => from_registry("devin"),
        "muse" => from_registry("muse-code"),
        "antigravity" => from_registry("antigravity-acp"),
        "hermes" => text(&local::get("https://api.github.com/repos/NousResearch/hermes-agent/releases/latest", 6)?["tag_name"]).map(|t| t.trim_start_matches('v').into()),
        _ => None,
    }
}

/// `ready`, `old`, `missing`, `out` (signed out), `off` (not running) or `trouble`.
fn row(id: &str, name: &str, state: &str, version: &str, newer: &str, note: &str, fix: Option<&Fix>, update: Option<&Fix>) -> String {
    let (command, page) = fix.map_or((None, None), |f| (f.command.as_deref(), f.page.as_deref()));
    let clean = |s: &str| s.chars().filter(|c| !c.is_control()).collect::<String>();
    [id, name, state, version, newer, note, command.unwrap_or_default(), page.unwrap_or_default(), update.and_then(|f| f.command.as_deref()).unwrap_or_default()].map(clean).join(SEPARATOR)
}
fn agent_row(a: &AgentInfo) -> String {
    let version = a.version.as_deref().and_then(numbers);
    let newer = version.as_ref().and_then(|v| newest(&a.id, v.1)).filter(|n| numbers(n).is_some_and(|n| n.1 > version.as_ref().unwrap().1));
    let update = Agent::find(&a.id, Path::new("/nowhere")).ok().and_then(|a| setup::fix(&a, Need::Update));
    let state = match a.fix.as_ref().map(|f| f.need) {
        _ if a.reason.as_deref() == Some("Not installed") => "missing",
        Some(Need::SignIn) => "out",
        Some(Need::Update) => "old",
        // One that works as it is can still have a newer version.
        _ if a.ready => if newer.is_some() && update.is_some() { "old" } else { "ready" },
        _ => "trouble",
    };
    let fix = if state == "old" { update.as_ref() } else { a.fix.as_ref() };
    row(&a.id, &a.name, state, version.as_ref().map_or("", |v| &v.0), newer.as_deref().unwrap_or_default(), a.reason.as_deref().unwrap_or_default(), fix, update.as_ref().filter(|_| newer.is_some()))
}
/// Not the way the app does it, because that starts Ollama.
fn local_row() -> String {
    let get = setup::fix(&Agent::Local, Need::Install);
    let Some(bin) = local::ollama_bin() else { return row("local", "Local models", "missing", "", "", "", get.as_ref(), None) };
    let version = numbers(&quick(&[&bin.to_string_lossy(), "--version"], 10).text).map(|v| v.0).unwrap_or_default();
    row("local", "Local models", "ready", &version, "", "with Ollama", None, None)
}
fn vm_row() -> String {
    let v = vm::probe();
    let state = if v.ready { "ready" } else if v.fix.as_ref().is_some_and(|f| f.need == Need::Start) { "off" } else { "missing" };
    row("vm", "Throwaway VMs", state, "", "", &v.name.map(|n| format!("with {n}")).or(v.reason).unwrap_or_default(), v.fix.as_ref(), None)
}

/// With names, only those.
pub fn main(only: &[String]) -> i32 {
    // What the app will find when it's opened from the Dock, not only what this terminal can.
    crate::proc::load_shell_env();
    crate::proc::find_path();
    let say = |line: String| { let mut out = std::io::stdout().lock(); let _ = writeln!(out, "{line}").and_then(|_| out.flush()); };
    let wanted = |id: &str| only.is_empty() || only.iter().any(|o| o == id);
    std::thread::scope(|s| {
        for id in agents::built_in().filter(|id| wanted(id)) {
            s.spawn(move || say(if id == "local" { local_row() } else { match agents::probe_one(id, Path::new("/nowhere")) { Ok(a) => agent_row(&a), Err(e) => row(id, id, "trouble", "", "", &e, None, None) } }));
        }
        if wanted("vm") { s.spawn(move || say(vm_row())); }
    });
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn versions_are_found_and_compared_as_numbers() {
        let n = |s| numbers(s).map(|v| v.1);
        assert_eq!(n("codex-cli 0.135.0"), Some([0, 135, 0]));
        assert_eq!(n("2.1.353 (Claude Code)"), Some([2, 1, 353]));
        assert_eq!(n("devin 3000.18.13 (abc123)"), Some([3000, 18, 13]));
        assert_eq!(n("v1.6"), Some([1, 6, 0]));
        assert_eq!(numbers("grok 0.2.51 (f4f85a6492e)").unwrap().0, "0.2.51");
        assert!(n("0.180.0") > n("0.135.0") && n("1.10.0") > n("1.9.9"));
        assert_eq!(n("no numbers. at all"), None);
    }
    #[test]
    fn a_row_always_has_every_field_and_stays_on_one_line() {
        let r = row("a", "b", "ready", "", "", "two\nlines\u{1f}here", None, None);
        assert_eq!(r.split(SEPARATOR).count(), 9);
        assert!(!r.contains('\n'));
    }
}
