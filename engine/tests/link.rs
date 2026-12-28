//! The app and the `orson` command share one engine through a socket.
#![cfg(unix)]
mod common;
use common::*;
use orson::link::{self, Guests, Link, News};
use orson::types::*;
use orson::{Engine, link::Door};
use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Host { engine: Arc<Engine>, home: PathBuf, left: Arc<AtomicBool>, _door: Door, _dir: tempfile::TempDir }
impl Drop for Host { fn drop(&mut self) { self.engine.stop_all(); soon("everything stops", || self.engine.busy() == 0); } }
fn host(app: bool, agents: Value) -> Host {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    std::fs::write(home.join("agents.json"), agents.to_string()).unwrap();
    let (guests, left) = (Guests::default(), Arc::new(AtomicBool::new(false)));
    let (to, l) = (guests.clone(), left.clone());
    let engine = Engine::start(home.clone(), env!("CARGO_BIN_EXE_orson-helper").into(), Arc::new(move |p| to.tell(&p))).unwrap();
    let door = link::open(&engine, &home, &guests, app, move || l.store(true, Ordering::SeqCst)).unwrap();
    Host { engine, home, left, _door: door, _dir: dir }
}
type Heard = Arc<Mutex<Vec<News>>>;
fn guest(h: &Host) -> (Link, Heard) { let heard = Heard::default(); let to = heard.clone(); (Link::connect(&h.home, move |n| to.lock().unwrap().push(n)).unwrap(), heard) }
fn soon(what: &str, f: impl Fn() -> bool) { let start = Instant::now(); while !f() { assert!(start.elapsed() < Duration::from_secs(60), "Never happened: {what}"); std::thread::sleep(Duration::from_millis(20)); } }
fn agent(id: &str, script: &str) -> Value { json!([{ "id": id, "name": id, "command": ["/bin/sh", "-c", script, "agent", "{prompt}"] }]) }
fn repo() -> tempfile::TempDir { let d = tempfile::tempdir().unwrap(); sh(d.path(), "echo hi > a.txt; git init -q -b main && git config user.name T && git config user.email t@example.invalid && git add -A && git commit -qm start"); d }
fn begin(l: &Link, dir: &std::path::Path, agent: &str) -> String {
    let p = l.call("addProject", json!({ "path": dir })).unwrap();
    l.call("newThread", json!({ "project": p["id"], "message": { "text": "go", "agent": agent, "model": "default", "access": "write" }, "place": "worktree", "check": { "cmd": "", "runIn": "host", "tries": 1 } })).unwrap()["id"].as_str().unwrap().into()
}

#[test]
fn everyone_hears_what_one_of_them_does() {
    let h = host(true, agent("a", "echo hello"));
    let ((one, _), (two, heard), dir) = (guest(&h), guest(&h), repo());
    assert_eq!((one.version.as_str(), one.app), (link::VERSION, true));
    let id = begin(&one, dir.path(), "a");
    soon("the other hears the answer", || heard.lock().unwrap().iter().any(|n| matches!(n, News::Push(p) if matches!(&**p, Push::Event { event } if event.thread_id == id && event.kind == Kind::Text && event.body.trim() == "hello"))));
    assert_eq!(two.call("state", json!({})).unwrap()["threads"][0]["id"], id);
    // Mistakes are answered, and the line stays open.
    assert!(one.call("dance", json!({})).unwrap_err().contains("doesn't understand"));
    assert!(one.call("send", json!({ "thread": "nope", "message": { "text": "x", "agent": "a", "model": "default", "access": "write" } })).is_err());
    assert!(one.call("state", json!({})).is_ok());
}

#[test]
fn the_command_makes_room_for_the_app_but_not_in_the_middle_of_work() {
    let h = host(false, agent("a", "echo begun; sleep 20"));
    let ((one, heard), dir) = (guest(&h), repo());
    let id = begin(&one, dir.path(), "a");
    soon("it works", || h.engine.busy() == 1);
    assert_eq!(link::make_room(&h.home, false), 1, "says what's still going on");
    assert!(!h.left.load(Ordering::SeqCst));
    assert!(link::taken(&h.home));
    one.call("stop", json!({ "thread": id })).unwrap();
    soon("it stops", || h.engine.busy() == 0);
    assert_eq!(one.call("leave", json!({})).unwrap()["busy"], 0);
    soon("it's told to leave", || h.left.load(Ordering::SeqCst));
    drop(h);
    // This process never really exits, so only the news can be checked here.
    drop(one);
    soon("the guest knows the app is coming", || heard.lock().unwrap().iter().any(|n| matches!(n, News::Gone { moving: true })));

    let app = host(true, agent("a", "true"));
    let (one, _) = guest(&app);
    assert!(one.call("leave", json!({ "force": true })).is_err(), "the app stays");
    assert_eq!(link::make_room(&app.home, true), 0);
    assert!(!app.left.load(Ordering::SeqCst));
}

/// Whoever gets through that door could start an agent without a sandbox.
#[test]
fn agents_cannot_come_in() {
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().canonicalize().unwrap().join("where");
    // The path comes from a file in the project, since the folder doesn't exist before the agent does.
    let knock = r#"perl -MIO::Socket::UNIX -e 'open F, "<", "where"; $p = <F>; chomp $p; $s = IO::Socket::UNIX->new(Peer => $p); print $s ? "IN\n" : "OUT $!\n"'"#;
    let h = host(true, agent("a", knock));
    let sock = h.home.join("orson.sock");
    assert_eq!(std::fs::metadata(&sock).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(std::fs::metadata(&h.home).unwrap().permissions().mode() & 0o777, 0o700);
    std::fs::write(&to, format!("{}\n", sock.display())).unwrap();
    assert_eq!(sh(dir.path(), knock), "IN", "the same knock works without a sandbox");
    sh(dir.path(), "git init -q -b main && git config user.name T && git config user.email t@example.invalid && git add -A && git commit -qm start");
    let (one, heard) = guest(&h);
    begin(&one, dir.path(), "a");
    let said = || heard.lock().unwrap().iter().find_map(|n| match n { News::Push(p) => match &**p { Push::Event { event } if event.kind == Kind::Text => Some(event.body.clone()), _ => None }, _ => None });
    soon("the agent says how it went", || said().is_some());
    assert!(said().unwrap().starts_with("OUT"), "{:?}", said());
}
