//! Getting to the engine. If the app is open, that's its engine. Otherwise this command starts one in
//! the background, which goes on after the terminal is closed for as long as agents are working.

use orson::link::{self, Guests, Link, News};
use orson::{Engine, proc};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

pub type Res<T> = Result<T, String>;

/// The same place the app keeps things.
pub fn data() -> Res<PathBuf> {
    if let Some(d) = std::env::var_os("ORSON_DATA") { return Ok(d.into()); }
    let home = std::env::var_os("HOME").map(PathBuf::from).filter(|h| h.is_absolute()).ok_or("Orson can't tell where your home folder is")?;
    Ok(if cfg!(target_os = "macos") { home.join("Library/Application Support") }
        else { std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|d| d.is_absolute()).unwrap_or(home.join(".local/share")) }.join("Orson Code"))
}

/// `orson host`: the engine without an app around it.
pub fn run() -> i32 {
    match host() { Ok(()) => 0, Err(e) => { eprintln!("{e}"); 1 } }
}
fn host() -> Res<()> {
    let data = data()?;
    proc::find_path();
    let me = std::env::current_exe().and_then(|p| p.canonicalize()).map_err(|e| e.to_string())?;
    let guests = Guests::default();
    let to = guests.clone();
    let engine = Engine::start(data.clone(), me, Arc::new(move |p| to.tell(&p)))?;
    let (leave, left) = channel();
    let door = link::open(&engine, &data.canonicalize().unwrap_or(data), &guests, false, move || { let _ = leave.send(()); })?;
    let (mut alone, stay) = (Instant::now(), Duration::from_secs(5));
    while alone.elapsed() < stay && left.recv_timeout(Duration::from_millis(250)) == Err(RecvTimeoutError::Timeout) {
        if guests.count() > 0 || engine.busy() > 0 { alone = Instant::now(); }
    }
    drop(door);
    engine.shutdown();
    Ok(())
}

fn start(data: &Path) -> Res<()> {
    std::fs::create_dir_all(data).map_err(|e| format!("Couldn't make {}: {e}", data.display()))?;
    let me = std::env::current_exe().and_then(|p| p.canonicalize()).map_err(|e| e.to_string())?;
    let log = std::fs::File::create(data.join("host.log")).map_err(|e| format!("Couldn't write in {}: {e}", data.display()))?;
    let mut c = Command::new(me);
    c.arg("host").current_dir("/").stdin(Stdio::null()).stdout(Stdio::null()).stderr(log);
    // If this is running inside something Orson started, the engine still isn't part of that.
    for k in ["ORSON_RUN", "ORSON_VM_SOCKET", "ORSON_TEAM_SOCKET"] { c.env_remove(k); }
    // SAFETY: setsid is fine to call here. It keeps ctrl-c and closing the terminal from reaching it.
    unsafe { c.pre_exec(|| { libc::setsid(); Ok(()) }); }
    let mut child = c.spawn().map_err(|e| e.to_string())?;
    std::thread::spawn(move || child.wait());
    Ok(())
}
/// Connect, starting an engine if there is none. After the app asked for room, give it time to open.
pub fn connect(news: impl Fn(News) + Send + Clone + 'static, moving: bool) -> Res<Link> {
    let data = data()?;
    let (begun, mut started) = (Instant::now(), None::<Instant>);
    loop {
        if let Ok(link) = Link::connect(&data, news.clone()) {
            if link.version == link::VERSION { return Ok(link); }
            if link.app { return Err(format!("Orson Code is open in version {}, and this is {}. Quit it and open it again.", link.version, link::VERSION)); }
            let old = link.version.clone();
            drop(link);
            if link::make_room(&data, false) > 0 { return Err(format!("Agents are still working in version {old} of Orson. Try again when they're done.")); }
        }
        // Someone is just leaving, or it's an app from before this command existed.
        if link::taken(&data) && started.is_none() {
            if begun.elapsed() > Duration::from_secs(20) { return Err("Orson Code is open but isn't answering. Quit it, then try again.".into()); }
            std::thread::sleep(Duration::from_millis(40));
            continue;
        }
        if started.is_none_or(|t| t.elapsed() > Duration::from_secs(8)) && begun.elapsed() > Duration::from_secs(if moving { 6 } else { 0 }) {
            if started.is_some() { return Err(std::fs::read_to_string(data.join("host.log")).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or("Orson didn't start".into())); }
            start(&data)?;
            started = Some(Instant::now());
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}
