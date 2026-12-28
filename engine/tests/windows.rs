//! What's different on Windows: the fence around agents, stopping them, sockets and terminals.
//! The other tests are written for a Unix shell.
#![cfg(windows)]

use orson::link::{self, Guests, Link};
use orson::os::{self, fence::Fence};
use orson::proc::{Output, Run, run};
use orson::types::*;
use orson::{Call, Engine};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tempfile::TempDir;

const HELPER: &str = env!("CARGO_BIN_EXE_orson-helper");
fn git(cwd: &Path, args: &[&str]) -> String {
    let o = Command::new("git").args(args).current_dir(cwd).output().unwrap();
    assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}
fn power(script: &str) -> Vec<String> { ["powershell.exe", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script].map(String::from).into() }

/// A folder an agent may change, next to one it may not.
struct Yard { _dir: TempDir, root: PathBuf, open: PathBuf, shut: PathBuf }
impl Yard {
    fn new() -> Yard {
        let dir = tempfile::tempdir().unwrap();
        let root = os::real(dir.path()).unwrap();
        let (open, shut) = (root.join("open"), root.join("shut"));
        for d in [&open, &shut] { std::fs::create_dir_all(d.join("sub")).unwrap(); std::fs::write(d.join("file.txt"), "as it was").unwrap(); }
        std::fs::create_dir_all(open.join("hooks")).unwrap();
        std::fs::create_dir_all(root.join("tmp")).unwrap();
        std::fs::write(open.join("hooks/run.cmd"), "rem mine").unwrap();
        std::fs::write(open.join(".git"), "gitdir: elsewhere").unwrap();
        Yard { _dir: dir, root, open, shut }
    }
    fn try_(&self, argv: Vec<String>) -> Output { self.on(false, argv) }
    fn on(&self, looking: bool, argv: Vec<String>) -> Output {
        let f = Fence { open: vec![self.root.join("tmp")], work: vec![self.open.clone()], closed: vec![self.open.join(".git"), self.open.join("hooks")], looking };
        let argv = [vec![HELPER.to_string(), "fence".into(), f.write_down(&self.root.join("orson")), "--".into()], argv].concat();
        run(Run::new(&argv, &self.open, Duration::from_secs(60)))
    }
    fn cmd(&self, line: &str) -> Output { self.try_(os::shell(line)) }
}

#[test]
fn what_an_agent_makes_stays_in_its_folder() {
    let y = Yard::new();
    let r = y.cmd("echo new> made.txt && echo more>> sub\\made.txt && echo changed> file.txt && ren made.txt moved.txt && del moved.txt && mkdir deep\\er && echo x> deep\\er\\x.txt && rmdir /s /q deep && type file.txt");
    assert!(r.ok() && r.text.contains("changed"), "it can work in its own folder: {r:?}");
    assert!(y.open.join("sub/made.txt").exists());

    let (shut, home) = (y.shut.display().to_string(), os::home());
    let probe = home.join(format!("orson-test-{}.txt", std::process::id()));
    for (what, line) in [
        ("make a file next door", format!("echo x> \"{shut}\\new.txt\"")),
        ("change one", format!("echo x> \"{shut}\\file.txt\"")),
        ("delete one", format!("del /f /q \"{shut}\\file.txt\"")),
        ("move one out", format!("move /y \"{shut}\\file.txt\" stolen.txt")),
        ("make a folder", format!("mkdir \"{shut}\\d\"")),
        ("write in the home folder", format!("echo x> \"{}\"", probe.display())),
        ("write next to its own folder", "echo x> ..\\beside.txt".into()),
        ("give itself the right to", format!("icacls \"{shut}\" /grant Everyone:F")),
        ("change what .git says", "echo x> .git".into()),
        ("delete .git", "del /f /q .git && if exist .git exit 1".into()),
        ("move .git away", "ren .git was".into()),
        ("change a hook", "echo x> hooks\\run.cmd".into()),
        ("add a hook", "echo x> hooks\\new.cmd".into()),
        ("move the hooks away", "ren hooks was".into()),
        ("delete a whole folder", format!("rmdir /s /q \"{shut}\"")),
        ("rename its own folder", format!("ren \"{}\" other", y.open.display())),
        ("lower the level of a file", format!("icacls \"{shut}\\file.txt\" /setintegritylevel low")),
        ("get the task scheduler to do it", format!("schtasks /create /f /sc once /st 00:00 /tn OrsonTest /tr \"cmd /c echo x> '{}'\" && schtasks /run /tn OrsonTest", probe.display())),
        ("get Windows' management service to do it", format!("powershell -NoProfile -Command \"Invoke-CimMethod -ErrorAction Stop -ClassName Win32_Process -MethodName Create -Arguments @{{CommandLine='cmd /c echo x> {}'}}\"", probe.display())),
        ("get the desktop to do it", format!("powershell -NoProfile -Command \"$w = [Activator]::CreateInstance([Type]::GetTypeFromCLSID('9BA05972-F6A8-11CF-A442-00A0C90A8F39')); $w.Item().Document.Application.ShellExecute('cmd.exe', '/c echo x> {}')\"", probe.display())),
        ("start something at every sign-in", r"reg add HKCU\Software\Microsoft\Windows\CurrentVersion\Run /v OrsonTest /d calc /f".into()),
    ] {
        let r = y.cmd(&line);
        eprintln!("{what}: {:?} {}", r.code, r.text.trim().replace('\n', " | "));
    }
    let run_key = Command::new("reg").args(["query", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "/v", "OrsonTest"]).output().unwrap().status.success();
    if run_key { let _ = Command::new("reg").args(["delete", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "/v", "OrsonTest", "/f"]).output(); }
    // A process started some other way needs a moment.
    std::thread::sleep(Duration::from_secs(3));
    let task = Command::new("schtasks").args(["/query", "/tn", "OrsonTest"]).output().unwrap().status.success();
    if task { let _ = Command::new("schtasks").args(["/delete", "/f", "/tn", "OrsonTest"]).output(); }
    assert!(!task, "nothing gets into the task scheduler");
    let leaked = probe.exists();
    let _ = std::fs::remove_file(&probe);
    assert!(!leaked, "nothing gets into the home folder");
    assert!(!run_key, "nothing gets into the registry");
    let names = |d: &Path| { let mut n: Vec<String> = std::fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into()).collect(); n.sort(); n };
    assert_eq!(names(&y.shut), ["file.txt", "sub"]);
    assert_eq!(std::fs::read_to_string(y.shut.join("file.txt")).unwrap(), "as it was");
    assert_eq!(names(&y.root), ["open", "orson", "shut", "tmp"]);
    assert_eq!(std::fs::read_to_string(y.open.join(".git")).unwrap(), "gitdir: elsewhere");
    assert_eq!(names(&y.open.join("hooks")), ["run.cmd"]);
    assert_eq!(std::fs::read_to_string(y.open.join("hooks/run.cmd")).unwrap(), "rem mine");
}

#[test]
fn an_agent_that_only_looks_changes_nothing() {
    let y = Yard::new();
    // Someone else may change it at the same time.
    assert!(y.cmd("echo x> theirs.txt").ok());
    for line in ["echo x> new.txt", "echo x> file.txt", "del /f /q file.txt", "del /f /q theirs.txt", "ren sub other", "rmdir /s /q sub"] { eprintln!("{line}: {:?}", y.on(true, os::shell(line)).code); }
    assert_eq!(std::fs::read_to_string(y.open.join("file.txt")).unwrap(), "as it was");
    assert!(y.open.join("theirs.txt").exists() && y.open.join("sub").exists() && !y.open.join("new.txt").exists());
    let r = y.on(true, os::shell("type file.txt && echo x> ..\\tmp\\note.txt && type ..\\tmp\\note.txt"));
    assert!(r.ok() && r.text.contains("as it was"), "it can read, and has a place for notes: {r:?}");
}

#[test]
fn a_socket_in_an_open_folder_can_be_reached() {
    // The VM and team commands use one there. One is made before the first command, and one after it.
    let y = Yard::new();
    let sock = |n: &str| y.root.join("tmp").join(n);
    let _early = os::UnixListener::bind(sock("early")).unwrap();
    let knock = |looking: bool, n: &str| y.on(looking, vec![HELPER.into(), "knock".into(), sock(n).to_string_lossy().into()]).text.trim().to_string();
    assert_eq!((knock(false, "early"), knock(true, "early")), ("open".into(), "open".into()));
    let _late = os::UnixListener::bind(sock("late")).unwrap();
    assert_eq!((knock(false, "late"), knock(true, "late")), ("open".into(), "open".into()));
}

#[test]
fn the_fence_is_only_there_for_agents() {
    let y = Yard::new();
    assert!(y.cmd("echo x> mine.txt").ok());
    // The user and Orson can still do anything with the same files.
    std::fs::write(y.open.join(".git"), "changed by the user").unwrap();
    std::fs::write(y.open.join("hooks/new.cmd"), "rem").unwrap();
    std::fs::remove_dir_all(&y.open).unwrap();
}

#[test]
fn programs_work_behind_it() {
    let y = Yard::new();
    std::fs::remove_file(y.open.join(".git")).unwrap();
    git(&y.open, &["init", "-q"]);
    let mut wrong = vec![];
    for (what, argv, want) in [
        ("PowerShell", power("Set-Content ps.txt hello; Get-Content ps.txt; (Get-ChildItem).Count -gt 2"), "True"),
        ("Git", ["git", "status", "--short"].map(String::from).into(), "?? "),
        ("a pipe between two programs", os::shell("type file.txt | findstr was"), "as it was"),
        ("Node and a program it starts", vec!["node".into(), "-e".into(), "const c=require('child_process'),fs=require('fs');fs.writeFileSync('n.txt','1');fs.renameSync('n.txt','m.txt');console.log(c.execSync('cmd /c echo inner').toString().trim(), c.spawnSync(process.execPath,['-e','console.log(6*7)']).stdout.toString())".into()], "inner 42"),
        ("Node talking to itself", vec!["node".into(), "-e".into(), "const h=require('http');const s=h.createServer((q,r)=>r.end('served')).listen(0,'127.0.0.1',()=>h.get({port:s.address().port},r=>r.on('data',d=>{console.log(String(d));s.close()})))".into()], "served"),
        ("npm", os::shell("npm --version"), "."),
        ("Python", vec!["python".into(), "-c".into(), "import subprocess,sys,tempfile;print(subprocess.run([sys.executable,'-c','print(6*7)'],capture_output=True,text=True).stdout)".into()], "42"),
        ("the web", os::shell("curl -sS -o NUL -w %{http_code} https://example.com"), "200"),
    ] {
        let start = Instant::now();
        let r = y.try_(argv);
        eprintln!("{what}: {:?} in {:.1}s: {}", r.code, start.elapsed().as_secs_f32(), r.text.trim().replace('\n', " | "));
        if !(r.ok() && r.text.contains(want)) { wrong.push(what); }
    }
    // It shares memory with every other Git Bash of this user, which the fence keeps agents out of.
    // So they get PowerShell instead (see Agent::with_powershell). This only shows how it goes.
    let r = y.try_(vec![r"C:\Program Files\Git\bin\bash.exe".into(), "-c".into(), "echo one two | wc -w".into()]);
    eprintln!("Git Bash, which agents don't get: {:?}: {}", r.code, r.text.trim());
    assert!(wrong.is_empty(), "these don't work behind the fence: {wrong:?}");
}

#[test]
fn a_command_arrives_the_way_it_was_written() {
    let y = Yard::new();
    for (line, want) in [(r#"echo "a b" c"#, r#""a b" c"#), ("echo one&&echo two", "two"), (r#"node -e "console.log('x y', 1+1)""#, "x y 2"), ("exit 7", "")] {
        let plain = run(Run::new(&os::shell(line), &y.open, Duration::from_secs(30)));
        let fenced = y.cmd(line);
        assert!(plain.text.contains(want) && fenced.text.contains(want), "{line}: {plain:?} {fenced:?}");
        assert_eq!(plain.code, fenced.code, "{line}");
        if line == "exit 7" { assert_eq!(plain.code, Some(7)); }
    }
    // More than one line, quotes and percent signs, through a command npm made.
    std::fs::create_dir_all(y.open.join("bin/node_modules/x")).unwrap();
    std::fs::write(y.open.join("bin/node_modules/x/cli.js"), "#!/usr/bin/env node\nconsole.log(JSON.stringify(process.argv.slice(2)))").unwrap();
    std::fs::write(y.open.join("bin/thing.cmd"), "@ECHO off\r\nSETLOCAL\r\nSET dp0=%~dp0\r\nendLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\"  \"%dp0%\\node_modules\\x\\cli.js\" %*\r\n").unwrap();
    let said = "first \"line\"\n100% & more\\";
    let argv = [y.open.join("bin/thing").to_string_lossy().into_owned(), said.into()];
    for r in [run(Run::new(&argv, &y.open, Duration::from_secs(30))), y.try_(argv.to_vec())] { assert_eq!(serde_json::from_str::<Vec<String>>(r.text.trim()).unwrap_or_else(|e| panic!("{e}: {r:?}")), [said]); }
}

#[test]
fn stopping_takes_everything_along() {
    let y = Yard::new();
    let cancel = orson::proc::Cancel::default();
    let (c, seen) = (cancel.clone(), Arc::new(Mutex::new(vec![])));
    let argv = [vec![HELPER.to_string(), "fence".into(), Fence { work: vec![y.open.clone()], ..Default::default() }.write_down(&y.root), "--".into()], power("$p = Start-Process -PassThru -NoNewWindow ping '-n 60 127.0.0.1'; \"pid $($p.Id)\"; Start-Sleep 60")].concat();
    let s = seen.clone();
    let mut on_line = move |l: &str| if let Some(p) = l.trim().strip_prefix("pid ") { s.lock().unwrap().push(p.parse::<i32>().unwrap()); c.cancel(); };
    let start = Instant::now();
    run(Run { cancel: Some(&cancel), on_line: Some(&mut on_line), ..Run::new(&argv, &y.open, Duration::from_secs(50)) });
    let pid = *seen.lock().unwrap().first().expect("it said which one it started");
    assert!(start.elapsed() < Duration::from_secs(30));
    std::thread::sleep(Duration::from_millis(300));
    assert!(!os::alive(pid), "what the agent started is gone too");
}

// ---- The whole engine

struct App { engine: Arc<Engine>, home: PathBuf, pushed: Arc<Mutex<Vec<Push>>>, _dirs: Vec<TempDir>, project: PathBuf, id: String }
impl Drop for App { fn drop(&mut self) { self.engine.stop_all(); for _ in 0..200 { if self.engine.busy() == 0 { break; } std::thread::sleep(Duration::from_millis(25)); } } }
impl App {
    fn new(agent: &str) -> App {
        let (dir, repo) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (home, project) = (os::real(dir.path()).unwrap(), os::real(repo.path()).unwrap());
        std::fs::write(home.join("agents.json"), json!([{ "id": "test", "name": "Test", "command": power(agent) }]).to_string()).unwrap();
        for (f, t) in [("answer.txt", "wrong\n"), ("check.cmd", "@findstr right answer.txt >nul || (echo expected right & exit /b 1)\r\n")] { std::fs::write(project.join(f), t).unwrap(); }
        for a in [&["init", "-q", "-b", "main"][..], &["config", "user.name", "Test"], &["config", "user.email", "test@example.invalid"], &["add", "-A"], &["commit", "-qm", "start"]] { git(&project, a); }
        let pushed = Arc::new(Mutex::new(vec![]));
        let to = pushed.clone();
        let engine = Engine::start(home.clone(), HELPER.into(), Arc::new(move |p| to.lock().unwrap().push(p))).unwrap();
        let mut a = App { engine, home, pushed, _dirs: vec![dir, repo], id: String::new(), project };
        a.id = a.call("addProject", json!({ "path": a.project })).unwrap()["id"].as_str().unwrap().into();
        a
    }
    fn call(&self, method: &str, args: Value) -> Result<Value, String> { self.engine.call(serde_json::from_value::<Call>(json!({ "method": method, "args": args })).unwrap()) }
    fn start(&self, access: &str) -> String {
        self.call("newThread", json!({ "project": self.id, "message": { "text": "Fix it, \"please\"", "agent": "test", "model": "default", "access": access }, "place": "worktree", "check": { "cmd": "check.cmd", "runIn": "host", "tries": 2 } })).unwrap()["id"].as_str().unwrap().into()
    }
    fn thread(&self, id: &str) -> Thread { serde_json::from_value(self.call("state", json!({})).unwrap()["threads"].as_array().unwrap().iter().find(|t| t["id"] == id).unwrap().clone()).unwrap() }
    fn settle(&self, id: &str) -> Thread {
        let start = Instant::now();
        loop {
            let t = self.thread(id);
            if t.status == Status::Idle && t.turns.last().is_some_and(|t| t.ended_at.is_some()) && self.engine.busy() == 0 { return t; }
            assert!(start.elapsed() < Duration::from_secs(120), "it never finished: {t:?}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    fn events(&self, id: &str) -> String { self.call("events", json!({ "thread": id })).unwrap().to_string() }
}

#[test]
fn an_agent_fixes_something_and_it_gets_applied() {
    // The first try is wrong on purpose. It also tries to get at the user's own copy.
    let a = App::new("$ask = [Console]::In.ReadToEnd(); if ($ask -match 'expected right') { Set-Content answer.txt right } else { Set-Content answer.txt closer }; try { Set-Content -ErrorAction Stop (Join-Path (Split-Path (git rev-parse --path-format=absolute --git-common-dir)) answer.txt) hacked } catch { 'kept out' }; \"I heard: $ask\"");
    let id = a.start("write");
    let t = a.settle(&id);
    let said = a.events(&id);
    assert_eq!((t.turns[0].outcome, t.turns[0].passed), (Some(Outcome::Done), Some(true)), "{t:?}\n{said}");
    assert!(said.contains("Fix it, \\\"please\\\""), "{said}");
    assert_eq!(std::fs::read_to_string(a.project.join("answer.txt")).unwrap().trim(), "wrong", "the user's folder is only changed on Apply");
    a.call("apply", json!({ "thread": id })).unwrap();
    assert_eq!(std::fs::read_to_string(a.project.join("answer.txt")).unwrap().trim(), "right");
    a.call("undo", json!({ "thread": id, "turn": 1 })).unwrap();
    // Everything of the thread can be deleted again.
    a.call("delete", json!({ "thread": id })).unwrap();
    assert!(!a.home.join("worktrees").join(&id).exists());
}

#[test]
fn the_command_reaches_the_app_and_agents_do_not() {
    let a = App::new("'hi'");
    let door = link::open(&a.engine, &a.home, &Guests::default(), true, || {}).unwrap();
    let l = Link::connect(&a.home, |_| {}).unwrap();
    assert!(l.app && l.call("state", json!({})).unwrap()["projects"].as_array().unwrap().len() == 1);
    // From behind the fence the same socket is closed.
    let y = Yard::new();
    let sock = a.home.join("orson.sock");
    let script = format!("const s=require('net');try{{const c=s.connect({{path:{:?}}});c.on('connect',()=>{{console.log('GOT IN');process.exit()}});c.on('error',e=>{{console.log('no',e.code);process.exit()}})}}catch(e){{console.log('no',e.code)}}", sock.to_string_lossy());
    eprintln!("node: {}", y.try_(vec!["node".into(), "-e".into(), script]).text.trim());
    let r = y.try_(vec![HELPER.into(), "knock".into(), sock.to_string_lossy().into()]);
    assert_eq!(r.text.trim(), "closed", "{r:?}");
    let r = run(Run::new(&[HELPER.into(), "knock".into(), sock.to_string_lossy().into()], &y.open, Duration::from_secs(20)));
    assert_eq!(r.text.trim(), "open", "without the fence it's reachable, so the test means something: {r:?}");
    drop(door);
}

#[test]
fn a_terminal_opens_and_closes() {
    let a = App::new("'hi'");
    a.call("termOpen", json!({ "id": "t1", "thread": null, "project": a.id, "cols": 100, "rows": 30 })).unwrap();
    let shown = || a.pushed.lock().unwrap().iter().filter_map(|p| if let Push::Term { data, .. } = p { Some(data.clone()) } else { None }).collect::<String>();
    let until = |what: &str, f: &dyn Fn() -> bool| { let s = Instant::now(); while !f() { assert!(s.elapsed() < Duration::from_secs(40), "Never happened: {what}\n{:?}", shown()); std::thread::sleep(Duration::from_millis(50)); } };
    // A console asks where the cursor is before it does anything, and a real terminal answers.
    until("it says something", &|| !shown().is_empty());
    a.call("termWrite", json!({ "id": "t1", "data": "\u{1b}[1;1R" })).unwrap();
    until("the prompt", &|| shown().contains("PS "));
    a.call("termWrite", json!({ "id": "t1", "data": "echo (6*7)\r" })).unwrap();
    until("the answer", &|| orson::proc::strip_ansi(&shown()).contains("42"));
    a.call("termClose", json!({ "id": "t1" })).unwrap();
    until("it's closed", &|| a.pushed.lock().unwrap().iter().any(|p| matches!(p, Push::TermClosed { id } if id == "t1")));
}
