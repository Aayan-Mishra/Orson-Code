//! The coding agents Orson can drive, and how to read what each one says.

use crate::hermes;
use crate::local::{self, context_size, endpoint};
use crate::local_agent;
use crate::models::{self, Offer, describe};
use crate::proc::{self, Output, Run, head, push_tail, quick, strip_ansi};
use crate::sandbox::Profile;
use crate::setup;
use crate::types::{AgentInfo, Kind, LocalInfo, Need, Ollama};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub enum Item { Event { kind: Kind, title: Option<String>, body: String, ok: Option<bool> }, Delta(String) }
impl Item {
    pub fn text(s: impl Into<String>) -> Item { Item::Event { kind: Kind::Text, title: None, body: s.into(), ok: None } }
    fn tool(name: &str, input: &Value, body: String, ok: Option<bool>) -> Item { Item::Event { kind: Kind::Tool, title: Some(label(name, input)), body: clip(&body), ok } }
}
#[derive(Default)]
pub struct Result_ {
    pub session: Option<String>,
    pub tokens: u64,
    pub cost: f64,
    /// What the whole session has cost so far, from agents that only say that.
    pub spent: Option<f64>,
    pub error: Option<String>,
    /// The earlier conversation is gone, so it has to be told everything again.
    pub lost: bool,
    /// Models it offered, if it said.
    pub models: Vec<Offer>,
    /// What an agent without a format of its own has printed.
    pub reply: String,
    /// What it said, when that was meant for Orson and not for the user.
    pub said: Vec<String>,
    /// Its login ran out while it was at work.
    pub ran_out: bool,
    /// It hadn't said or done anything yet.
    pub quiet: bool,
}

pub struct Ask<'a> {
    pub model: &'a str,
    pub prompt: &'a str,
    pub session: Option<&'a str>,
    pub tmp: &'a Path,
    /// No permission prompts: the sandbox is on, or the user chose full access.
    pub free: bool,
    /// This program, which doubles as Orson's own agent.
    pub helper: &'a Path,
}

/// How to start an agent.
#[derive(Default)]
pub struct Launch { pub argv: Vec<String>, pub stdin: Option<String>, pub env: Vec<(String, String)> }

/// An agent the user added. They're kept in agents.json, which can also be edited by hand.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Custom {
    pub id: String,
    #[serde(default)] pub name: String,
    pub command: Vec<String>,
    #[serde(default)] pub models: Vec<String>,
    /// It speaks the Agent Client Protocol. Otherwise its output is the reply.
    #[serde(default)] pub acp: bool,
    #[serde(default)] pub env: std::collections::BTreeMap<String, String>,
    /// Folders in the home folder where it keeps its login and sessions.
    #[serde(default)] pub folders: Vec<String>,
    /// Starts of environment variable names holding secrets it needs.
    #[serde(default)] pub keys: Vec<String>,
    /// Shell commands that install it, sign in to it and update it. Orson offers them when they're needed.
    #[serde(default)] pub install: String,
    #[serde(default)] pub login: String,
    #[serde(default)] pub update: String,
}
/// Agents that need nothing but the protocol.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Speaker { Antigravity, Grok, Muse, Devin, Hermes }
#[derive(Clone)]
pub enum Agent { Claude, Codex, OpenCode, Acp(Speaker), Local, Custom(Custom) }

const BUILT_IN: [(&str, Agent); 9] = [
    ("claude", Agent::Claude), ("codex", Agent::Codex), ("antigravity", Agent::Acp(Speaker::Antigravity)), ("grok", Agent::Acp(Speaker::Grok)),
    ("muse", Agent::Acp(Speaker::Muse)), ("devin", Agent::Acp(Speaker::Devin)), ("opencode", Agent::OpenCode), ("hermes", Agent::Acp(Speaker::Hermes)),
    ("local", Agent::Local),
];
/// Every model provider's key, for agents that work with any of them.
const PROVIDERS: &[&str] = &["OPENCODE_", "ANTHROPIC_", "OPENAI_", "GEMINI_", "GOOGLE_GENERATIVE_AI_", "GOOGLE_API_KEY", "XAI_", "META_API_KEY", "GROQ_", "MISTRAL_", "DEEPSEEK_", "OPENROUTER_", "TOGETHER_", "FIREWORKS_", "CEREBRAS_", "MOONSHOT_", "NVIDIA_", "HF_TOKEN", "AZURE_OPENAI_", "AI_GATEWAY_", "AWS_BEARER_TOKEN_BEDROCK"];

/// Saved logins of every agent but this one, so that none can use another's account.
pub fn other_logins(id: &str) -> Vec<String> {
    BUILT_IN.iter().filter(|a| a.0 != id).flat_map(|a| strings(a.1.logins())).collect()
}

pub(crate) fn clip(s: &str) -> String { if s.len() > 6_000 { format!("{}\n... {} more characters", head(s, 6_000), s.len() - 6_000) } else { s.into() } }
pub(crate) fn show(v: &Value) -> String { match v { Value::Null => String::new(), Value::String(s) => s.clone(), v => serde_json::to_string_pretty(v).unwrap_or_default() } }
/// The tool and the one argument that says what the call is about.
fn label(name: &str, input: &Value) -> String {
    let about = ["command", "file_path", "filePath", "path", "pattern", "url", "query", "description"].iter().map(|k| &input[*k]).find(|v| !v.is_null()).map(|v| match v {
        Value::Array(a) => a.iter().map(show).collect::<Vec<_>>().join(" "),
        v => show(v),
    }).unwrap_or_default();
    let name = name.replace('_', " ");
    let first = head(about.lines().next().unwrap_or_default(), 200);
    if first.is_empty() { name } else { format!("{name} · {first}") }
}
fn sum(v: &Value, keys: &[&str]) -> u64 { keys.iter().filter_map(|k| v[*k].as_u64()).sum() }
fn strings(a: &[&str]) -> Vec<String> { a.iter().map(|s| s.to_string()).collect() }

/// Add an agent, or replace the one with the same id. Without an id it gets one from its name.
pub fn save_custom(data_dir: &Path, mut new: Custom) -> Result<(), String> {
    let mut list = customs(data_dir)?;
    if new.id.is_empty() {
        let base: String = new.name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        let base = match base.trim_matches('-') { "" => "agent", b => b }.to_string();
        let taken = |id: &str| BUILT_IN.iter().any(|b| b.0 == id) || list.iter().any(|c| c.id == id);
        new.id = (1..).map(|n| if n == 1 { base.clone() } else { format!("{base}-{n}") }).find(|id| !taken(id)).expect("there is always another number");
    }
    list.retain(|c| c.id != new.id);
    list.push(new);
    write_customs(data_dir, &list)
}
pub fn remove_custom(data_dir: &Path, id: &str) -> Result<(), String> {
    let mut list = customs(data_dir)?;
    list.retain(|c| c.id != id);
    write_customs(data_dir, &list)
}
fn write_customs(data_dir: &Path, list: &[Custom]) -> Result<(), String> {
    check_customs(list)?;
    let e = |e: std::io::Error| format!("Couldn't save agents.json: {e}");
    let (to, new) = (data_dir.join("agents.json"), data_dir.join("agents.json.new"));
    std::fs::write(&new, serde_json::to_string_pretty(list).map_err(|e| e.to_string())?).map_err(e)?;
    std::fs::rename(new, to).map_err(e)
}
fn check_customs(list: &[Custom]) -> Result<(), String> {
    for (i, c) in list.iter().enumerate() {
        if c.command.is_empty() { return Err(format!("agents.json has a mistake: {} has no command", c.id)); }
        if c.id.is_empty() || BUILT_IN.iter().any(|b| b.0 == c.id) || list[..i].iter().any(|o| o.id == c.id) { return Err(format!("agents.json has a mistake: the id \"{}\" is empty or already taken", c.id)); }
        // One of these would hand it the whole home folder, or something outside it.
        if let Some(f) = c.folders.iter().find(|f| !Path::new(f).components().all(|p| matches!(p, std::path::Component::Normal(_))) || f.is_empty()) { return Err(format!("agents.json has a mistake: \"{f}\" should be a folder inside your home folder, like .cursor")); }
    }
    Ok(())
}
fn customs(data_dir: &Path) -> Result<Vec<Custom>, String> {
    match std::fs::read_to_string(data_dir.join("agents.json")) {
        Ok(s) => {
            let list: Vec<Custom> = serde_json::from_str(&s).map_err(|e| format!("agents.json has a mistake: {e}"))?;
            check_customs(&list)?;
            Ok(list)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(format!("Couldn't read agents.json: {e}")),
    }
}

impl Speaker {
    fn program(self) -> &'static str { match self { Speaker::Antigravity => "agy", Speaker::Grok => "grok", Speaker::Muse => "muse", Speaker::Devin => "devin", Speaker::Hermes => "hermes" } }
}

impl Agent {
    pub fn find(id: &str, data_dir: &Path) -> Result<Agent, String> {
        if let Some(a) = BUILT_IN.iter().find(|a| a.0 == id) { return Ok(a.1.clone()); }
        Ok(Agent::Custom(customs(data_dir)?.into_iter().find(|c| c.id == id).ok_or(format!("There is no agent called {id}"))?))
    }
    pub fn id(&self) -> &str {
        match self {
            Agent::Claude => "claude", Agent::Codex => "codex", Agent::OpenCode => "opencode", Agent::Local => "local",
            Agent::Acp(s) => match s { Speaker::Antigravity => "antigravity", Speaker::Grok => "grok", Speaker::Muse => "muse", Speaker::Devin => "devin", Speaker::Hermes => "hermes" },
            Agent::Custom(c) => &c.id,
        }
    }
    pub fn name(&self) -> &str {
        match self {
            Agent::Claude => "Claude Code", Agent::Codex => "Codex", Agent::OpenCode => "OpenCode", Agent::Local => "Local",
            Agent::Acp(s) => match s { Speaker::Antigravity => "Antigravity", Speaker::Grok => "Grok Build", Speaker::Muse => "Muse Code", Speaker::Devin => "Devin", Speaker::Hermes => "Hermes Agent" },
            Agent::Custom(c) => if c.name.is_empty() { &c.id } else { &c.name },
        }
    }
    /// Whether it can pick a conversation back up. If not, it's told everything each time.
    pub fn remembers(&self) -> bool { !matches!(self, Agent::Custom(c) if !c.acp) }
    pub fn speaks_acp(&self) -> bool { matches!(self, Agent::Acp(_)) || matches!(self, Agent::Custom(c) if c.acp) }
    pub fn sign_in(&self) -> String {
        setup::fix(self, Need::SignIn).and_then(|f| f.command).map_or("Sign in to it in a terminal first.".into(), |c| format!("Run: {c}"))
    }
    /// Whether it only turns out that it's signed out once it gets a message.
    pub fn keeps_quiet(&self) -> bool { match self { Agent::Acp(s) => *s == Speaker::Muse, Agent::Custom(c) => !c.login.is_empty(), _ => false } }
    /// Where its login is saved, in the home folder.
    fn logins(&self) -> &'static [&'static str] {
        match self {
            Agent::Claude => &[".claude/.credentials.json"],
            Agent::Codex => &[".codex/auth.json"],
            Agent::OpenCode => &[".local/share/opencode/auth.json"],
            Agent::Acp(s) => match s {
                Speaker::Antigravity => &[".gemini/oauth_creds.json", ".gemini/jetski-standalone-oauth-token", ".gemini/antigravity-cli/antigravity-oauth-token"],
                Speaker::Grok => &[".grok/auth.json", ".grok/mcp_credentials.json"],
                // It doesn't say where it keeps its login, so everything of its is private.
                Speaker::Muse => &[".muse", ".config/muse", ".local/share/muse", ".local/state/muse"],
                Speaker::Devin => &[".local/share/devin/credentials.toml", ".local/share/devin/mcp"],
                // Its settings can have keys in them. The profiles are whole copies of this folder.
                Speaker::Hermes => &[".hermes/.env", ".hermes/auth.json", ".hermes/shared", ".hermes/config.yaml", ".hermes/profiles", ".hermes/state.db"],
            },
            Agent::Local | Agent::Custom(_) => &[],
        }
    }
    /// What it may touch outside the project.
    pub fn profile(&self) -> Profile {
        let of = |state: &[&str], keys: &[&str]| Profile { state: strings(state), keys: strings(keys), ..Default::default() };
        match self {
            // Claude Code and Antigravity read their logins from the Mac's keychain with a separate command.
            Agent::Claude => Profile { keychain: true, ..of(&[".claude"], &["ANTHROPIC_", "CLAUDE_", "AWS_BEARER_TOKEN_BEDROCK"]) },
            Agent::Codex => of(&[".codex"], &["OPENAI_", "CODEX_"]),
            Agent::OpenCode => of(&[".local/share/opencode", ".local/state/opencode"], PROVIDERS),
            Agent::Acp(s) => match s {
                Speaker::Antigravity => Profile { keychain: true, ..of(&[".gemini/antigravity-cli"], &["GEMINI_", "GOOGLE_", "ANTIGRAVITY_", "AGY_"]) },
                Speaker::Grok => of(&[".grok"], &["XAI_", "GROK_"]),
                Speaker::Muse => of(&[".muse", ".config/muse", ".local/share/muse", ".local/state/muse"], &["META_", "MUSE_"]),
                Speaker::Devin => of(&[".config/devin", ".local/share/devin", ".devin/plans"], &["DEVIN_", "WINDSURF_"]),
                // It keeps the rest in the thread's own folder. Logins get renewed as it works, and the old ones stop counting.
                Speaker::Hermes => Profile { state: [strings(&[".hermes/shared"]), hermes::leases()].concat(), files: strings(&[".hermes/auth.json", ".hermes/auth.lock"]), ..of(&[], &[PROVIDERS, &["HERMES_", "NOUS_"]].concat()) },
            },
            Agent::Local => Profile::default(),
            Agent::Custom(c) => Profile { state: c.folders.clone(), keys: [strings(PROVIDERS), c.keys.clone()].concat(), ..Default::default() },
        }
    }
    /// Files named in the user's own command for it. Built-in ones are always found by name.
    pub fn programs(&self) -> Vec<std::path::PathBuf> {
        match self { Agent::Custom(c) => c.command.iter().map(std::path::PathBuf::from).filter(|p| p.is_absolute()).collect(), _ => vec![] }
    }
    /// Whether it can only read its login from behind the sandbox, and so can't save a new one when
    /// the old one runs out. The keychain is one file with all of the user's passwords, so it stays closed.
    fn needs_renewing(&self) -> bool { cfg!(target_os = "macos") && matches!(self, Agent::Claude) }
    /// Have it renew its login out here. It does that by itself when it's asked whether it's signed in,
    /// and only when it's time. That takes a moment and sends no message to a model.
    pub fn renew(&self) { if self.needs_renewing() { quick(&["claude", "auth", "status"], 15); } }
    /// Whether an error means that it's time for that.
    pub fn ran_out(&self, error: &str) -> bool {
        let e = error.to_lowercase();
        self.needs_renewing() && e.contains("save to the keychain") && ["refresh", "login"].iter().any(|s| e.contains(s))
    }
    /// Whether an error means the earlier conversation is gone.
    pub fn forgot(&self, error: &str) -> bool {
        let e = error.to_lowercase();
        ["no conversation found", "conversation not found", "session not found", "no rollout found", "thread not found", "no saved session", "no session found"].iter().any(|s| e.contains(s))
    }

    /// Every Git Bash of a user shares memory with the others, so on Windows it can't start behind
    /// the fence. PowerShell can. Agents that would pick Git Bash are told.
    pub fn with_powershell(&self, mut l: Launch) -> Launch {
        match self {
            Agent::Claude => { l.argv.extend(strings(&["--disallowedTools", "Bash"])); l.env.push(("CLAUDE_CODE_USE_POWERSHELL_TOOL".into(), "1".into())); }
            Agent::OpenCode => l.env.push(("OPENCODE_CONFIG_CONTENT".into(), r#"{"shell":"powershell"}"#.into())),
            _ => {}
        }
        l
    }
    pub fn command(&self, a: &Ask) -> Launch {
        let model = |flag: &str| if a.model.is_empty() || a.model == "default" { vec![] } else { strings(&[flag, a.model]) };
        let resume = |flag: &str| a.session.map(|s| strings(&[flag, s])).unwrap_or_default();
        match self {
            Agent::Claude => Launch {
                argv: [strings(&["claude", "-p", "--output-format", "stream-json", "--verbose", "--include-partial-messages", "--permission-mode", if a.free { "bypassPermissions" } else { "acceptEdits" }]), model("--model"), resume("--resume")].concat(),
                stdin: Some(a.prompt.into()), ..Default::default()
            },
            Agent::Codex => {
                // Sandboxes don't nest, so Codex's own is off when Orson's is on.
                let mode = format!("sandbox_mode=\"{}\"", if a.free { "danger-full-access" } else { "workspace-write" });
                let opts = [strings(&["--json", "--skip-git-repo-check", "-c", &mode, "-c", "approval_policy=\"never\""]), model("-m")].concat();
                let argv = match a.session { Some(s) => [strings(&["codex", "exec", "resume"]), opts, strings(&[s, "-"])].concat(), None => [strings(&["codex", "exec"]), opts, strings(&["-"])].concat() };
                Launch { argv, stdin: Some(a.prompt.into()), ..Default::default() }
            }
            // --standalone keeps the work in this process. The default hands it to a
            // background service, which Orson could neither confine nor stop.
            Agent::OpenCode => Launch { argv: [strings(&["opencode", "run", "--standalone", "--format", "json", "--auto"]), model("--model"), resume("--session"), strings(&["--", a.prompt])].concat(), ..Default::default() },
            // Everything else, the model included, is settled over the protocol.
            Agent::Acp(s) => match s {
                Speaker::Antigravity => Launch { argv: strings(&["agy", "acp"]), ..Default::default() },
                // By default a shared background process does the work, which Orson could
                // neither confine nor stop. Newer versions may not have the option.
                Speaker::Grok => {
                    let own = quick(&["grok", "agent", "--help"], 15).text.contains("--no-leader");
                    Launch { argv: [strings(&["grok", "agent"]), if own { strings(&["--no-leader"]) } else { vec![] }, strings(&["stdio"])].concat(), ..Default::default() }
                }
                Speaker::Muse => Launch { argv: strings(&["muse", "acp"]), env: vec![("MUSE_EXPERIMENTAL_ACP".into(), "on".into())], ..Default::default() },
                Speaker::Devin => Launch { argv: strings(&["devin", "acp"]), ..Default::default() },
                Speaker::Hermes => Launch { argv: vec![a.helper.to_string_lossy().into(), "hermes".into(), a.tmp.join("hermes").to_string_lossy().into()], ..Default::default() },
            },
            Agent::Local => {
                let input = local_agent::Input { endpoint: endpoint(a.model), prompt: a.prompt.into(), session: a.tmp.join("session.json"), context: context_size() };
                Launch { argv: vec![a.helper.to_string_lossy().into(), "local-agent".into()], stdin: Some(serde_json::to_string(&input).unwrap()), ..Default::default() }
            }
            Agent::Custom(c) => Launch {
                argv: c.command.iter().map(|p| if p == "{prompt}" { a.prompt.to_string() } else { p.replace("{model}", a.model) }).collect(),
                // Without a place for it in the command, the prompt goes in as input.
                stdin: (!c.acp && !c.command.iter().any(|p| p == "{prompt}")).then(|| a.prompt.into()),
                env: c.env.clone().into_iter().collect(),
            },
        }
    }

    pub fn read(&self, line: &str, sink: &mut dyn FnMut(Item), out: &mut Result_) {
        // It's one reply, whatever its lines are: they only make sense together, like the ones of a code block.
        if let Agent::Custom(_) = self { let l = strip_ansi(line); push_tail(&mut out.reply, &l); sink(Item::Delta(l + "\n")); return; }
        let Ok(m) = serde_json::from_str::<Value>(line) else { return };
        let kind = m["type"].as_str().unwrap_or_default();
        match self {
            Agent::Claude => {
                if let Some(s) = m["session_id"].as_str() { out.session = Some(s.into()); }
                // Text inside a subagent isn't part of the reply.
                // Neither is what Claude Code says in its place, like that you're signed out. The result repeats that.
                let own = m["parent_tool_use_id"].is_null() && m["message"]["model"] != "<synthetic>";
                match kind {
                    "stream_event" if own => if let Some(t) = m["event"]["delta"]["text"].as_str() { sink(Item::Delta(t.into())); },
                    "assistant" => for c in m["message"]["content"].as_array().into_iter().flatten() {
                        match c["type"].as_str() {
                            Some("text") if own => if let Some(t) = c["text"].as_str().filter(|t| !t.trim().is_empty()) { sink(Item::text(t)); },
                            Some("tool_use") => sink(Item::tool(c["name"].as_str().unwrap_or("tool"), &c["input"], show(&c["input"]), None)),
                            _ => {}
                        }
                    },
                    "result" => {
                        out.cost += m["total_cost_usd"].as_f64().unwrap_or(0.0);
                        out.tokens += sum(&m["usage"], &["input_tokens", "output_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"]);
                        if m["is_error"] == true { out.error = Some(show(if m["result"].is_null() { &m["subtype"] } else { &m["result"] })); }
                    }
                    _ => {}
                }
            }
            Agent::Codex => match kind {
                "thread.started" => out.session = m["thread_id"].as_str().map(String::from),
                "turn.completed" => out.tokens += sum(&m["usage"], &["input_tokens", "output_tokens"]),
                "turn.failed" => out.error = Some(m["error"]["message"].as_str().unwrap_or("The turn failed").into()),
                "error" => out.error = Some(show(&m["message"])),
                "item.completed" => {
                    let i = &m["item"];
                    match i["type"].as_str() {
                        Some("agent_message") => sink(Item::text(show(&i["text"]))),
                        Some("command_execution") => sink(Item::tool("run", i, show(&i["aggregated_output"]), Some(i["exit_code"] == 0))),
                        Some("file_change") => { let paths: Vec<_> = i["changes"].as_array().into_iter().flatten().map(|c| c["path"].clone()).collect(); sink(Item::tool("edit", &json!({ "path": paths }), String::new(), None)) }
                        Some("mcp_tool_call") => sink(Item::tool(i["tool"].as_str().unwrap_or("tool"), &i["arguments"], show(&i["arguments"]), None)),
                        _ => {}
                    }
                }
                _ => {}
            },
            Agent::OpenCode => {
                if let Some(s) = m["sessionID"].as_str() { out.session = Some(s.into()); }
                let p = &m["part"];
                match kind {
                    "text" => if let Some(t) = p["text"].as_str().filter(|t| !t.trim().is_empty()) { sink(Item::text(t)); },
                    "tool_use" => {
                        let s = &p["state"];
                        let body = [&s["output"], &s["error"], &s["input"]].into_iter().find(|v| !v.is_null()).map(show).unwrap_or_default();
                        sink(Item::tool(p["tool"].as_str().unwrap_or("tool"), &s["input"], body, Some(s["status"] != "error")));
                    }
                    "step_finish" => {
                        out.cost += p["cost"].as_f64().unwrap_or(0.0);
                        out.tokens += sum(&p["tokens"], &["input", "output", "reasoning"]) + p["tokens"]["cache"]["read"].as_u64().unwrap_or(0);
                    }
                    "error" => out.error = Some([&m["error"]["data"]["message"], &m["error"]["message"], &m["error"]].into_iter().find(|v| !v.is_null()).map(show).unwrap_or_default()),
                    _ => {}
                }
            }
            Agent::Local => match kind {
                "delta" => sink(Item::Delta(show(&m["text"]))),
                "text" => sink(Item::text(show(&m["text"]))),
                "tool" => sink(Item::tool(m["name"].as_str().unwrap_or("tool"), &m["args"], show(&m["output"]), m["ok"].as_bool())),
                "usage" => { out.session = Some("local".into()); out.tokens += m["tokens"].as_u64().unwrap_or(0) }
                "error" => out.error = Some(show(&m["message"])),
                _ => {}
            },
            Agent::Acp(_) | Agent::Custom(_) => unreachable!("handled elsewhere"),
        }
    }
}

fn first_line(o: &Output) -> Option<String> { strip_ansi(&o.text).lines().map(str::trim).find(|l| !l.is_empty()).map(|l| head(l.trim_start_matches("Error: "), 300).to_string()) }

/// The first two parts of a version, wherever it is in the text.
fn version(s: &str) -> Option<(u32, u32)> {
    s.split(|c: char| !c.is_ascii_digit() && c != '.').find_map(|w| { let mut n = w.split('.').map(str::parse); Some((n.next()?.ok()?, n.next()?.ok()?)) })
}
/// Model names out of a list for people: one per line, perhaps with a bullet and remarks.
fn listed(s: &str) -> Vec<String> {
    strip_ansi(s).lines().filter_map(|l| { let l = l.trim(); l.strip_prefix("* ").or(l.strip_prefix("- ")) }).filter_map(|l| l.split_whitespace().next()).map(String::from).collect()
}
/// Everything a command says. `quick` only keeps the end, and some lists are longer than that.
fn in_full(argv: &[&str], stdin: Option<String>, secs: u64) -> String {
    let (argv, mut text) = (strings(argv), String::new());
    let mut add = |l: &str| { text.push_str(l); text.push('\n'); };
    let mut run = Run::new(&argv, std::path::Path::new(proc::NOWHERE), std::time::Duration::from_secs(secs));
    run.stdin = stdin;
    run.on_line = Some(&mut add);
    proc::run(run);
    text
}
/// The models Codex offers in its own menu. It has others it only uses itself.
fn codex_models(text: &str) -> Vec<Offer> {
    let v = text.find('{').and_then(|i| serde_json::Deserializer::from_str(&text[i..]).into_iter::<Value>().next()?.ok()).unwrap_or_default();
    v["models"].as_array().into_iter().flatten().filter(|m| m["visibility"] == "list")
        .filter_map(|m| Some(Offer::named(m["slug"].as_str()?, m["display_name"].as_str().unwrap_or_default(), m["description"].as_str().unwrap_or_default()))).collect()
}
/// The models Claude Code offers. It answers a greeting with its menu, without a word to a model, and
/// starts nothing of the user's own for it. A version that can't say knows these names at least.
fn claude_models() -> Vec<Offer> {
    let hello = json!({ "type": "control_request", "request_id": "orson", "request": { "subtype": "initialize" } });
    let said = in_full(&["claude", "-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--no-session-persistence", "--safe-mode"], Some(format!("{hello}\n")), 25);
    said.lines().map(models::claude_menu).find(|m| !m.is_empty()).unwrap_or_else(|| ["default", "opus", "sonnet", "haiku", "fable"].map(Offer::new).into())
}
/// Where OpenCode keeps what it knows about models.
fn opencode_file() -> Option<Value> {
    let cache = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| crate::os::home().join(".cache"));
    serde_json::from_reader(std::io::BufReader::new(std::fs::File::open(cache.join("opencode/models.json")).ok()?)).ok()
}
/// Model names out of JSON, whatever it's wrapped in.
fn model_ids(v: &Value) -> Vec<String> {
    match v {
        Value::Array(a) => a.iter().flat_map(|v| match v { Value::String(s) => vec![s.clone()], v => ["id", "slug", "value", "name"].iter().find_map(|k| v[*k].as_str()).filter(|_| v["models"].is_null()).map_or_else(|| model_ids(v), |s| vec![s.into()]) }).collect(),
        Value::Object(o) => o.values().filter(|v| v.is_array() || v.is_object()).flat_map(model_ids).collect(),
        _ => vec![],
    }
}

/// Whether an agent can be used: its models, or the reason it can't and what may help.
fn look(a: &Agent, version_text: &str) -> Result<Vec<Offer>, (String, Option<Need>)> {
    let signed_out = || Err((SIGNED_OUT.to_string(), Some(Need::SignIn)));
    let any = || vec![Offer::new("default")];
    let with_default = |list: Vec<Offer>| [any(), list].concat();
    let plain = |ids: Vec<String>| ids.iter().map(|id| Offer::new(id)).collect::<Vec<_>>();
    // A new version tends to settle an error, but not a slow answer.
    let said = |o: &Output| if o.timed_out { ("Took too long to answer".to_string(), None) } else { (first_line(o).unwrap_or("Didn't answer".into()), Some(Need::Update)) };
    match a {
        Agent::Claude => {
            let r = quick(&["claude", "auth", "status"], 25);
            if serde_json::from_str::<Value>(&r.text).is_ok_and(|v| v["loggedIn"] == true) { Ok(claude_models()) } else { signed_out() }
        }
        Agent::Codex => {
            let r = quick(&["codex", "login", "status"], 25);
            if r.ok() { Ok(with_default(codex_models(&in_full(&["codex", "debug", "models"], None, 25)))) } else if r.text.to_lowercase().contains("not logged in") { signed_out() } else { Err(said(&r)) }
        }
        Agent::OpenCode => {
            let r = quick(&["opencode", "models", "--standalone"], 25);
            if !r.ok() { return Err(said(&r)); }
            let mut list: Vec<Offer> = strip_ansi(&r.text).lines().map(str::trim).filter(|l| l.contains('/') && !l.contains(' ')).map(Offer::new).collect();
            if let Some(file) = opencode_file() { models::opencode_details(&mut list, &file); }
            if list.is_empty() { Err(("No models yet".into(), Some(Need::SignIn))) } else { Ok(list) }
        }
        Agent::Acp(Speaker::Antigravity) => {
            if version(version_text).is_some_and(|v| v < (1, 5)) { return Err(("Orson needs Antigravity 1.5 or newer".into(), Some(Need::Update))); }
            let r = quick(&["agy", "models"], 25);
            let said_no = ["authenticat", "sign in", "log in"].iter().any(|w| r.text.to_lowercase().contains(w));
            if !r.ok() { return if said_no { signed_out() } else { Err(said(&r)) }; }
            // One per line, as an id, a tab and a name.
            let mut list: Vec<Offer> = strip_ansi(&r.text).lines().filter_map(|l| l.split_once('\t')).map(|(id, name)| Offer::named(id.trim(), name.trim(), "")).collect();
            models::by_effort(&mut list);
            Ok(with_default(list))
        }
        Agent::Acp(Speaker::Grok) => {
            let r = quick(&["grok", "models"], 25);
            if r.text.to_lowercase().contains("not authenticated") && std::env::var_os("XAI_API_KEY").is_none() { return signed_out(); }
            if r.ok() { Ok(with_default(plain(listed(&r.text)))) } else { Err(said(&r)) }
        }
        // It can't say whether it's signed in. The first message will tell.
        Agent::Acp(Speaker::Muse) => Ok(any()),
        Agent::Acp(Speaker::Devin) => {
            // It counts being signed out as a success, so go by what it says.
            let r = quick(&["devin", "auth", "status"], 25);
            if std::env::var_os("WINDSURF_API_KEY").is_none() && r.text.to_lowercase().contains("not logged in") { return signed_out(); }
            if !r.ok() { return Err(said(&r)); }
            Ok(with_default(serde_json::from_str(&quick(&["devin", "models", "list", "--format", "json"], 25).text).map(|v| plain(model_ids(&v))).unwrap_or_default()))
        }
        Agent::Acp(Speaker::Hermes) => {
            // Before that, there was no way to run it without its messaging and scheduled jobs.
            if version(version_text).is_some_and(|v| v < (1, 0)) { return Err(("Orson needs Hermes Agent 1.0 or newer".into(), Some(Need::Update))); }
            let r = quick(&["hermes", "status"], 25);
            if !r.ok() { return Err(said(&r)); }
            if strip_ansi(&r.text).lines().any(|l| l.contains("Providers:") && l.contains("none connected")) { return Err(("No models yet".into(), Some(Need::SignIn))); }
            // Which ones takes it a while to say, so that's asked on its own.
            Ok(any())
        }
        Agent::Local | Agent::Custom(_) => Ok(any()),
    }
}

/// The reason given for an agent that has to be signed in to.
pub const SIGNED_OUT: &str = "Not signed in";
fn unready(a: &Agent, why: String, need: Option<Need>, version: Option<String>) -> AgentInfo {
    AgentInfo { id: a.id().into(), name: a.name().into(), ready: false, reason: Some(why), version, models: vec![], about: Default::default(), fix: need.and_then(|n| setup::fix(a, n)) }
}
fn examine(a: &Agent) -> AgentInfo {
    let info = |version, offers: Vec<Offer>| { let (models, about) = describe(&offers, a.name(), false); AgentInfo { id: a.id().into(), name: a.name().into(), ready: true, reason: None, version, models, about, fix: None } };
    let program = match a {
        Agent::Custom(c) => {
            if proc::which(&c.command[0]).is_none() { return unready(a, format!("{} isn't installed", c.command[0]), Some(Need::Install), None); }
            return info(None, if c.models.is_empty() { vec![Offer::new("default")] } else { c.models.iter().map(|m| Offer::new(m)).collect() });
        }
        Agent::Acp(s) => s.program(),
        a => a.id(),
    };
    if cfg!(windows) && matches!(a, Agent::Acp(Speaker::Hermes)) { return unready(a, "Orson can't run it on Windows yet".into(), None, None); }
    let v = quick(&[program, "--version"], 25);
    // A shell says 126 or 127 for a program that isn't there: all that's left of it is what used to start it.
    if v.missing || matches!(v.code, Some(126 | 127)) { return unready(a, "Not installed".into(), Some(Need::Install), None); }
    let version = first_line(&v);
    match look(a, version.as_deref().unwrap_or_default()) { Ok(offers) => info(version, offers), Err((why, need)) => unready(a, why, need, version) }
}
pub fn local_info(local: &LocalInfo) -> AgentInfo {
    let a = Agent::Local;
    let (models, about) = describe(&local.models.iter().map(|m| Offer { note: local::note(&m.id).into(), ..Offer::new(&m.id) }).collect::<Vec<_>>(), a.name(), true);
    if !models.is_empty() { return AgentInfo { id: a.id().into(), name: a.name().into(), ready: true, reason: None, version: None, models, about, fix: None }; }
    if local.ollama == Ollama::Missing { unready(&a, "Install Ollama or LM Studio to run models on this computer".into(), Some(Need::Install), None) } else { unready(&a, "Download a model to start".into(), None, None) }
}
pub fn built_in() -> impl Iterator<Item = &'static str> { BUILT_IN.iter().map(|b| b.0) }
/// One agent as it is right now, other than the local one.
pub fn probe_one(id: &str, data_dir: &Path) -> Result<AgentInfo, String> { Ok(examine(&Agent::find(id, data_dir)?)) }

pub fn probe(local: &LocalInfo, data_dir: &Path) -> Vec<AgentInfo> {
    let mut list: Vec<AgentInfo> = std::thread::scope(|s| {
        let looks: Vec<_> = BUILT_IN.iter().map(|(_, a)| s.spawn(move || if matches!(a, Agent::Local) { local_info(local) } else { examine(a) })).collect();
        looks.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    match customs(data_dir) {
        Ok(c) => list.extend(c.into_iter().map(|c| examine(&Agent::Custom(c)))),
        Err(e) => list.push(AgentInfo { id: "custom".into(), name: "agents.json".into(), ready: false, reason: Some(e), version: None, models: vec![], about: Default::default(), fix: None }),
    }
    list
}

pub fn helper_path() -> PathBuf { std::env::var_os("ORSON_HELPER").map(PathBuf::from).or_else(|| std::env::current_exe().ok()).unwrap_or_default() }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn codex_lists_the_models_its_own_menu_has() {
        // Longer than what `quick` keeps, as the real one can be.
        let long = "x".repeat(400_000);
        let list = serde_json::json!({ "models": [{ "slug": "gpt-a", "visibility": "list", "base_instructions": long }, { "slug": "internal", "visibility": "hide" }, { "slug": "gpt-b", "visibility": "list" }] });
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), format!("a warning\n{list}\n")).unwrap();
        assert_eq!(codex_models(&in_full(&["cat", &file.path().to_string_lossy()], None, 10)).iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["gpt-a", "gpt-b"]);
        assert!(codex_models("error: unrecognized subcommand").is_empty());
    }
    #[test]
    fn agents_that_would_pick_git_bash_are_told_not_to() {
        let start = |a: Agent| a.with_powershell(Launch { argv: vec!["x".into()], stdin: None, env: vec![] });
        let claude = start(Agent::Claude);
        assert_eq!(claude.argv, ["x", "--disallowedTools", "Bash"]);
        assert_eq!(claude.env, [("CLAUDE_CODE_USE_POWERSHELL_TOOL".to_string(), "1".to_string())]);
        let opencode = start(Agent::OpenCode);
        assert_eq!(serde_json::from_str::<serde_json::Value>(&opencode.env[0].1).unwrap()["shell"], "powershell");
        assert!(start(Agent::Codex).env.is_empty());
    }
    #[test]
    fn an_agent_goes_by_the_same_id_everywhere() {
        for (id, a) in &BUILT_IN { assert_eq!(*id, a.id()); }
    }
}
