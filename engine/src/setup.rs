//! Getting agents and tools ready to use, with the commands their makers give out for it.
//!
//! Only these commands ever run, only when the user asks, and in a terminal they can see and type
//! in. Signing in is between them and the maker: Orson never handles a password or a key.

use crate::agents::Agent;
use crate::proc::{quick, which};
use crate::types::{Fix, Need};
use std::path::Path;

struct Maker { id: &'static str, install: &'static str, windows: &'static str, sign_in: &'static str, update: &'static str, page: &'static str }
/// From each maker's own documentation, as of 28 December 2026. `windows` is for its PowerShell.
const MAKERS: [Maker; 9] = [
    Maker { id: "claude", install: "curl -fsSL https://claude.ai/install.sh | bash", windows: "irm https://claude.ai/install.ps1 | iex", sign_in: "claude auth login", update: "claude update", page: "https://code.claude.com/docs/en/setup" },
    Maker { id: "codex", install: "curl -fsSL https://chatgpt.com/codex/install.sh | sh", windows: "irm https://chatgpt.com/codex/install.ps1 | iex", sign_in: "codex login", update: "codex update", page: "https://github.com/openai/codex" },
    Maker { id: "antigravity", install: "curl -fsSL https://antigravity.google/cli/install.sh | bash", windows: "irm https://antigravity.google/cli/install.ps1 | iex", sign_in: "agy login", update: "agy update", page: "https://antigravity.google/docs/cli/install" },
    Maker { id: "grok", install: "curl -fsSL https://x.ai/cli/unified/install.sh | bash", windows: "irm https://x.ai/cli/unified/install.ps1 | iex", sign_in: "grok login", update: "grok update", page: "https://docs.x.ai/build/overview" },
    // It signs in the first time it's opened, and updates itself.
    Maker { id: "muse", install: "curl -fsSL https://dev.meta.ai/install.sh | bash", windows: "irm https://dev.meta.ai/install.ps1 | iex", sign_in: "muse", update: "", page: "https://dev.meta.ai/docs/muse-code" },
    Maker { id: "devin", install: "curl -fsSL https://cli.devin.ai/install.sh | bash", windows: "irm https://cli.devin.ai/install.ps1 | iex", sign_in: "devin auth login", update: "devin update", page: "https://docs.devin.ai/cli" },
    Maker { id: "opencode", install: "curl -fsSL https://opencode.ai/v2/install | bash", windows: "npm install -g @opencode/cli", sign_in: "opencode auth login --standalone", update: "opencode upgrade", page: "https://opencode.ai/docs" },
    Maker { id: "hermes", install: "curl -fsSL https://hermesagent.com/install.sh | bash", windows: "irm https://hermesagent.com/install.ps1 | iex", sign_in: "hermes model", update: "hermes update", page: "https://hermes-agent.nousresearch.com/docs/getting-started/installation" },
    Maker { id: "local", install: "curl -fsSL https://ollama.com/install.sh | sh", windows: "irm https://ollama.com/install.ps1 | iex", sign_in: "", update: "", page: "https://ollama.com/download" },
];
/// Installers that would otherwise stop to ask whether to start what they installed.
pub const QUIET: [(&str, &str); 1] = [("CODEX_NON_INTERACTIVE", "1")];

pub fn fix(agent: &Agent, need: Need) -> Option<Fix> {
    let pick = |install: &str, sign_in: &str, update: &str| match need { Need::Install => install, Need::SignIn => sign_in, Need::Update => update, Need::Start => "" }.to_string();
    let (command, page) = match agent {
        Agent::Custom(c) => (pick(&c.install, &c.login, &c.update), None),
        a => { let m = MAKERS.iter().find(|m| m.id == a.id())?; (pick(if cfg!(windows) { m.windows } else { m.install }, m.sign_in, m.update), Some(m.page.to_string())) }
    };
    (!command.is_empty()).then_some(Fix { need, command: Some(command), page })
}

/// What it takes to have throwaway VMs here.
pub fn vm(installed: bool) -> Fix {
    let by_hand = |page: &str| Fix { need: Need::Install, command: None, page: Some(page.into()) };
    if cfg!(windows) { return by_hand("https://docs.docker.com/desktop/setup/install/windows-install/"); }
    if !cfg!(target_os = "macos") { return by_hand("https://podman.io/docs/installation"); }
    let start = "container system start --enable-kernel-install";
    if installed { return Fix { need: Need::Start, command: Some(start.into()), page: None }; }
    // Apple's tool needs its own chip and macOS 26.
    let version = quick(&["sw_vers", "-productVersion"], 5).text;
    if !cfg!(target_arch = "aarch64") || version.trim().split('.').next().and_then(|v| v.parse().ok()).is_none_or(|v: u32| v < 26) { return by_hand("https://docs.docker.com/desktop/setup/install/mac-install/"); }
    let page = "https://github.com/apple/container/releases";
    // In full, because a Mac can have a second Homebrew for Intel programs, which can't install this.
    let bin = Path::new("/opt/homebrew/bin");
    if which(&bin.join("brew").to_string_lossy()).is_none() { return by_hand(page); }
    Fix { command: Some(format!("{0}/brew install container && {0}/{start}", bin.display())), ..by_hand(page) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_agent_can_be_installed_with_its_makers_own_command() {
        for m in &MAKERS {
            let a = Agent::find(m.id, Path::new("/nowhere")).unwrap();
            let f = fix(&a, Need::Install).unwrap();
            let (c, page) = (f.command.unwrap(), f.page.unwrap());
            assert!((c.starts_with("curl -fsSL https://") || c.starts_with("irm https://") || c.starts_with("npm install ")) && page.starts_with("https://"), "{c}");
            assert_eq!(fix(&a, Need::SignIn).is_none(), m.id == "local", "{} can be signed in to", m.id);
        }
        assert!(fix(&Agent::Local, Need::Start).is_none());
    }
}
