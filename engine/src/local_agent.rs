//! Orson's own agent, for models running on this computer. It runs as a
//! separate process so it can be confined and stopped exactly like the others.
//!
//! Small models lose the thread when given a long system prompt and dozens of
//! tools, so this has a short one and four.

use crate::local::{Endpoint, post_lines};
use crate::proc::{self, Run, head, tail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

#[derive(Serialize, Deserialize)]
pub struct Input { pub endpoint: Endpoint, pub prompt: String, pub session: PathBuf, pub context: usize }
#[derive(Clone, Serialize, Deserialize)]
struct Call { id: String, name: String, args: Map<String, Value> }
#[derive(Clone, Serialize, Deserialize)]
struct Msg { role: String, content: String, #[serde(default)] calls: Vec<Call>, #[serde(default)] call_id: String, #[serde(default)] tool: String }

const SYSTEM: &str = "You are a careful programmer working in a project folder, talking with the person who owns it. Use the tools to look at the code, make changes, and run commands to check them. Read a file before you edit it. Make the smallest change that does the job. If you're only asked a question, look at what you need and answer it without changing anything. When you're finished, reply in a sentence or two with no tool call.";
const MAX_STEPS: usize = 60;
const TOOLS: [(&str, &str, &[(&str, &str)]); 4] = [
    ("read_file", "Read a file.", &[("path", "Path relative to the project root")]),
    ("write_file", "Create a file, or replace all of its contents.", &[("path", "Path relative to the project root"), ("content", "The complete new contents")]),
    ("edit_file", "Replace one exact piece of text in a file.", &[("path", "Path relative to the project root"), ("old_text", "Text to replace, copied exactly from the file"), ("new_text", "What to put in its place")]),
    ("run_command", if cfg!(windows) { "Run a command with Windows' cmd.exe in the project root and see its output." } else { "Run a shell command in the project root and see its output." }, &[("command", "The command")]),
];

fn emit(v: Value) { let mut o = std::io::stdout().lock(); let _ = writeln!(o, "{v}"); let _ = o.flush(); }

fn sh(cwd: &Path, command: &str) -> (bool, String) {
    let r = proc::run(Run::new(&crate::os::shell(command), cwd, Duration::from_secs(180)));
    let text = proc::strip_ansi(r.text.trim());
    let end = if r.timed_out { "stopped after 3 minutes".into() } else { r.code.map_or("killed".into(), |c| format!("exit code {c}")) };
    (r.ok(), format!("{}\n[{end}]", if text.is_empty() { "(no output)" } else { &text }))
}
fn file_at(cwd: &Path, args: &Map<String, Value>) -> Result<PathBuf, String> {
    let p = args.get("path").and_then(Value::as_str).filter(|p| !p.is_empty()).ok_or("path is required")?;
    let path = Path::new(p);
    let rel = path.strip_prefix(cwd).unwrap_or(path);
    if rel.is_absolute() || rel.components().any(|c| c == Component::ParentDir) { return Err(format!("Use a path inside the project, like src/file.js. Got {p}")); }
    Ok(cwd.join(rel))
}
fn use_tool(cwd: &Path, c: &Call) -> Result<(bool, String), String> {
    let arg = |k: &str| c.args.get(k).and_then(Value::as_str);
    let read = |p: &Path| std::fs::read_to_string(p).map_err(|e| format!("Couldn't read {}: {e}", arg("path").unwrap_or_default()));
    let write = |p: &Path, s: &str| {
        if let Some(d) = p.parent() { std::fs::create_dir_all(d).map_err(|e| e.to_string())?; }
        std::fs::write(p, s).map_err(|e| format!("Couldn't write {}: {e}", arg("path").unwrap_or_default()))
    };
    match c.name.as_str() {
        "read_file" => Ok((true, read(&file_at(cwd, &c.args)?)?)),
        "write_file" => { write(&file_at(cwd, &c.args)?, arg("content").ok_or("content is required")?)?; Ok((true, format!("Wrote {}", arg("path").unwrap_or_default()))) }
        "edit_file" => {
            let file = file_at(cwd, &c.args)?;
            let (text, old) = (read(&file)?, arg("old_text").unwrap_or_default());
            match if old.is_empty() { 0 } else { text.matches(old).count() } {
                1 => { write(&file, &text.replacen(old, arg("new_text").unwrap_or_default(), 1))?; Ok((true, format!("Edited {}", arg("path").unwrap_or_default()))) }
                0 => Err(format!("old_text was not found. The file is:\n{text}")),
                n => Err(format!("old_text appears {n} times. Include more surrounding lines so it matches once.")),
            }
        }
        "run_command" => Ok(sh(cwd, arg("command").ok_or("command is required")?)),
        other => Err(format!("There is no tool called {other}. Use one of: {}", TOOLS.map(|t| t.0).join(", "))),
    }
}

/// Send text on as it arrives, leaving out <think> blocks.
#[derive(Default)]
struct Writer { all: String, sent: usize }
impl Writer {
    fn add(&mut self, s: &str) {
        self.all.push_str(s);
        let shown = self.shown();
        // Hold back a little that might be the start of a tag.
        let safe = head(&shown, shown.len().saturating_sub(8)).to_string();
        // A small model writing a tool call out as text shouldn't stream it as a reply.
        if safe.trim_start().starts_with(['{', '`', '<']) { return; }
        if safe.len() > self.sent && shown.is_char_boundary(self.sent) { emit(json!({ "type": "delta", "text": &safe[self.sent..] })); self.sent = safe.len(); }
    }
    fn shown(&self) -> String {
        let (mut out, mut rest) = (String::new(), self.all.as_str());
        while let Some(i) = rest.find("<think>") {
            out += &rest[..i];
            match rest[i..].find("</think>") { Some(j) => rest = &rest[i + j + 8..], None => return out }
        }
        out + rest
    }
}

fn chat(o: &Input, messages: &[Msg]) -> Result<(String, Vec<Call>, u64), String> {
    let ollama = o.endpoint.ollama;
    let wire: Vec<Value> = messages.iter().map(|m| {
        let mut v = json!({ "role": m.role, "content": m.content });
        if !m.calls.is_empty() {
            v["tool_calls"] = m.calls.iter().map(|c| if ollama { json!({ "function": { "name": c.name, "arguments": c.args } }) } else { json!({ "id": c.id, "type": "function", "function": { "name": c.name, "arguments": Value::Object(c.args.clone()).to_string() } }) }).collect();
        }
        if m.role == "tool" { if ollama { v["tool_name"] = json!(m.tool); } else { v["tool_call_id"] = json!(m.call_id); } }
        v
    }).collect();
    let tools: Vec<Value> = TOOLS.iter().map(|(name, about, props)| json!({ "type": "function", "function": { "name": name, "description": about, "parameters": {
        "type": "object", "required": props.iter().map(|p| p.0).collect::<Vec<_>>(),
        "properties": props.iter().map(|(k, d)| (k.to_string(), json!({ "type": "string", "description": d }))).collect::<Map<_, _>>(),
    } } })).collect();
    let mut body = json!({ "model": o.endpoint.model, "messages": wire, "tools": tools, "stream": true });
    if ollama { body["options"] = json!({ "num_ctx": o.context, "temperature": 0.2 }); body["keep_alive"] = json!("3m"); } else { body["temperature"] = json!(0.2); body["stream_options"] = json!({ "include_usage": true }); }

    let mut text = Writer::default();
    let mut calls: Vec<Call> = vec![];
    let mut parts: Vec<(String, String, String)> = vec![];
    let mut tokens = 0;
    let url = format!("{}{}", o.endpoint.base, if ollama { "/api/chat" } else { "/chat/completions" });
    post_lines(&url, &body, |l| {
        let data = if ollama { l } else { match l.strip_prefix("data:") { Some(d) if d.trim() != "[DONE]" => d.trim(), _ => return Ok(()) } };
        let m: Value = serde_json::from_str(data).map_err(|e| format!("The model server sent something unreadable: {e}"))?;
        if !m["error"].is_null() { return Err(m["error"]["message"].as_str().or(m["error"].as_str()).unwrap_or("The model server failed").into()); }
        if ollama {
            text.add(m["message"]["content"].as_str().unwrap_or_default());
            for c in m["message"]["tool_calls"].as_array().into_iter().flatten() {
                calls.push(Call { id: String::new(), name: c["function"]["name"].as_str().unwrap_or_default().into(), args: c["function"]["arguments"].as_object().cloned().unwrap_or_default() });
            }
            if m["done"] == true { tokens = m["prompt_eval_count"].as_u64().unwrap_or(0) + m["eval_count"].as_u64().unwrap_or(0); }
        } else {
            tokens = m["usage"]["total_tokens"].as_u64().unwrap_or(tokens);
            let d = &m["choices"][0]["delta"];
            text.add(d["content"].as_str().unwrap_or_default());
            for c in d["tool_calls"].as_array().into_iter().flatten() {
                let i = c["index"].as_u64().unwrap_or(0) as usize;
                if parts.len() <= i { parts.resize(i + 1, Default::default()); }
                let p = &mut parts[i];
                if let Some(id) = c["id"].as_str() { p.0 = id.into(); }
                p.1 += c["function"]["name"].as_str().unwrap_or_default();
                p.2 += c["function"]["arguments"].as_str().unwrap_or_default();
            }
        }
        Ok(())
    })?;
    for (i, (id, name, args)) in parts.into_iter().enumerate() {
        calls.push(Call { id: if id.is_empty() { format!("call_{i}") } else { id }, name, args: serde_json::from_str(&args).unwrap_or_default() });
    }
    let mut content = text.shown().trim().to_string();
    if calls.is_empty() { calls = calls_in_text(&content); if !calls.is_empty() { content.clear(); } }
    Ok((content, calls, tokens))
}

/// Some small models write the tool call out as text instead of making it.
fn calls_in_text(text: &str) -> Vec<Call> {
    let mut blocks = vec![];
    for (open, close) in [("<tool_call>", "</tool_call>"), ("```json", "```"), ("```", "```")] {
        let mut rest = text;
        while let Some(i) = rest.find(open) {
            let after = &rest[i + open.len()..];
            let Some(j) = after.find(close) else { break };
            blocks.push(after[..j].trim());
            rest = &after[j + close.len()..];
        }
        if !blocks.is_empty() { break; }
    }
    if blocks.is_empty() { blocks.push(text.trim()); }
    blocks.iter().filter_map(|b| {
        let v: Value = serde_json::from_str(b).ok()?;
        let name = v["name"].as_str().filter(|n| TOOLS.iter().any(|t| t.0 == *n))?;
        Some(Call { id: "text".into(), name: name.into(), args: v["arguments"].as_object().or(v["parameters"].as_object()).cloned().unwrap_or_default() })
    }).collect()
}

/// Drop old tool output before the model server silently drops the task itself.
fn fit(messages: &mut Vec<Msg>, context: usize) {
    let size = |m: &[Msg]| m.iter().map(|m| m.content.len() + m.calls.iter().map(|c| c.args.values().map(|v| v.as_str().map_or(8, str::len)).sum::<usize>()).sum::<usize>()).sum::<usize>() * 2 / 7;
    for i in 2..messages.len().saturating_sub(4) {
        if size(messages) <= context * 7 / 10 { return; }
        let m = &mut messages[i];
        if m.role == "tool" && m.content.len() > 200 { m.content = "(old output removed to save space; run it again if you need it)".into(); }
        for c in &mut m.calls { for v in c.args.values_mut() { if v.as_str().is_some_and(|s| s.len() > 200) { *v = json!("(removed to save space)"); } } }
    }
    // Still too much, so forget the oldest exchanges. The first message stays, since it sets the task.
    while size(messages) > context * 7 / 10 && let Some(next) = messages.iter().skip(3).position(|m| m.role == "user") { messages.drain(2..next + 3); }
}

pub fn main() {
    let mut raw = String::new();
    let _ = std::io::stdin().read_to_string(&mut raw);
    let r = serde_json::from_str::<Input>(&raw).map_err(|e| e.to_string()).and_then(|o| work(&o));
    if let Err(e) = r { emit(json!({ "type": "error", "message": e })); }
}
fn work(o: &Input) -> Result<(), String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let mut messages: Vec<Msg> = std::fs::read_to_string(&o.session).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    // Stopped between a tool call and its result, which some servers refuse to continue from.
    while messages.last().is_some_and(|m| !m.calls.is_empty()) { messages.pop(); }
    let msg = |role: &str, content: String| Msg { role: role.into(), content, calls: vec![], call_id: String::new(), tool: String::new() };
    if messages.is_empty() {
        messages.push(msg("system", SYSTEM.into()));
        let (_, files) = sh(&cwd, "git ls-files | head -150");
        messages.push(msg("user", format!("{}\n\nFiles in the project:\n{}", o.prompt, files.rsplit_once('\n').map_or("", |f| f.0))));
    } else { messages.push(msg("user", o.prompt.clone())); }

    // Roughly a quarter of the context for any one result.
    let clip = |s: &str| if s.len() <= o.context { s.to_string() } else { format!("{}\n... {} characters left out ...\n{}", head(s, o.context / 2), s.len() - o.context, tail(s, o.context / 2)) };
    let save = |m: &[Msg]| { let _ = std::fs::write(&o.session, serde_json::to_string(m).unwrap()); };
    let mut seen: HashMap<String, u32> = HashMap::new();
    for step in 0..MAX_STEPS {
        fit(&mut messages, o.context);
        let (content, calls, tokens) = chat(o, &messages)?;
        emit(json!({ "type": "usage", "tokens": tokens }));
        let said = !content.is_empty();
        if said { emit(json!({ "type": "text", "text": content })); }
        messages.push(Msg { calls: calls.clone(), ..msg("assistant", content) });
        save(&messages);
        if calls.is_empty() { return if said || step > 0 { Ok(()) } else { Err("The model answered with nothing. Try again, or pick a larger model.".into()) }; }
        for c in &calls {
            let times = seen.entry(json!([c.name, c.args]).to_string()).and_modify(|n| *n += 1).or_insert(1);
            let (ok, mut text) = use_tool(&cwd, c).unwrap_or_else(|e| (false, e));
            if *times > 2 { text += "\nYou have already done exactly this. Try something different, or finish."; }
            let text = clip(&text);
            emit(json!({ "type": "tool", "name": c.name, "args": c.args, "ok": ok, "output": text }));
            messages.push(Msg { call_id: c.id.clone(), tool: c.name.clone(), ..msg("tool", text) });
            if *times > 5 { save(&messages); return Err("The model got stuck repeating the same step.".into()); }
        }
        save(&messages);
    }
    Err(format!("Stopped after {MAX_STEPS} steps without finishing."))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_long_conversation_keeps_its_task_and_its_newest_part() {
        let msg = |role: &str, content: &str| Msg { role: role.into(), content: content.into(), calls: vec![], call_id: String::new(), tool: String::new() };
        let mut m = vec![msg("system", "rules"), msg("user", "the task")];
        for i in 0..40 { m.extend([msg("assistant", &"reply ".repeat(200)), msg("user", &format!("message {i} {}", "word ".repeat(200)))]); }
        fit(&mut m, 16_384);
        assert!(m.iter().map(|m| m.content.len()).sum::<usize>() < 45_000);
        assert_eq!((m[0].content.as_str(), m[1].content.as_str(), m[2].role.as_str()), ("rules", "the task", "user"));
        assert!(m.last().unwrap().content.starts_with("message 39"));
    }
}
