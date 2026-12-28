//! The real engine with its own data folder. Agents are shell scripts, so tests are free and repeatable.
#![allow(dead_code)]

use orson::types::*;
use orson::{Call, Engine};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tempfile::TempDir;

pub fn sh(cwd: &Path, cmd: &str) -> String {
    let o = Command::new("/bin/sh").arg("-c").arg(cmd).current_dir(cwd).output().unwrap();
    assert!(o.status.success(), "{cmd}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}
pub struct App { pub engine: Arc<Engine>, pub home: PathBuf, pub pushed: Arc<Mutex<Vec<Push>>>, dirs: Mutex<Vec<TempDir>> }
/// Tests share a process, so one ending mustn't shut down what the others are running.
impl Drop for App {
    fn drop(&mut self) {
        self.engine.stop_all();
        for _ in 0..200 { if self.engine.busy() == 0 { break; } std::thread::sleep(Duration::from_millis(25)); }
    }
}

pub const FILES: &[(&str, &str)] = &[
    ("answer.txt", "wrong\n"),
    ("check.sh", "grep -q right answer.txt || { echo \"expected right\"; exit 1; }\n"),
    ("tests/a.test.js", "one\ntwo\n"),
];

impl App {
    pub fn new(agents: &[(&str, &str)]) -> App {
        App::with(agents.iter().map(|(id, script)| json!({ "id": id, "name": id, "command": ["/bin/sh", "-c", script, "agent", "{prompt}"] })).collect())
    }
    pub fn with(agents: Vec<Value>) -> App {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        std::fs::write(home.join("agents.json"), json!(agents).to_string()).unwrap();
        let pushed = Arc::new(Mutex::new(vec![]));
        let to = pushed.clone();
        let engine = Engine::start(home.clone(), env!("CARGO_BIN_EXE_orson-helper").into(), Arc::new(move |p| to.lock().unwrap().push(p))).unwrap();
        App { engine, home, pushed, dirs: Mutex::new(vec![dir]) }
    }
    pub fn folder(&self) -> PathBuf { let d = tempfile::tempdir().unwrap(); let p = d.path().canonicalize().unwrap(); self.dirs.lock().unwrap().push(d); p }
    pub fn repo(&self, files: &[(&str, &str)]) -> (PathBuf, String) {
        let dir = self.folder();
        for (path, text) in files { let f = dir.join(path); std::fs::create_dir_all(f.parent().unwrap()).unwrap(); std::fs::write(f, text).unwrap(); }
        sh(&dir, "git init -q -b main && git config user.name Test && git config user.email test@example.invalid && git add -A && git commit -qm start");
        let p = self.call("addProject", json!({ "path": dir })).unwrap();
        (dir, p["id"].as_str().unwrap().into())
    }
    pub fn call(&self, method: &str, args: Value) -> Result<Value, String> {
        self.engine.call(serde_json::from_value::<Call>(json!({ "method": method, "args": args })).unwrap())
    }
    pub fn start(&self, project: &str, agent: &str, text: &str, more: Value) -> String {
        let mut a = json!({ "project": project, "message": { "text": text, "agent": agent, "model": "default", "access": "write" }, "place": "worktree", "check": { "cmd": "sh check.sh", "runIn": "host", "tries": 2 } });
        for (k, v) in more.as_object().unwrap() { a[k] = v.clone(); }
        self.call("newThread", a).unwrap()["id"].as_str().unwrap().into()
    }
    pub fn send(&self, thread: &str, agent: &str, text: &str) { self.call("send", json!({ "thread": thread, "message": { "text": text, "agent": agent, "model": "default", "access": "write" } })).unwrap(); }
    pub fn thread(&self, id: &str) -> Thread {
        let s = self.call("state", json!({})).unwrap();
        serde_json::from_value(s["threads"].as_array().unwrap().iter().find(|t| t["id"] == id).expect("the thread exists").clone()).unwrap()
    }
    pub fn threads(&self) -> Vec<Thread> { serde_json::from_value(self.call("state", json!({})).unwrap()["threads"].clone()).unwrap() }
    pub fn until(&self, what: &str, f: impl Fn() -> bool) {
        let start = Instant::now();
        while !f() { assert!(start.elapsed() < Duration::from_secs(90), "Never happened: {what}"); std::thread::sleep(Duration::from_millis(25)); }
    }
    pub fn settle(&self, id: &str) -> Thread {
        self.until("the thread finishes", || { let t = self.thread(id); t.status == Status::Idle && t.queue.is_empty() && t.turns.last().is_some_and(|t| t.ended_at.is_some()) });
        // The worker signs off just after its last update.
        self.until("the worker stops", || self.engine.busy() == 0 || self.threads().iter().any(|t| t.status != Status::Idle));
        self.thread(id)
    }
    pub fn events(&self, id: &str) -> Vec<Event> { serde_json::from_value(self.call("events", json!({ "thread": id })).unwrap()).unwrap() }
    /// What the user would have been told, as (thread, kind, words).
    pub fn notices(&self) -> Vec<(String, News, String)> { self.pushed.lock().unwrap().iter().filter_map(|p| if let Push::Notice { notice: n } = p { Some((n.thread.clone(), n.news, n.body.clone())) } else { None }).collect() }
    pub fn worktree(&self, id: &str) -> PathBuf { self.home.join("worktrees").join(id) }
}
