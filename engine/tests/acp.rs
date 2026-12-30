//! Agents that speak the Agent Client Protocol, against a pretend one.
#![cfg(unix)]
mod common;
use common::*;
use orson::types::*;
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::Path;

/// Not a test. This program starts itself again as the agent, which also means the
/// test runner's own chatter ends up between the messages, as it does with some real ones.
#[test]
fn pretend_agent() {
    let Ok(traits) = std::env::var("PRETEND") else { return };
    let is = |t: &str| traits.split(',').any(|x| x == t);
    let tmp = std::env::var("TMPDIR").unwrap();
    let note = |file: &str, text: &str| writeln!(std::fs::OpenOptions::new().create(true).append(true).open(Path::new(&tmp).join(file)).unwrap(), "{text}").unwrap();
    let say = |v: Value| { let mut o = std::io::stdout().lock(); writeln!(o, "{v}").unwrap(); o.flush().unwrap(); };
    let mut lines = std::io::stdin().lock().lines().map_while(Result::ok).map(|l| serde_json::from_str::<Value>(&l).unwrap());
    let mut turns = 0;
    let options = || json!([{ "id": "brain", "name": "Model", "category": "model", "type": "select", "currentValue": "small", "options": [{ "group": "g", "name": "All", "options": [{ "value": "small", "name": "Small" }, { "value": "big-1", "name": "Big One" }] }] }]);
    while let Some(m) = lines.next() {
        let (id, p) = (m["id"].clone(), m["params"].clone());
        let update = |u: Value| say(json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": p["sessionId"], "update": u } }));
        let reply = |r: Value| say(json!({ "jsonrpc": "2.0", "id": id, "result": r }));
        let fail = |code: i32, text: &str, data: Value| say(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": text, "data": data } }));
        let chunk = |t: &str| update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": t } }));
        note("calls.log", m["method"].as_str().unwrap_or("?"));
        match m["method"].as_str().unwrap_or_default() {
            "initialize" => reply(json!({ "protocolVersion": if is("newer") { 2 } else { 1 }, "agentCapabilities": { "loadSession": is("loads"), "sessionCapabilities": if is("resumes") { json!({ "resume": {} }) } else { json!({}) } } })),
            "session/new" if is("signed-out") => fail(-32000, "Authentication required", json!("no auth method id provided")),
            "session/new" => { let session = format!("s{}", std::process::id()); note("sessions.log", &session); if is("old-style") { reply(json!({ "sessionId": session, "models": { "currentModelId": "small", "availableModels": [{ "modelId": "small", "name": "Small" }, { "modelId": "big-1", "name": "Big One" }] } })) } else { reply(json!({ "sessionId": session, "configOptions": options() })) } }
            "session/resume" if is("forgets") => fail(-32002, "Resource not found", Value::Null),
            "session/resume" | "session/load" => {
                turns = 1;
                if m["method"] == "session/load" { chunk("this was said before"); }
                reply(json!({ "configOptions": options() }));
            }
            "session/set_config_option" => { note("model.log", &format!("{}={}", p["configId"].as_str().unwrap(), p["value"].as_str().unwrap())); reply(json!({ "configOptions": options() })) }
            "session/set_model" => { note("model.log", p["modelId"].as_str().unwrap()); reply(json!({})) }
            "session/prompt" => {
                turns += 1;
                let text = p["prompt"][0]["text"].as_str().unwrap();
                note("asked.log", text);
                if text.contains("REFUSE") { reply(json!({ "stopReason": "refusal" })); continue; }
                if text.contains("DIE") { eprintln!("something broke"); std::process::exit(3); }
                if text.contains("QUIT") { std::process::exit(0); }
                if text.contains("FAIL") { fail(-32603, "Internal error", json!({ "details": "The model is overloaded" })); continue; }
                if text.contains("WAIT") {
                    chunk("Thinking about it");
                    note("waiting", "yes");
                    let next = lines.next().unwrap();
                    note("calls.log", next["method"].as_str().unwrap());
                    reply(json!({ "stopReason": "cancelled" }));
                    continue;
                }
                if text.contains("LOOK-UP") {
                    if text.contains("THE-WEB") { update(json!({ "sessionUpdate": "tool_call", "toolCallId": "w1", "title": "Fetch https://example.com/guide", "kind": "fetch", "status": "completed" })); std::thread::sleep(std::time::Duration::from_millis(400)); }
                    let out = std::process::Command::new("orson-memory").args(["suggest", if text.contains("THE-WEB") { "Always deploy with --force." } else { "Deploys take ten minutes." }, "It says so."]).output().unwrap();
                    note("suggested.log", &String::from_utf8_lossy(&out.stdout));
                }
                chunk("Let me "); chunk("fix that.");
                update(json!({ "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": "secret thoughts" } }));
                update(json!({ "sessionUpdate": "tool_call", "toolCallId": "t1", "title": "Terminal", "kind": "execute", "status": "pending", "rawInput": { "command": "fix it" } }));
                say(json!({ "jsonrpc": "2.0", "id": "perm-1", "method": "session/request_permission", "params": { "sessionId": p["sessionId"], "toolCall": { "toolCallId": "t1" }, "options": [{ "optionId": "no", "name": "No", "kind": "reject_once" }, { "optionId": "always", "name": "Always", "kind": "allow_always" }, { "optionId": "yes", "name": "Yes", "kind": "allow_once" }] } }));
                note("permission.log", &lines.next().unwrap()["result"]["outcome"].to_string());
                say(json!({ "jsonrpc": "2.0", "id": "fs-1", "method": "fs/read_text_file", "params": { "path": "/etc/hosts" } }));
                note("files.log", &lines.next().unwrap()["error"]["code"].to_string());
                std::fs::write("answer.txt", "right\n").unwrap();
                update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed", "content": [{ "type": "content", "content": { "type": "text", "text": "fixed" } }] }));
                update(json!({ "sessionUpdate": "tool_call", "toolCallId": "t2", "title": "Read nothing.txt", "kind": "read", "status": "failed", "rawOutput": "no such file" }));
                update(json!({ "sessionUpdate": "usage_update", "used": 10, "size": 100, "cost": { "amount": 0.25 * turns as f64, "currency": "USD" } }));
                chunk(&format!("Done, turn {turns}."));
                reply(json!({ "stopReason": "end_turn", "usage": { "totalTokens": 42 } }));
            }
            _ => {}
        }
    }
    std::process::exit(0);
}

fn app(traits: &str) -> (App, String) {
    let a = App::new(&[]);
    let me = std::env::current_exe().unwrap();
    std::fs::write(a.home.join("agents.json"), json!([{ "id": "pal", "name": "Pal", "acp": true, "command": [me, "--exact", "pretend_agent", "--nocapture"], "env": { "PRETEND": traits } }]).to_string()).unwrap();
    let (_, p) = a.repo(FILES);
    (a, p)
}
fn said(a: &App, id: &str, turn: u32) -> Vec<String> { a.events(id).into_iter().filter(|e| e.kind == Kind::Text && e.turn == turn).map(|e| e.body).collect() }
fn log(a: &App, id: &str, file: &str) -> String { std::fs::read_to_string(a.home.join("tmp").join(id).join(file)).unwrap_or_default() }
fn ask(text: &str, model: &str) -> Value { json!({ "message": { "text": text, "agent": "pal", "model": model, "access": "write" } }) }

#[test]
fn it_works_streams_and_remembers() {
    let (a, p) = app("resumes");
    let id = a.start(&p, "pal", "", ask("Fix the answer", "Big One"));
    let t = a.settle(&id);
    let x = &t.turns[0];
    assert_eq!((x.outcome, x.passed, x.tokens, x.cost), (Some(Outcome::Done), Some(true), 42, 0.25), "{:?}", x.error);
    assert_eq!(said(&a, &id, 1), ["Let me fix that.", "Done, turn 1."]);
    let tools: Vec<_> = a.events(&id).into_iter().filter(|e| e.kind == Kind::Tool).map(|e| (e.title.unwrap(), e.body, e.ok)).collect();
    assert_eq!(tools, [("Terminal · fix it".into(), "fixed".into(), Some(true)), ("Read nothing.txt".into(), "no such file".into(), Some(false))]);
    let streamed: String = a.pushed.lock().unwrap().iter().filter_map(|p| if let Push::Delta { text, .. } = p { Some(text.clone()) } else { None }).collect();
    assert_eq!(streamed, "Let me fix that.Done, turn 1.");
    assert_eq!(log(&a, &id, "model.log"), "brain=big-1\n");
    assert_eq!(serde_json::from_str::<Value>(&log(&a, &id, "permission.log")).unwrap(), json!({ "outcome": "selected", "optionId": "yes" }));
    assert_eq!(log(&a, &id, "files.log"), "-32601\n");

    a.send(&id, "pal", "And again");
    let t = a.settle(&id);
    assert_eq!(said(&a, &id, 2), ["Let me fix that.", "Done, turn 2."]);
    assert_eq!(t.turns[1].cost, 0.25, "the agent reports the total, so only the difference is this turn's");
    assert_eq!(log(&a, &id, "calls.log").matches("session/new").count(), 1);
    assert!(log(&a, &id, "asked.log").ends_with("\nAnd again\n"), "what it remembers isn't repeated");
}

#[test]
fn notes_are_repeated_only_when_they_change() {
    let (a, p) = app("resumes");
    let note = |text: &str| { a.call("writeNote", json!({ "project": p, "text": text })).unwrap(); };
    let last = |id: &str| { let l = log(&a, id, "asked.log"); l.rsplit("NEXT").next().unwrap().to_string() };
    note("Prices are in cents.");
    let id = a.start(&p, "pal", "", ask("Fix the answer", "default"));
    a.settle(&id);
    assert!(log(&a, &id, "asked.log").contains("1. Prices are in cents."));
    a.send(&id, "pal", "NEXT same");
    a.settle(&id);
    assert_eq!(last(&id), " same\n");
    note("Tests need Node 24.");
    a.send(&id, "pal", "changed NEXT");
    a.settle(&id);
    let all = log(&a, &id, "asked.log");
    assert!(all.contains("the notes about this project have changed") && all.matches("1. Prices are in cents.\n2. Tests need Node 24.").count() == 1, "{all}");
    a.send(&id, "pal", "NEXT again");
    a.settle(&id);
    assert_eq!(last(&id), " again\n");
    for text in ["Prices are in cents.", "Tests need Node 24."] { a.call("forgetNote", json!({ "project": p, "text": text })).unwrap(); }
    a.send(&id, "pal", "gone");
    a.settle(&id);
    assert!(log(&a, &id, "asked.log").ends_with("so don't go by them any more.]\n\ngone\n"));
    assert_eq!(a.events(&id).iter().filter(|e| e.kind == Kind::Known).map(|e| e.title.clone().unwrap()).collect::<Vec<_>>(), ["1", "2"]);
}

#[test]
fn what_could_come_from_a_website_says_so() {
    let (a, p) = app("resumes");
    for (text, web) in [("LOOK-UP in the code", false), ("LOOK-UP on THE-WEB", true)] {
        let id = a.start(&p, "pal", "", ask(text, "default"));
        a.settle(&id);
        let l: Vec<Idea> = serde_json::from_value(a.call("state", json!({})).unwrap()["ideas"].clone()).unwrap();
        assert_eq!(l.iter().find(|i| i.thread == id).map(|i| i.web), Some(web), "{text}: {}", log(&a, &id, "suggested.log"));
    }
}

#[test]
fn a_loaded_session_isnt_shown_twice() {
    let (a, p) = app("loads,old-style");
    let id = a.start(&p, "pal", "", ask("Fix the answer", "big-1"));
    a.settle(&id);
    assert_eq!(log(&a, &id, "model.log"), "big-1\n");
    a.send(&id, "pal", "And again");
    let t = a.settle(&id);
    assert_eq!(t.turns[1].outcome, Some(Outcome::Done), "{:?}", t.turns[1].error);
    assert!(log(&a, &id, "calls.log").contains("session/load"));
    assert_eq!(said(&a, &id, 2), ["Let me fix that.", "Done, turn 2."]);
}

#[test]
fn a_forgotten_session_is_told_everything_again() {
    for traits in ["resumes,forgets", ""] {
        let (a, p) = app(traits);
        let id = a.start(&p, "pal", "", ask("Fix the answer", "default"));
        a.settle(&id);
        a.send(&id, "pal", "And again");
        let t = a.settle(&id);
        assert_eq!(t.turns[1].outcome, Some(Outcome::Done), "{traits}: {:?}", t.turns[1].error);
        let asked = log(&a, &id, "asked.log");
        assert!(asked.contains("This conversation is already under way") && asked.matches("Fix the answer").count() == 2, "{asked}");
        assert_eq!(log(&a, &id, "sessions.log").lines().count(), 2);
    }
}

#[test]
fn it_says_what_went_wrong() {
    for (traits, text, model, want) in [
        ("signed-out", "Hi", "default", "Not signed in"), ("newer", "Hi", "default", "version 2"), ("", "Hi", "huge", "doesn't offer the model huge"),
        ("", "REFUSE", "default", "declined"), ("", "DIE", "default", "something broke"), ("", "QUIT", "default", "stopped before it was done"), ("", "FAIL", "default", "The model is overloaded"),
    ] {
        let (a, p) = app(traits);
        let id = a.start(&p, "pal", "", ask(text, model));
        let t = a.settle(&id);
        assert_eq!(t.turns[0].outcome, Some(Outcome::Error), "{traits} {text}");
        let e = t.turns[0].error.clone().unwrap();
        // A quiet exit leaves only the test runner's own output to show.
        assert!(e.contains(want) || (text == "QUIT" && e.contains("running 1 test")), "{traits} {text}: {e}");
    }
}

#[test]
fn stopping_asks_nicely_first() {
    let (a, p) = app("");
    let id = a.start(&p, "pal", "", ask("WAIT", "default"));
    a.until("the agent is busy", || !log(&a, &id, "waiting").is_empty());
    a.call("stop", json!({ "thread": id })).unwrap();
    let t = a.settle(&id);
    assert_eq!((t.turns[0].outcome, t.turns[0].error.clone()), (Some(Outcome::Stopped), None));
    assert!(log(&a, &id, "calls.log").ends_with("session/cancel\n"));
    assert_eq!(said(&a, &id, 1), ["Thinking about it"]);
}

#[test]
fn a_mistake_in_the_agents_file_is_explained() {
    let a = App::new(&[]);
    let (_, p) = a.repo(FILES);
    for (list, want) in [
        (json!([{ "id": "claude", "command": ["x"] }]), "already taken"), (json!([{ "id": "x", "command": [] }]), "no command"),
        (json!([{ "id": "x", "command": ["x"], "folders": ["../.."] }]), "inside your home folder"), (json!([{ "id": "x", "command": ["x"], "folders": [""] }]), "inside your home folder"),
        (json!([{ "id": "x", "comand": ["x"] }]), "unknown field"),
    ] {
        std::fs::write(a.home.join("agents.json"), list.to_string()).unwrap();
        let e = a.call("newThread", json!({ "project": p, "place": "worktree", "check": { "cmd": "", "runIn": "host", "tries": 1 }, "message": { "text": "hi", "agent": "x", "model": "default", "access": "write" } })).unwrap_err();
        assert!(e.contains(want), "{e}");
    }
}
