//! Orson's own agent against a pretend model server that follows a script.
#![cfg(unix)]
mod common;
use common::*;
use orson::types::*;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

/// Answers each chat with the next reply, and keeps what it was asked.
fn server(replies: Vec<Vec<Value>>) -> (String, Arc<Mutex<Vec<Value>>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(vec![]));
    let log = asked.clone();
    std::thread::spawn(move || {
        let mut replies = replies.into_iter();
        for c in l.incoming().flatten() {
            let mut r = BufReader::new(c.try_clone().unwrap());
            let (mut line, mut len) = (String::new(), 0);
            while r.read_line(&mut line).is_ok_and(|n| n > 2) {
                if let Some(v) = line.to_lowercase().strip_prefix("content-length:") { len = v.trim().parse().unwrap(); }
                line.clear();
            }
            let mut body = vec![0; len];
            r.read_exact(&mut body).unwrap();
            log.lock().unwrap().push(serde_json::from_slice(&body).unwrap_or_default());
            let text: String = replies.next().unwrap_or_default().iter().map(|v| format!("{v}\n")).collect();
            let _ = write!(&c, "HTTP/1.1 200 OK\r\ncontent-type: application/x-ndjson\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}", text.len());
        }
    });
    (url, asked)
}
fn say(s: &str) -> Value { json!({ "message": { "content": s }, "done": false }) }
fn tool(name: &str, args: Value) -> Value { json!({ "message": { "content": "", "tool_calls": [{ "function": { "name": name, "arguments": args } }] }, "done": false }) }
fn end() -> Value { json!({ "message": { "content": "" }, "done": true, "prompt_eval_count": 100, "eval_count": 10 }) }

#[test]
fn a_local_model_edits_runs_and_remembers() {
    let (url, asked) = server(vec![
        vec![say("<think>hmm, a secret plan</think>"), tool("read_file", json!({ "path": "answer.txt" })), end()],
        vec![tool("edit_file", json!({ "path": "answer.txt", "old_text": "wrong", "new_text": "right" })), tool("read_file", json!({ "path": "../../orson.db" })), end()],
        // Some small models write the call out instead of making it.
        vec![say("```json\n{\"name\": \"run_command\", "), say("\"arguments\": {\"command\": \"sh check.sh && echo fine\"}}\n```"), end()],
        vec![say("I corrected the answer "), say("and the check passes."), end()],
        vec![say("You asked me to fix it."), end()],
    ]);
    // SAFETY: this is the only test in this program, and nothing has started yet.
    unsafe { std::env::set_var("ORSON_OLLAMA_URL", &url) };
    let a = App::new(&[]);
    let (_, p) = a.repo(FILES);
    let msg = |t: &str| json!({ "text": t, "agent": "local", "model": "ollama/tiny:1b", "access": "write" });
    let id = a.start(&p, "local", "", json!({ "message": msg("Make the check pass") }));
    let t = a.settle(&id);
    assert_eq!((t.turns[0].outcome, t.turns[0].passed, t.turns[0].tokens), (Some(Outcome::Done), Some(true), 440), "{:?}", t.turns[0].error);
    let events = a.events(&id);
    let tools: Vec<(String, bool)> = events.iter().filter(|e| e.kind == Kind::Tool).map(|e| (e.title.clone().unwrap(), e.ok.unwrap())).collect();
    assert_eq!(tools, [("read file · answer.txt".into(), true), ("edit file · answer.txt".into(), true), ("read file · ../../orson.db".into(), false), ("run command · sh check.sh && echo fine".into(), true)]);
    let texts: Vec<_> = events.iter().filter(|e| e.kind == Kind::Text).map(|e| e.body.as_str()).collect();
    assert_eq!(texts, ["I corrected the answer and the check passes."], "thinking and tool calls aren't replies");
    let live: String = a.pushed.lock().unwrap().iter().filter_map(|p| if let Push::Delta { text, .. } = p { Some(text.clone()) } else { None }).collect();
    assert!(live.starts_with("I corrected") && !live.contains("secret"), "{live:?}");

    a.call("send", json!({ "thread": id, "message": msg("What did I ask?") })).unwrap();
    a.settle(&id);
    let asked = asked.lock().unwrap();
    assert_eq!(asked[0]["model"], "tiny:1b");
    assert!(asked[0]["options"]["num_ctx"].as_u64().unwrap() >= 16_384);
    let last = asked.last().unwrap()["messages"].as_array().unwrap();
    assert!(last[1]["content"].as_str().unwrap().contains("Make the check pass"));
    assert_eq!(last.last().unwrap()["content"], "What did I ask?");
}
