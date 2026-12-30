//! The real program, in a project of its own, with shell scripts for agents.
#![cfg(unix)]

use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const ME: &str = env!("CARGO_BIN_EXE_orson");
/// Nothing from the computer this runs on, so no real agent is ever asked anything.
fn env(root: &Path) -> Vec<(&'static str, String)> {
    let p = |s: &str| root.join(s).to_string_lossy().into_owned();
    vec![("HOME", p("home")), ("ORSON_DATA", p("data")), ("SHELL", "/bin/sh".into()), ("PATH", "/usr/bin:/bin:/usr/sbin:/sbin".into()), ("TERM", "xterm-256color".into()), ("ORSON_OLLAMA_URL", "http://127.0.0.1:9".into())]
}
struct Place { _dir: tempfile::TempDir, root: PathBuf }
impl Place {
    fn new() -> Place {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        for d in ["home", "data", "proj/src"] { std::fs::create_dir_all(root.join(d)).unwrap(); }
        std::fs::write(root.join("proj/src/a.txt"), "old\n").unwrap();
        std::fs::write(root.join("home/.gitconfig"), "[user]\nname = Test\nemail = test@example.invalid\n").unwrap();
        let agent = |id: &str, script: &str| serde_json::json!({ "id": id, "name": id, "command": ["/bin/sh", "-c", script, "agent", "{prompt}"] });
        let all = serde_json::json!([
            agent("editor", "echo new > src/a.txt; echo 'Changed **it**.'"), agent("echoer", "printf 'You said: %s\\n' \"$1\""),
            // Only the last thing, since the conversation so far comes along.
            agent("talker", "printf 'You said: '; echo \"$1\" | grep -oxE '(User: )?(one|two)' | tail -1"),
            agent("slow", "echo begun; sleep 40; echo never"), agent("broken", "echo 'no luck' >&2; exit 3"),
            agent("noter", "orson-memory suggest 'Prices are in cents.' 'The tests say so.' >/dev/null; orson-memory suggest 'Never round them.' >/dev/null; echo Noted."),
        ]);
        std::fs::write(root.join("data/agents.json"), all.to_string()).unwrap();
        let p = Place { _dir: dir, root };
        for a in [&["init", "-q", "-b", "main"][..], &["add", "-A"], &["commit", "-qm", "start"]] { assert!(p.command("git", a).status().unwrap().success()); }
        p
    }
    fn command(&self, program: &str, args: &[&str]) -> Command { let mut c = Command::new(program); c.args(args).current_dir(self.root.join("proj")).env_clear().envs(env(&self.root)).stdin(Stdio::null()); c }
    fn orson(&self, args: &[&str]) -> (i32, String, String) { let Output { status, stdout, stderr } = self.command(ME, args).output().unwrap(); (status.code().unwrap_or(-1), String::from_utf8(stdout).unwrap(), String::from_utf8(stderr).unwrap()) }
    fn file(&self) -> String { std::fs::read_to_string(self.root.join("proj/src/a.txt")).unwrap() }
    fn door(&self) -> PathBuf { self.root.join("data/orson.sock") }
    fn talk(&self, args: &[&str]) -> Talk {
        let pair = native_pty_system().openpty(PtySize { rows: 30, cols: 90, pixel_width: 0, pixel_height: 0 }).unwrap();
        let mut c = CommandBuilder::new(ME);
        c.args(args); c.cwd(self.root.join("proj")); c.env_clear();
        for (k, v) in env(&self.root) { c.env(k, v); }
        let child = pair.slave.spawn_command(c).unwrap();
        let (seen, mut from) = (Arc::new(Mutex::new(vec![])), pair.master.try_clone_reader().unwrap());
        let to = seen.clone();
        std::thread::spawn(move || { let mut b = [0; 4096]; while let Ok(n @ 1..) = from.read(&mut b) { to.lock().unwrap().extend(&b[..n]); } });
        Talk { keys: pair.master.take_writer().unwrap(), seen, from: 0, child, _master: pair.master }
    }
}
/// The engine leaves by itself. Don't take its folder away before that.
impl Drop for Place { fn drop(&mut self) { for t in self.running() { let _ = self.command(ME, &["stop", &t]).output(); } let start = Instant::now(); while self.door().exists() && start.elapsed() < Duration::from_secs(15) { std::thread::sleep(Duration::from_millis(50)); } } }
impl Place { fn running(&self) -> Vec<String> { if !self.door().exists() { return vec![]; } self.orson(&["threads"]).1.lines().filter(|l| l.contains("●")).filter_map(|l| l.split_whitespace().nth(1).map(String::from)).collect() } }

struct Talk { keys: Box<dyn Write + Send>, seen: Arc<Mutex<Vec<u8>>>, from: usize, child: Box<dyn portable_pty::Child + Send + Sync>, _master: Box<dyn portable_pty::MasterPty + Send> }
impl Talk {
    fn type_(&mut self, s: &str) { self.from = self.seen.lock().unwrap().len(); self.keys.write_all(s.as_bytes()).unwrap(); self.keys.flush().unwrap(); }
    /// What was shown since the last key, without the codes.
    fn shown(&self) -> String {
        let b = String::from_utf8_lossy(&self.seen.lock().unwrap()[self.from..]).into_owned();
        let (mut out, mut it) = (String::new(), b.chars());
        while let Some(c) = it.next() { if c == '\x1b' { if it.next() == Some('[') { for c in it.by_ref() { if ('@'..='~').contains(&c) { break; } } } } else { out.push(c); } }
        out
    }
    fn until(&self, what: &str) { let start = Instant::now(); while !self.shown().contains(what) { assert!(start.elapsed() < Duration::from_secs(40), "never saw {what:?} in:\n{}", self.shown()); std::thread::sleep(Duration::from_millis(20)); } }
    fn ends(&mut self) -> u32 { let start = Instant::now(); loop { if let Some(s) = self.child.try_wait().unwrap() { return s.exit_code(); } assert!(start.elapsed() < Duration::from_secs(20), "it didn't leave"); std::thread::sleep(Duration::from_millis(20)); } }
}

#[test]
fn one_question_from_a_script() {
    let p = Place::new();
    let (code, out, err) = p.orson(&["-p", "why?", "-a", "echoer", "--look"]);
    // Orson's own notes for the agent come after the question.
    assert!(code == 0 && out.starts_with("You said: why?\n"), "{code} {out} {err}");
    let mut c = p.command(ME, &["-p", "sum up", "--agent=echoer"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    c.stdin.take().unwrap().write_all(b"piped text").unwrap();
    let out = String::from_utf8(c.wait_with_output().unwrap().stdout).unwrap();
    assert!(out.contains("sum up") && out.contains("piped text"), "{out}");
    let (code, out, err) = p.orson(&["-p", "go", "-a", "broken"]);
    assert_eq!((code, out.as_str()), (1, ""), "what went wrong isn't an answer");
    assert!(err.contains("no luck"), "{err}");
    // Not a message for some agent to spend money on.
    let (code, _, err) = p.orson(&["thraeds"]);
    assert!(code == 1 && err.contains("no command thraeds"), "{err}");
    assert!(p.orson(&["-p", "x", "-a", "nobody"]).2.contains("doesn't know an agent called nobody"));
    assert!(p.orson(&["fix it please"]).2.contains("needs a terminal"));
}

#[test]
fn changes_wait_in_a_copy_until_they_are_applied() {
    let p = Place::new();
    let (code, out, err) = p.orson(&["-p", "change it", "-a", "editor", "--no-test"]);
    assert_eq!((code, out.trim()), (0, "Changed **it**."), "{err}");
    assert_eq!(p.file(), "old\n");
    let (_, list, _) = p.orson(&["threads"]);
    let id = list.split_whitespace().nth(1).unwrap().to_string();
    assert!(err.contains(&format!("orson apply {id}")), "{err} {list}");
    let (_, diff, _) = p.orson(&["diff", &id]);
    assert!(diff.starts_with("diff --git") && diff.contains("-old\n+new\n"), "piped, it's something Git understands: {diff}");
    let (code, out, _) = p.orson(&["apply"]);
    assert!(code == 0 && out.contains("1 file is in ~") || out.contains("1 file is in /"), "{out}");
    assert_eq!(p.file(), "new\n");
    assert!(p.orson(&["undo", &id]).1.contains("“change it” is undone"));
    assert!(p.orson(&["apply", "zzzz"]).2.contains("no thread zzzz"));
}

#[test]
fn a_conversation() {
    let p = Place::new();
    let mut t = p.talk(&["-a", "editor", "--no-test"]);
    t.until("/ for commands");
    t.type_("change it\r");
    t.until("1 file changed");
    assert!(t.shown().contains("Changed it."), "without the marks: {}", t.shown());
    t.type_("/diff\r"); t.until("1 + new");
    t.type_("/apply\r"); t.until("1 file is in");
    assert_eq!(p.file(), "new\n");
    t.type_("/agent talker\r"); t.until("talker · Can edit");
    // A line break in what's pasted doesn't send it.
    t.type_("\x1b[200~one\ntwo\x1b[201~"); t.until("two");
    assert!(!t.shown().contains("You said"));
    t.type_("\r"); t.until("You said: two");
    // Typing goes on while an agent works, and stopping brings back what was waiting.
    t.type_("/agent slow\r"); t.until("slow · Can edit");
    t.type_("wait\r"); t.until("begun");
    t.type_("and then this\r"); t.until("Next and then this");
    t.type_("\x1b"); t.until("Stopped after");
    t.until("› and then this");
    t.type_("\x03"); t.until("Reply");
    t.type_("\x03"); t.until("ctrl-c again to leave");
    t.type_("\x03"); assert_eq!(t.ends(), 0);
    t.until("orson -c");
    let mut t = p.talk(&["-c"]);
    t.until("/ for commands");
    assert!(t.shown().contains("› wait") && t.shown().contains("Stopped after"), "{}", t.shown());
    t.type_("\x04"); assert_eq!(t.ends(), 0);
}

#[test]
fn what_agents_know_is_up_to_the_user() {
    let p = Place::new();
    let mut t = p.talk(&["-a", "noter", "--no-test"]);
    t.until("/ for commands");
    t.type_("look around\r");
    t.until("Worth remembering? Never round them.");
    t.until("Noted.");
    t.type_("/memory drop 2\r");
    t.until("Not kept: Never round them.");
    t.type_("/memory\r");
    t.until("1. Prices are in cents.");
    t.until("noter: The tests say so.");
    t.type_("/memory keep 1\r");
    t.until("knows this from now on: Prices are in cents.");
    t.type_("/memory keep 7\r");
    t.until("Which one?");
    t.type_("/memory add Ship on Fridays\r");
    t.until("✓ Every agent in proj knows this");
    t.type_("/memory\r");
    t.until("• Ship on Fridays");
    t.type_("/new\r");
    t.until("A new thread starts");
    t.type_("again\r");
    t.until("Started with 2 notes");
}

#[test]
fn agents_go_on_without_the_terminal() {
    let p = Place::new();
    let mut t = p.talk(&["take your time", "-a", "slow", "--no-test"]);
    t.until("begun");
    t.type_("\x03"); t.until("again"); t.type_("\x03"); t.ends();
    t.until("slow works on");
    std::thread::sleep(Duration::from_secs(6));
    assert_eq!(p.running().len(), 1, "longer than it stays for nothing");
    assert!(p.orson(&["stop"]).1.contains("is stopped"));
    let start = Instant::now();
    while p.door().exists() { assert!(start.elapsed() < Duration::from_secs(12), "it leaves once nothing is left to do"); std::thread::sleep(Duration::from_millis(50)); }
}

#[test]
fn stopping_a_script_stops_its_agent() {
    let p = Place::new();
    let mut c = p.command(ME, &["-p", "go", "-a", "slow", "--no-test"]).stdout(Stdio::null()).spawn().unwrap();
    let start = Instant::now();
    while p.running().is_empty() { assert!(start.elapsed() < Duration::from_secs(30)); std::thread::sleep(Duration::from_millis(100)); }
    assert!(Command::new("kill").args(["-INT", &c.id().to_string()]).status().unwrap().success());
    assert_eq!(c.wait().unwrap().code(), Some(130));
    let start = Instant::now();
    while !p.running().is_empty() { assert!(start.elapsed() < Duration::from_secs(10)); std::thread::sleep(Duration::from_millis(100)); }
}

/// The app takes over from the command's engine, and the command goes on with the app's.
#[test]
fn a_conversation_moves_to_the_app_when_it_opens() {
    use orson::{Engine, link};
    let p = Place::new();
    let mut t = p.talk(&["-a", "talker", "--no-test"]);
    t.until("/ for commands");
    t.type_("one\r"); t.until("You said: one"); t.until("Reply");
    let data = p.root.join("data");
    let start = Instant::now();
    while link::make_room(&data, false) > 0 { assert!(start.elapsed() < Duration::from_secs(10)); std::thread::sleep(Duration::from_millis(50)); }
    // On a busy computer the app takes a while. The command mustn't start its own again before that.
    std::thread::sleep(Duration::from_secs(8));
    let guests = link::Guests::default();
    let to = guests.clone();
    let app = Engine::start(data.clone(), ME.into(), Arc::new(move |x| to.tell(&x))).unwrap();
    let door = link::open(&app, &data, &guests, true, || {}).unwrap();
    let start = Instant::now();
    while guests.count() == 0 { assert!(start.elapsed() < Duration::from_secs(10), "it comes over"); std::thread::sleep(Duration::from_millis(20)); }
    t.type_("two\r"); t.until("You said: two");
    let s = app.call(serde_json::from_value(serde_json::json!({ "method": "state", "args": {} })).unwrap()).unwrap();
    assert_eq!(s["threads"][0]["turns"].as_array().unwrap().len(), 2, "the app has the whole thread");
    t.type_("\x04"); t.ends();
    drop(door);
}
