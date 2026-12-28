//! The Agent Client Protocol: one language that Antigravity, Grok, Muse, Devin
//! and dozens of other agents speak. Requests, replies and notifications go
//! back and forth as JSON, one per line.
//!
//! The protocol only lets an agent ask before it acts. It doesn't stop anything,
//! so the sandbox does that, and requests get answered without bothering the user.

use crate::agents::{Item, Result_, clip, show};
use crate::models::Offer;
use crate::proc::{Outbox, Talk, head};
use crate::types::Kind;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Opening a session can mean starting tool servers and refreshing a login.
const PATIENCE: Duration = Duration::from_secs(120);

pub struct Brief<'a> {
    pub name: &'a str,
    /// Without one, this only finds out what models there are.
    pub prompt: &'a str,
    pub model: &'a str,
    /// It may know more models than it lists.
    pub lists_some: bool,
    pub session: Option<&'a str>,
    pub cwd: &'a Path,
    /// Say yes to everything. If not, only to reading, and to edits in this folder.
    pub free: bool,
    /// What to tell the user if the agent isn't signed in.
    pub sign_in: &'a str,
}

#[derive(Clone, Copy, PartialEq)]
enum Stage { Greeting, Opening, Reopening, Choosing { sure: bool }, Working, Over }

#[derive(Default)]
struct Call { id: String, title: String, input: Value, content: Value, output: Value, kind: String }

pub struct Client<'a> {
    brief: Brief<'a>,
    sink: &'a mut dyn FnMut(Item),
    out: &'a mut Result_,
    stage: Stage,
    since: Instant,
    /// The last request sent. Only one is ever outstanding.
    asked: u64,
    session: String,
    text: String,
    message: Option<String>,
    calls: Vec<Call>,
    cancelled: bool,
}

/// What went wrong, in whichever of its fields the agent put it.
fn reason(e: &Value) -> String {
    let main = e["message"].as_str().unwrap_or("Unknown error").trim();
    let more = [&e["data"], &e["data"]["message"], &e["data"]["details"], &e["data"]["error"]].into_iter().find_map(|v| v.as_str()).unwrap_or_default().trim();
    if more.is_empty() || main.contains(more) { main.into() } else if main.is_empty() || main == "Internal error" { more.into() } else { format!("{main}: {more}") }
}
/// Whether an error means the user has to sign in, in the words agents use for it.
pub fn signed_out(error: &str) -> bool {
    let text = error.to_lowercase();
    ["authentication required", "not authenticated", "not logged in", "not signed in", "please log in", "please sign in", "unauthenticated", "not connected to any ai provider"].iter().any(|s| text.contains(s))
}
/// One way of picking a model: the option to set, or None for how it was done before
/// the protocol had options, then the current choice, then every (id, name, description).
struct Picker { option: Option<String>, current: String, all: Vec<(String, String, String)> }
impl Picker { fn offers(&self) -> Vec<Offer> { self.all.iter().map(|(id, name, note)| Offer::named(id, name, note)).collect() } }
fn pickers(r: &Value) -> Vec<Picker> {
    let pair = |v: &Value, id: &str| Some((v[id].as_str()?.to_string(), v["name"].as_str().unwrap_or_default().to_string(), v["description"].as_str().unwrap_or_default().to_string()));
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let new = r["configOptions"].as_array().into_iter().flatten().find(|o| o["category"] == "model" || o["id"] == "model").map(|o| {
        let all = o["options"].as_array().into_iter().flatten().flat_map(|v| match v["options"].as_array() { Some(group) => group.iter().collect(), None => vec![v] });
        Picker { option: Some(text(&o["id"])), current: text(&o["currentValue"]), all: all.filter_map(|v| pair(v, "value")).collect() }
    });
    let m = &r["models"];
    let old = Picker { option: None, current: text(&m["currentModelId"]), all: m["availableModels"].as_array().into_iter().flatten().filter_map(|v| pair(v, "modelId")).collect() };
    new.into_iter().chain([old]).filter(|p| !p.all.is_empty()).collect()
}

impl<'a> Client<'a> {
    pub fn new(brief: Brief<'a>, sink: &'a mut dyn FnMut(Item), out: &'a mut Result_) -> Self {
        Client { brief, sink, out, stage: Stage::Greeting, since: Instant::now(), asked: 0, session: String::new(), text: String::new(), message: None, calls: vec![], cancelled: false }
    }
    fn send(to: &Outbox, v: Value) { let _ = to.send(format!("{v}\n")); }
    fn request(&mut self, to: &Outbox, stage: Stage, method: &str, params: Value) {
        self.asked += 1;
        self.stage = stage;
        Self::send(to, json!({ "jsonrpc": "2.0", "id": self.asked, "method": method, "params": params }));
    }
    fn fail(&mut self, why: String) -> bool { self.flush(); self.out.error = Some(why); self.stage = Stage::Over; true }

    fn open(&mut self, to: &Outbox, caps: &Value) {
        let mut p = json!({ "cwd": self.brief.cwd, "mcpServers": [] });
        let Some(old) = self.brief.session else { return self.request(to, Stage::Opening, "session/new", p) };
        self.session = old.into();
        p["sessionId"] = old.into();
        // Resuming is better, because loading repeats the whole conversation first.
        if !caps["sessionCapabilities"]["resume"].is_null() { self.request(to, Stage::Reopening, "session/resume", p) }
        else if caps["loadSession"] == true { self.request(to, Stage::Reopening, "session/load", p) }
        else { self.out.lost = true; self.fail("It can't continue an earlier conversation".into()); }
    }
    fn choose(&mut self, to: &Outbox, opened: &Value) -> bool {
        let pickers = pickers(opened);
        self.out.models = pickers.first().map(Picker::offers).unwrap_or_default();
        if self.brief.prompt.is_empty() { self.stage = Stage::Over; return true; }
        let want = self.brief.model;
        if want.is_empty() || want == "default" || pickers.iter().any(|p| p.current == want) { self.prompt(to); return false; }
        let same: [fn(&(String, String, String), &str) -> bool; 2] = [|m, w| m.0 == w, |m, w| m.0.eq_ignore_ascii_case(w) || m.1.eq_ignore_ascii_case(w)];
        let found = same.iter().find_map(|same| pickers.iter().find_map(|p| Some((p.option.clone(), p.all.iter().find(|m| same(m, want))?.0.clone()))));
        let sure = Stage::Choosing { sure: true };
        match found {
            Some((Some(option), id)) => self.request(to, sure, "session/set_config_option", json!({ "sessionId": self.session, "configId": option, "value": id })),
            Some((None, id)) => self.request(to, sure, "session/set_model", json!({ "sessionId": self.session, "modelId": id })),
            // Some leave the list out when resuming. They may still know the usual option.
            None if pickers.is_empty() => self.request(to, Stage::Choosing { sure: false }, "session/set_config_option", json!({ "sessionId": self.session, "configId": "model", "value": want })),
            None if self.brief.lists_some && let Some(option) = pickers.iter().find_map(|p| p.option.clone()) => self.request(to, sure, "session/set_config_option", json!({ "sessionId": self.session, "configId": option, "value": want })),
            None => return self.fail(format!("{} doesn't offer the model {want}", self.brief.name)),
        }
        false
    }
    fn prompt(&mut self, to: &Outbox) {
        let p = json!({ "sessionId": self.session, "prompt": [{ "type": "text", "text": self.brief.prompt }] });
        self.request(to, Stage::Working, "session/prompt", p);
    }

    fn reply(&mut self, m: &Value, to: &Outbox) -> bool {
        if m["id"] != self.asked { return false; }
        let (e, r) = (&m["error"], &m["result"]);
        if !e.is_null() && self.cancelled { self.flush(); self.stage = Stage::Over; return true; }
        // Hermes says it in its answer, and then that something went wrong.
        if !e.is_null() && signed_out(&self.text) && self.text.contains("AI provider") { self.text.clear(); return self.fail(format!("Not signed in. {}", self.brief.sign_in)); }
        if !e.is_null() && (e["code"] == -32000 || signed_out(&reason(e))) { return self.fail(format!("Not signed in. {}", self.brief.sign_in)); }
        match self.stage {
            _ if self.stage == (Stage::Choosing { sure: false }) && !e.is_null() => {
                (self.sink)(Item::Event { kind: Kind::Note, title: None, body: format!("{} doesn't let Orson choose its model, so it's using its own setting.", self.brief.name), ok: None });
                self.prompt(to);
                false
            }
            Stage::Reopening if !e.is_null() => { self.out.lost = true; self.fail(reason(e)) }
            _ if !e.is_null() => {
                let why = reason(e);
                // A name out of its code says nothing to anyone. It has usually explained itself by then.
                let why = if why.contains(' ') || why.is_empty() { why } else { format!("{} couldn't finish this ({})", self.brief.name, why.replace('_', " ")) };
                self.fail(why)
            }
            Stage::Greeting => match r["protocolVersion"].as_u64() {
                Some(1) => { self.open(to, &r["agentCapabilities"]); self.stage == Stage::Over }
                v => self.fail(format!("{} speaks version {} of the Agent Client Protocol, and Orson speaks version 1", self.brief.name, v.map_or("an unknown".into(), |v| v.to_string()))),
            },
            Stage::Opening | Stage::Reopening => {
                if let Some(s) = r["sessionId"].as_str() { self.session = s.into(); }
                if self.session.is_empty() { return self.fail(format!("{} didn't open a session", self.brief.name)); }
                self.out.session = Some(self.session.clone());
                self.choose(to, r)
            }
            Stage::Choosing { .. } => { self.prompt(to); false }
            Stage::Working => {
                self.flush();
                for c in std::mem::take(&mut self.calls) { self.show(c, None); }
                let u = if r["usage"].is_object() { &r["usage"] } else { &r["_meta"]["usage"] };
                self.out.tokens += u["totalTokens"].as_u64().unwrap_or_else(|| ["inputTokens", "outputTokens"].iter().filter_map(|k| u[*k].as_u64()).sum());
                let stopped = match r["stopReason"].as_str().unwrap_or("end_turn") {
                    "max_tokens" => Some("It ran out of room for its answer".into()),
                    "max_turn_requests" => Some("It reached its own limit on steps".into()),
                    "refusal" => Some("It declined to do this".into()),
                    // Nobody here cancelled, so something on its side did.
                    "cancelled" if !self.cancelled => Some(format!("{} stopped by itself", self.brief.name)),
                    _ => None,
                };
                self.out.error = stopped;
                self.stage = Stage::Over;
                true
            }
            Stage::Over => true,
        }
    }

    fn flush(&mut self) {
        let text = std::mem::take(&mut self.text);
        if !text.trim().is_empty() { (self.sink)(Item::Event { kind: Kind::Text, title: None, body: text.trim().into(), ok: None }); }
    }
    fn show(&mut self, c: Call, ok: Option<bool>) {
        let mut parts = vec![];
        for v in c.content.as_array().into_iter().flatten() {
            match v["type"].as_str() {
                Some("content") => if let Some(t) = v["content"]["text"].as_str() { parts.push(t.to_string()); },
                Some("diff") => parts.push(format!("Edited {}", v["path"].as_str().unwrap_or("a file"))),
                _ => {}
            }
        }
        let mut body = parts.join("\n");
        if body.trim().is_empty() { body = [&c.output["output"], &c.output["stdout"], &c.output, &c.input].into_iter().find(|v| !v.is_null()).map(show).unwrap_or_default(); }
        let first = |s: &str| head(s.trim().lines().next().unwrap_or_default(), 200).to_string();
        let cmd = match &c.input["command"] { Value::Array(a) => a.iter().map(show).collect::<Vec<_>>().join(" "), v => v.as_str().unwrap_or_default().into() };
        let (title, cmd) = (first(&c.title), first(&cmd));
        let title = if title.is_empty() { if c.kind.is_empty() { "tool".into() } else { c.kind } } else { title };
        let title = if cmd.is_empty() || title.contains(&cmd) { title } else { format!("{title} · {cmd}") };
        (self.sink)(Item::Event { kind: Kind::Tool, title: Some(title), body: clip(body.trim()), ok });
    }
    fn update(&mut self, p: &Value) {
        let u = &p["update"];
        // Some only know their models a moment after opening.
        if u["sessionUpdate"] == "config_option_update" && let Some(p) = pickers(u).first() { self.out.models = p.offers(); }
        // Loading a session repeats it, and nobody wants to read that twice.
        if self.stage != Stage::Working || (p["sessionId"].is_string() && p["sessionId"] != *self.session) { return; }
        match u["sessionUpdate"].as_str().unwrap_or_default() {
            "agent_message_chunk" => {
                let id = u["messageId"].as_str().map(String::from);
                if id != self.message { self.flush(); self.message = id; }
                if let Some(t) = u["content"]["text"].as_str().filter(|t| !t.is_empty()) { self.text += t; (self.sink)(Item::Delta(t.into())); }
            }
            "tool_call" | "tool_call_update" => {
                self.flush();
                let id = u["toolCallId"].as_str().unwrap_or_default();
                let i = self.calls.iter().position(|c| c.id == id).unwrap_or_else(|| { self.calls.push(Call { id: id.into(), ..Default::default() }); self.calls.len() - 1 });
                let c = &mut self.calls[i];
                // An update only carries what changed.
                if let Some(t) = u["title"].as_str().filter(|t| !t.trim().is_empty()) { c.title = t.into(); }
                if let Some(k) = u["kind"].as_str() { c.kind = k.into(); }
                for (to, from) in [(&mut c.input, &u["rawInput"]), (&mut c.output, &u["rawOutput"]), (&mut c.content, &u["content"])] { if !from.is_null() { *to = from.clone(); } }
                match u["status"].as_str() {
                    Some("completed") => { let c = self.calls.remove(i); self.show(c, Some(true)) }
                    Some("failed") => { let c = self.calls.remove(i); self.show(c, Some(false)) }
                    _ => {}
                }
            }
            "usage_update" => if u["cost"]["currency"] == "USD" && let Some(c) = u["cost"]["amount"].as_f64() { self.out.spent = Some(c); },
            _ => {}
        }
    }

    fn allowed(&self, call: &Value) -> bool {
        if self.brief.free { return true; }
        let known = self.calls.iter().find(|c| call["toolCallId"] == *c.id).map(|c| c.kind.as_str());
        match call["kind"].as_str().or(known).unwrap_or_default() {
            "read" | "search" | "think" => true,
            "edit" => {
                let at: Vec<PathBuf> = call["locations"].as_array().into_iter().flatten().chain(call["content"].as_array().into_iter().flatten()).filter_map(|l| l["path"].as_str()).map(PathBuf::from).collect();
                !at.is_empty() && at.iter().all(|p| p.starts_with(self.brief.cwd) && !p.components().any(|c| c.as_os_str() == ".." || c.as_os_str() == ".git"))
            }
            _ => false,
        }
    }
    /// Something the agent wants from us.
    fn answer(&mut self, m: &Value, to: &Outbox) {
        if m["method"] != "session/request_permission" {
            return Self::send(to, json!({ "jsonrpc": "2.0", "id": m["id"], "error": { "code": -32601, "message": "Orson doesn't offer this" } }));
        }
        let yes = self.allowed(&m["params"]["toolCall"]);
        let kinds = if yes { ["allow_once", "allow_always"] } else { ["reject_once", "reject_always"] };
        let options = m["params"]["options"].as_array().cloned().unwrap_or_default();
        let pick = kinds.iter().find_map(|k| options.iter().find(|o| o["kind"] == *k)).map(|o| o["optionId"].clone()).filter(|_| !self.cancelled);
        let outcome = match pick { Some(id) => json!({ "outcome": "selected", "optionId": id }), None => json!({ "outcome": "cancelled" }) };
        Self::send(to, json!({ "jsonrpc": "2.0", "id": m["id"], "result": { "outcome": outcome } }));
    }
}

impl Talk for Client<'_> {
    fn start(&mut self, to: &Outbox) {
        let caps = json!({ "fs": { "readTextFile": false, "writeTextFile": false }, "terminal": false });
        self.request(to, Stage::Greeting, "initialize", json!({ "protocolVersion": 1, "clientCapabilities": caps, "clientInfo": { "name": "orson-code", "title": "Orson Code", "version": env!("CARGO_PKG_VERSION") } }));
    }
    fn line(&mut self, line: &str, to: &Outbox) -> bool {
        // Some agents also print the odd plain message here.
        let Ok(m) = serde_json::from_str::<Value>(line) else { return false };
        match (m["method"].as_str(), m["id"].is_null()) {
            (Some(_), false) => { self.answer(&m, to); false }
            (Some("session/update"), true) => { self.update(&m["params"]); false }
            (None, false) => self.reply(&m, to),
            _ => false,
        }
    }
    fn tick(&mut self) -> bool {
        if matches!(self.stage, Stage::Working | Stage::Over) || self.since.elapsed() < PATIENCE { return false; }
        let why = format!("{} didn't get ready within two minutes", self.brief.name);
        self.fail(why)
    }
    fn cancel(&mut self, to: &Outbox) -> bool {
        self.cancelled = true;
        if self.stage != Stage::Working { return false; }
        Self::send(to, json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": self.session } }));
        true
    }
}
