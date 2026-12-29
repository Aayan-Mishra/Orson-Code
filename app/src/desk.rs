//! Orson's end of its hands: the program in `hands/`, which has the system's permission to look at
//! and work in other apps. This starts it when an agent needs it, passes things on, and closes it
//! when nobody does, so nothing is looking at the user's apps when no agent is in them.

use orson::Engine;
use orson::apps::Hands;
use orson::types::Able;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::Shutdown;
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

type Res<T> = Result<T, String>;
type Waiting = Arc<Mutex<Option<HashMap<u64, Sender<Res<Value>>>>>>;
struct Line { to: UnixStream, waiting: Waiting, next: u64, since: Instant }
pub struct Mac { data: PathBuf, app: PathBuf, line: Mutex<Option<Line>>, /** Since when nobody needs them. */ rest: Mutex<Option<Instant>>, closing: AtomicBool, /** What the user was asked to allow, and when. */ asked: Mutex<HashMap<String, Instant>>, engine: Mutex<Weak<Engine>>, me: Weak<Mac> }

/// Longer than anything it does takes.
const PATIENCE: Duration = Duration::from_secs(40);
/// Starting it takes a moment, and agents often come back.
const LINGER: Duration = Duration::from_secs(20);

impl Mac {
    /// None if this Orson came without them.
    pub fn find(data: &Path) -> Option<Arc<Mac>> {
        let app = std::env::current_exe().ok()?.parent()?.parent()?.join("Helpers/Orson Hands.app");
        app.is_dir().then(|| Arc::new_cyclic(|me| Mac { data: data.into(), app, line: Mutex::default(), rest: Mutex::default(), closing: AtomicBool::new(false), asked: Mutex::default(), engine: Mutex::default(), me: me.clone() }))
    }
    pub fn serve(&self, engine: &Arc<Engine>) { *self.engine.lock().unwrap() = Arc::downgrade(engine); }

    /// A copy outside of Orson's own app, for macOS counts what's inside an app as that app: the user
    /// would allow Orson to record the screen, and so every agent it starts. Agents can't get at this one.
    fn settle(&self) -> Res<PathBuf> {
        let to = self.data.join("Orson Hands.app");
        let program = "Contents/MacOS/orson-hands";
        let same = |f: &str| std::fs::read(to.join(f)).is_ok_and(|a| std::fs::read(self.app.join(f)).is_ok_and(|b| a == b));
        if same(program) && same("Contents/Info.plist") && same("Contents/_CodeSignature/CodeResources") { return Ok(to); }
        let _ = std::fs::remove_dir_all(&to);
        let o = Command::new("/usr/bin/ditto").arg(&self.app).arg(&to).output().map_err(|e| e.to_string())?;
        if o.status.success() && same(program) { Ok(to) } else { Err(format!("Orson couldn't set up its hands: {}", String::from_utf8_lossy(&o.stderr).trim())) }
    }
    fn start(&self) -> Res<Line> {
        let app = self.settle()?;
        // Agents can't reach this folder from their sandbox.
        let path = self.data.join("hands.sock");
        let _ = std::fs::remove_file(&path);
        let e = |e: std::io::Error| format!("Orson's hands didn't start: {e}");
        let door = UnixListener::bind(&path).map_err(e)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).map_err(e)?;
        door.set_nonblocking(true).map_err(e)?;
        // By way of the system, so it has permissions of its own. What Orson starts directly shares Orson's.
        let o = Command::new("/usr/bin/open").args(["-g", "-n"]).arg(&app).arg("--args").arg(&path).output().map_err(e)?;
        if !o.status.success() { return Err(format!("Orson's hands didn't start: {}", String::from_utf8_lossy(&o.stderr).trim())); }
        let begun = Instant::now();
        let to = loop {
            if let Ok((s, _)) = door.accept() && self.is_hands(&s) { break s; }
            if begun.elapsed() > Duration::from_secs(15) { return Err("Orson's hands didn't start in time.".into()); }
            std::thread::sleep(Duration::from_millis(20));
        };
        let _ = std::fs::remove_file(&path);
        to.set_nonblocking(false).map_err(e)?;
        let (from, waiting): (_, Waiting) = (to.try_clone().map_err(e)?, Arc::new(Mutex::new(Some(HashMap::new()))));
        let (answers, me) = (waiting.clone(), self.me.clone());
        std::thread::spawn(move || {
            for l in BufReader::new(from).lines() {
                let Ok(mut v) = l.map_err(|_| ()).and_then(|l| serde_json::from_str::<Value>(&l).map_err(|_| ())) else { break };
                if let Some(id) = v["id"].as_u64() {
                    if let Some(to) = answers.lock().unwrap().as_mut().and_then(|w| w.remove(&id)) { let _ = to.send(match v["error"].take() { Value::String(e) => Err(e), _ => Ok(v["ok"].take()) }); }
                } else if let Some(m) = me.upgrade() { m.heard(&v); }
            }
            // Whoever still waits for an answer won't get one.
            *answers.lock().unwrap() = None;
        });
        Ok(Line { to, waiting, next: 0, since: Instant::now() })
    }
    /// Nobody else gets to answer for them.
    fn is_hands(&self, s: &UnixStream) -> bool {
        unsafe extern "C" {
            fn getsockopt(fd: i32, level: i32, name: i32, value: *mut std::ffi::c_void, len: *mut u32) -> i32;
            fn proc_pidpath(pid: i32, buffer: *mut std::ffi::c_void, size: u32) -> i32;
        }
        // SOL_LOCAL and LOCAL_PEERPID.
        let (mut pid, mut len, mut path) = (0i32, 4u32, vec![0u8; 4096]);
        // SAFETY: both write no more than the sizes they're given.
        let n = unsafe { if getsockopt(s.as_raw_fd(), 0, 2, (&raw mut pid).cast(), &mut len) != 0 { return false; } proc_pidpath(pid, path.as_mut_ptr().cast(), 4096) };
        let there = usize::try_from(n).ok().and_then(|n| std::str::from_utf8(&path[..n]).ok()).and_then(|p| Path::new(p).canonicalize().ok());
        there.is_some() && there == self.data.join("Orson Hands.app/Contents/MacOS/orson-hands").canonicalize().ok()
    }
    /// The user did something.
    fn heard(&self, v: &Value) {
        let Some(e) = self.engine.lock().unwrap().upgrade() else { return };
        if v["esc"] == true { e.stop_desk(); }
        // The island is on top of other apps, but clicking it isn't clicking them.
        else if let Some(app) = v["touched"].as_str() && !serde_json::from_value::<[f64; 2]>(v["at"].clone()).is_ok_and(crate::island::covers) { e.touched(app); }
    }
}
impl Hands for Mac {
    fn able(&self, ask: Option<&str>) -> Able {
        let look = |ask: Option<&str>| self.ask(json!({ "do": "able", "ask": ask })).ok().and_then(|v| serde_json::from_value::<Able>(v).ok()).unwrap_or(Able { possible: true, press: false, see: false });
        let Some(what) = ask else {
            // A program only hears that it may take pictures when it starts, so start it again while the user is at it.
            let waits = self.asked.lock().unwrap().get("see").is_some_and(|t| t.elapsed() < Duration::from_secs(180));
            let old = self.rest.lock().unwrap().is_some() && self.line.lock().unwrap().as_ref().is_some_and(|l| l.since.elapsed() > Duration::from_secs(5));
            let able = look(None);
            if waits && old && !able.see { *self.line.lock().unwrap() = None; }
            return able;
        };
        let now = look(None);
        if if what == "see" { now.see } else { now.press } { return now; }
        // What the user allowed may have been an older version. macOS still shows that as on, but it no longer
        // counts, and turning it off and on doesn't help. Without the old entry it asks again.
        let (service, page) = if what == "see" { ("ScreenCapture", "Privacy_ScreenCapture") } else { ("Accessibility", "Privacy_Accessibility") };
        let _ = Command::new("/usr/bin/tccutil").args(["reset", service, "code.orson.hands"]).output();
        *self.line.lock().unwrap() = None;
        let able = look(Some(what));
        // In case they closed what macOS showed them the first time.
        if self.asked.lock().unwrap().insert(what.into(), Instant::now()).is_some() { let _ = Command::new("/usr/bin/open").arg(format!("x-apple.systempreferences:com.apple.preference.security?{page}")).status(); }
        able
    }
    fn ask(&self, mut what: Value) -> Res<Value> {
        *self.rest.lock().unwrap() = None;
        let answer = {
            let mut line = self.line.lock().unwrap();
            if line.as_ref().is_none_or(|l| l.waiting.lock().unwrap().is_none()) { *line = Some(self.start()?); }
            let l = line.as_mut().expect("it was just started");
            l.next += 1;
            what["id"] = json!(l.next);
            let (to, answer) = channel();
            let gone = "Orson's hands stopped. Try again.";
            l.waiting.lock().unwrap().as_mut().ok_or(gone)?.insert(l.next, to);
            writeln!(l.to, "{what}").map_err(|_| gone)?;
            answer
        };
        answer.recv_timeout(PATIENCE).map_err(|_| "The app took too long to answer.".to_string())?
    }
    fn rest(&self) {
        *self.rest.lock().unwrap() = Some(Instant::now());
        if self.closing.swap(true, Ordering::SeqCst) { return; }
        let me = self.me.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(2));
            let Some(m) = me.upgrade() else { return };
            let since = *m.rest.lock().unwrap();
            if since.is_some_and(|t| t.elapsed() < LINGER) { continue; }
            m.closing.store(false, Ordering::SeqCst);
            // It closes itself when nobody's there.
            if since.is_some() { *m.line.lock().unwrap() = None; }
            return;
        });
    }
}
impl Drop for Line { fn drop(&mut self) { let _ = self.to.shutdown(Shutdown::Both); } }
