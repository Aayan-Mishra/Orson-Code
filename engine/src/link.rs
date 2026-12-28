//! One engine for the app and the `orson` command. Whoever starts it opens a door: a socket in
//! the data folder that the other one talks through. Agents can't. The sandbox closes that folder
//! to them, and sockets that are files altogether.
//!
//! Both sides send lines of JSON. A guest asks `{id, method, args}` and gets `{id, ok}` or
//! `{id, error}`. In between it hears everything the interface would, as `{push}`.

use crate::git::Res;
use crate::types::Push;
use crate::{Call, Engine, Hold};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::Shutdown;
use std::os::fd::AsRawFd;
use std::os::unix::{fs::PermissionsExt, net::{UnixListener, UnixStream}};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Sender, SyncSender, channel, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// More news than this waiting for someone, and they aren't listening.
const BACKLOG: usize = 8192;

fn door(data: &Path) -> PathBuf { data.join("orson.sock") }

// ---- The side with the engine

/// Everyone who's connected.
#[derive(Clone, Default)]
pub struct Guests(Arc<Mutex<HashMap<u64, SyncSender<Arc<str>>>>>);
impl Guests {
    pub fn count(&self) -> usize { self.0.hold().len() }
    pub fn tell(&self, p: &Push) {
        // Terminals belong to the app's window.
        if matches!(p, Push::Term { .. } | Push::TermClosed { .. }) { return; }
        self.all(|| json!({ "push": p }));
    }
    /// Someone who can't keep up is let go. They ask for everything there is when they come back.
    fn all(&self, what: impl Fn() -> Value) {
        let mut guests = self.0.hold();
        if guests.is_empty() { return; }
        let line: Arc<str> = what().to_string().into();
        guests.retain(|_, to| to.try_send(line.clone()).is_ok());
    }
}

/// Open for as long as this exists.
pub struct Door(PathBuf);
impl Drop for Door { fn drop(&mut self) { let _ = std::fs::remove_file(&self.0); } }

/// Let others in. `app` says whether this is the app, which stays. Anyone else makes room for it when asked, with `leave`.
pub fn open(engine: &Arc<Engine>, data: &Path, guests: &Guests, app: bool, leave: impl Fn() + Send + Sync + 'static) -> Res<Door> {
    let path = door(data);
    // Only one engine can have this folder, so what's there is from one that crashed.
    let _ = std::fs::remove_file(&path);
    let e = |e: std::io::Error| format!("Couldn't open {}: {e}", path.display());
    let listener = UnixListener::bind(&path).map_err(e)?;
    std::fs::set_permissions(&path, PermissionsExt::from_mode(0o600)).map_err(e)?;
    let (engine, guests, leave) = (engine.clone(), guests.clone(), Arc::new(leave));
    std::thread::spawn(move || {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        for s in listener.incoming().flatten() {
            if !ours(&s) { continue; }
            let (engine, guests, leave, n) = (engine.clone(), guests.clone(), leave.clone(), NEXT.fetch_add(1, Ordering::Relaxed));
            std::thread::spawn(move || { let _ = serve(s, n, &engine, &guests, app, &*leave); guests.0.hold().remove(&n); });
        }
    });
    Ok(Door(path))
}

fn serve(s: UnixStream, n: u64, engine: &Arc<Engine>, guests: &Guests, app: bool, leave: &dyn Fn()) -> std::io::Result<()> {
    let (to, lines) = sync_channel::<Arc<str>>(BACKLOG);
    let mut out = s.try_clone()?;
    std::thread::spawn(move || {
        for l in lines { if out.write_all(l.as_bytes()).and_then(|_| out.write_all(b"\n")).is_err() { break; } }
        let _ = out.shutdown(Shutdown::Both);
    });
    guests.0.hold().insert(n, to.clone());
    for line in BufReader::new(s).lines() {
        let Ok(mut ask) = serde_json::from_str::<Value>(&line?) else { break };
        let id = ask["id"].take();
        let (mut going, method) = (false, ask["method"].as_str().unwrap_or_default().to_string());
        let answer = match method.as_str() {
            "hello" => Ok(json!({ "version": VERSION, "app": app })),
            "leave" if app => Err("The app is open".into()),
            "leave" => { let busy = if ask["args"]["force"] == true { 0 } else { engine.busy() }; going = busy == 0; Ok(json!({ "busy": busy })) }
            _ => serde_json::from_value::<Call>(json!({ "method": method, "args": ask["args"].take() })).map_err(|e| format!("Orson doesn't understand that: {e}")).and_then(|c| engine.call(c)),
        };
        let line = match answer { Ok(v) => json!({ "id": id, "ok": v }), Err(e) => json!({ "id": id, "error": e }) };
        if to.send(line.to_string().into()).is_err() { break; }
        if going { guests.all(|| json!({ "moving": true })); leave(); }
    }
    Ok(())
}

/// The folder is closed to other users already. This is in case it's somewhere that ignores permissions.
fn ours(s: &UnixStream) -> bool {
    let (fd, me) = (s.as_raw_fd(), unsafe { libc::geteuid() });
    #[cfg(target_os = "linux")]
    let them = {
        let mut c = libc::ucred { pid: 0, uid: u32::MAX, gid: 0 };
        let mut len = size_of::<libc::ucred>() as libc::socklen_t;
        // SAFETY: `c` is as big as `len` says, and `fd` is open.
        let ok = unsafe { libc::getsockopt(fd, libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut c).cast(), &mut len) } == 0;
        ok.then_some(c.uid)
    };
    #[cfg(not(target_os = "linux"))]
    let them = {
        let (mut uid, mut gid) = (libc::uid_t::MAX, 0);
        // SAFETY: both are written to and `fd` is open.
        (unsafe { libc::getpeereid(fd, &mut uid, &mut gid) } == 0).then_some(uid)
    };
    them == Some(me)
}

// ---- The other side

pub enum News {
    Push(Box<Push>),
    /// The engine is gone. `moving` means the app is about to start its own.
    Gone { moving: bool },
}

type Waiting = Arc<Mutex<Option<HashMap<u64, Sender<Res<Value>>>>>>;
/// What a call says when the engine went away in the middle of it.
pub const GONE: &str = "Orson closed before it could answer";
pub struct Link { to: Mutex<UnixStream>, waiting: Waiting, next: AtomicU64, pub version: String, pub app: bool }
impl Link {
    /// Fails if nobody has the engine running.
    pub fn connect(data: &Path, news: impl Fn(News) + Send + 'static) -> Res<Link> {
        let s = UnixStream::connect(door(data)).map_err(|e| e.to_string())?;
        if !ours(&s) { return Err("That isn't your Orson".into()); }
        let from = s.try_clone().map_err(|e| e.to_string())?;
        let waiting: Waiting = Arc::new(Mutex::new(Some(HashMap::new())));
        let answers = waiting.clone();
        std::thread::spawn(move || {
            let mut moving = false;
            for line in BufReader::new(from).lines() {
                let Ok(mut v) = line.map_err(|_| ()).and_then(|l| serde_json::from_str::<Value>(&l).map_err(|_| ())) else { break };
                if let Some(id) = v["id"].as_u64() {
                    let Some(to) = answers.hold().as_mut().and_then(|w| w.remove(&id)) else { continue };
                    let _ = to.send(match v["error"].take() { Value::String(e) => Err(e), _ => Ok(v["ok"].take()) });
                } else if v["moving"] == true { moving = true; }
                else if let Ok(p) = serde_json::from_value(v["push"].take()) { news(News::Push(Box::new(p))); }
            }
            // Whoever still waits for an answer won't get one.
            *answers.hold() = None;
            news(News::Gone { moving });
        });
        let mut link = Link { to: Mutex::new(s), waiting, next: AtomicU64::new(0), version: String::new(), app: false };
        let hello = link.call("hello", json!({}))?;
        (link.version, link.app) = (hello["version"].as_str().unwrap_or_default().into(), hello["app"] == true);
        Ok(link)
    }
    pub fn call(&self, method: &str, args: Value) -> Res<Value> {
        let (id, (to, answer)) = (self.next.fetch_add(1, Ordering::Relaxed), channel());
        self.waiting.hold().as_mut().ok_or(GONE)?.insert(id, to);
        let line = json!({ "id": id, "method": method, "args": args }).to_string() + "\n";
        self.to.hold().write_all(line.as_bytes()).map_err(|_| GONE)?;
        answer.recv().map_err(|_| GONE)?
    }
}
impl Drop for Link { fn drop(&mut self) { let _ = self.to.hold().shutdown(Shutdown::Both); } }

/// Whether anyone has an engine running on this folder.
pub fn taken(data: &Path) -> bool { std::fs::File::open(data.join("lock")).is_ok_and(|f| f.try_lock().is_err()) }
/// Before the app starts an engine: get the one of the `orson` command to stop. Returns how much
/// it's still doing, unless `force` is set. Zero means the folder is free.
pub fn make_room(data: &Path, force: bool) -> usize {
    let Ok(link) = Link::connect(data, |_| {}) else { return 0 };
    if link.app { return 0; }
    let busy = link.call("leave", json!({ "force": force })).ok().and_then(|v| v["busy"].as_u64()).unwrap_or(0);
    if busy == 0 {
        // Stopping agents and VMs takes a moment.
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(15) && taken(data) { std::thread::sleep(Duration::from_millis(50)); }
    }
    busy as usize
}
