//! Starting programs, and making sure they stop.

use crate::Hold;
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// Process groups we started and have to take down with us.
static GROUPS: LazyLock<Mutex<HashSet<i32>>> = LazyLock::new(Default::default);

pub(crate) fn signal(group: i32, sig: i32) {
    // SAFETY: kill has no memory effects. A negative id addresses the group.
    unsafe { libc::kill(-group, sig) };
}
pub fn kill_all() {
    for g in GROUPS.hold().drain() { signal(g, libc::SIGKILL); }
}

type Hook = Box<dyn FnOnce() + Send>;
/// Asks everything working on one thing to stop.
#[derive(Clone, Default)]
pub struct Cancel(Arc<(AtomicBool, Mutex<Vec<Hook>>)>);
impl Cancel {
    pub fn cancelled(&self) -> bool { self.0.0.load(Ordering::SeqCst) }
    pub fn cancel(&self) {
        self.0.0.store(true, Ordering::SeqCst);
        for hook in std::mem::take(&mut *self.0.1.hold()) { hook(); }
    }
    /// Run something on cancel, or now if that already happened.
    pub fn on_cancel(&self, hook: impl FnOnce() + Send + 'static) {
        let mut hooks = self.0.1.hold();
        if self.cancelled() { drop(hooks); hook(); } else { hooks.push(Box::new(hook)); }
    }
}

pub type Outbox = mpsc::Sender<String>;
/// Both sides of a conversation with a program, a line at a time.
pub trait Talk {
    fn start(&mut self, to: &Outbox);
    /// Returns true once there is nothing more to say.
    fn line(&mut self, line: &str, to: &Outbox) -> bool;
    /// Called many times a second. Returns true to give up.
    fn tick(&mut self) -> bool;
    /// Ask it to wrap up. Returns false if there is nothing worth waiting for.
    fn cancel(&mut self, to: &Outbox) -> bool;
}

pub struct Run<'a> {
    pub argv: &'a [String],
    pub cwd: &'a Path,
    pub env: Vec<(String, String)>,
    pub unset: Vec<String>,
    pub stdin: Option<String>,
    pub timeout: Duration,
    /// Give up after this long without a word.
    pub idle: Option<Duration>,
    pub cancel: Option<&'a Cancel>,
    pub on_line: Option<&'a mut dyn FnMut(&str)>,
    pub talk: Option<&'a mut dyn Talk>,
}
impl<'a> Run<'a> {
    pub fn new(argv: &'a [String], cwd: &'a Path, timeout: Duration) -> Self {
        Run { argv, cwd, env: vec![], unset: vec![], stdin: None, timeout, idle: None, cancel: None, on_line: None, talk: None }
    }
}
/// `finished` means a conversation ended properly, whatever the exit code.
#[derive(Debug, Default)]
pub struct Output { pub code: Option<i32>, pub text: String, pub stderr: String, pub timed_out: bool, pub stalled: bool, pub missing: bool, pub finished: bool }
impl Output { pub fn ok(&self) -> bool { self.code == Some(0) } }

/// Variables that tell a nested agent it's running inside another one.
pub(crate) const HIDDEN_ENV: [&str; 4] = ["CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_SSE_PORT", "CLAUDE_CODE_SESSION_ID"];
const KEEP: usize = 120_000;

pub fn push_tail(to: &mut String, line: &str) {
    to.push_str(line);
    to.push('\n');
    if to.len() > KEEP * 2 { *to = tail(to, KEEP).to_string(); }
}
/// The last `max` bytes, on a character boundary.
pub fn tail(s: &str, max: usize) -> &str {
    let mut i = s.len().saturating_sub(max);
    while !s.is_char_boundary(i) { i += 1; }
    &s[i..]
}
/// The first `max` bytes, on a character boundary.
pub fn head(s: &str, max: usize) -> &str {
    let mut i = max.min(s.len());
    while !s.is_char_boundary(i) { i -= 1; }
    &s[..i]
}

pub fn run(mut o: Run) -> Output {
    if o.cancel.is_some_and(Cancel::cancelled) { return Output::default(); }
    let mut cmd = Command::new(&o.argv[0]);
    cmd.args(&o.argv[1..]).current_dir(o.cwd).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    for k in HIDDEN_ENV.iter().copied().chain(o.unset.iter().map(String::as_str)) { cmd.env_remove(k); }
    cmd.env("PATH", path()).envs(o.env.iter().map(|(k, v)| (k, v)));
    let mark = new_mark();
    cmd.env(MARK, &mark);
    // Its own session, so stopping it also stops everything it started. It also
    // leaves nothing to ask for a password on, if Orson runs from a terminal.
    // SAFETY: setsid is safe to call between fork and exec.
    unsafe { cmd.pre_exec(|| if libc::setsid() < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }) };
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Output { text: e.to_string(), stderr: e.to_string(), missing: e.kind() == std::io::ErrorKind::NotFound, ..Default::default() },
    };
    let group = child.id() as i32;
    GROUPS.hold().insert(group);

    let (tx, rx) = mpsc::channel::<(bool, String)>();
    let read = |pipe: Box<dyn Read + Send>, is_err: bool| {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut r = BufReader::new(pipe);
            let mut buf = vec![];
            while r.read_until(b'\n', &mut buf).is_ok_and(|n| n > 0) {
                let line = String::from_utf8_lossy(&buf).trim_end_matches(['\n', '\r']).to_string();
                if tx.send((is_err, line)).is_err() { break; }
                buf.clear();
            }
        });
    };
    read(Box::new(child.stdout.take().unwrap()), false);
    read(Box::new(child.stderr.take().unwrap()), true);
    drop(tx);
    let mut stdin = child.stdin.take().unwrap();
    // Written from its own thread, so a program that isn't reading can't hold us up.
    let (to, outgoing) = mpsc::channel::<String>();
    std::thread::spawn(move || for text in outgoing { if stdin.write_all(text.as_bytes()).and_then(|_| stdin.flush()).is_err() { break; } });
    if let Some(text) = o.stdin.take() { let _ = to.send(text); }
    let mut to = o.talk.is_some().then_some(to);
    if let (Some(t), Some(to)) = (o.talk.as_mut(), &to) { t.start(to); }

    let mut out = Output::default();
    let start = Instant::now();
    let mut heard = Instant::now();
    let mut asked_to_stop: Option<Instant> = None;
    let mut patience = Duration::ZERO;
    let mut done: Option<Instant> = None;
    let mut stopping: Option<Instant> = None;
    let mut exited: Option<Instant> = None;
    loop {
        match rx.recv_timeout(Duration::from_millis(30)) {
            Ok((is_err, line)) => {
                push_tail(&mut out.text, &line);
                heard = Instant::now();
                if is_err { push_tail(&mut out.stderr, &line); }
                else if let Some(f) = o.on_line.as_mut() { f(&line); }
                else if let (Some(t), Some(tx)) = (o.talk.as_mut(), &to) && t.line(&line, tx) { out.finished = true; done = Some(Instant::now()); to = None; }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                if exited.is_some() { break; }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        if exited.is_none() && let Ok(Some(status)) = child.try_wait() {
            out.code = status.code();
            exited = Some(Instant::now());
        }
        // Something it left behind can hold the pipes open forever.
        if exited.is_some_and(|t| t.elapsed() > Duration::from_millis(1500)) { break; }
        if to.is_some() && o.talk.as_mut().is_some_and(|t| t.tick()) { done = Some(Instant::now()); to = None; }
        if asked_to_stop.is_none() && o.cancel.is_some_and(Cancel::cancelled) {
            asked_to_stop = Some(Instant::now());
            if let (Some(t), Some(tx)) = (o.talk.as_mut(), &to) && t.cancel(tx) { patience = Duration::from_secs(4); }
        }
        let (timed_out, stalled) = (start.elapsed() > o.timeout, o.idle.is_some_and(|d| heard.elapsed() > d));
        // Once the conversation is over, it gets a moment to save its session.
        let overdue = match done { Some(t) => t.elapsed() > Duration::from_secs(2), None => asked_to_stop.is_some_and(|t| t.elapsed() >= patience) };
        if stopping.is_none() && exited.is_none() && (overdue || (done.is_none() && (timed_out || stalled))) {
            (out.timed_out, out.stalled) = (timed_out && done.is_none(), stalled && done.is_none());
            signal(group, libc::SIGTERM);
            stopping = Some(Instant::now());
        }
        if stopping.is_some_and(|t| t.elapsed() > Duration::from_secs(2)) && exited.is_none() { signal(group, libc::SIGKILL); }
    }
    // Dev servers and watchers would otherwise outlive the agent.
    signal(group, libc::SIGKILL);
    GROUPS.hold().remove(&group);
    strays::kill(Some(group), |m| m.strip_prefix(&mark).is_some_and(|rest| rest.is_empty() || rest.starts_with('/')));
    if out.timed_out || out.stalled { out.code = None; }
    out
}

/// Everything a run starts inherits this, so what it leaves behind can be found.
/// Runs inside runs add to it: "812-3/955-0" was started by "812-3".
const MARK: &str = "ORSON_RUN";
static RUNS: AtomicU64 = AtomicU64::new(0);
fn new_mark() -> String {
    let own = format!("{}-{}", std::process::id(), RUNS.fetch_add(1, Ordering::Relaxed));
    std::env::var(MARK).map_or(own.clone(), |outer| format!("{outer}/{own}"))
}

/// Programs that left their process group, as background services do.
mod strays {
    use super::MARK;
    pub fn alive(pid: i32) -> bool {
        // SAFETY: signal 0 only asks whether it exists.
        unsafe { libc::kill(pid, 0) == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM) }
    }
    #[cfg(target_os = "linux")]
    fn all() -> Vec<i32> { std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).collect() }
    #[cfg(target_os = "linux")]
    fn env(pid: i32) -> Option<Vec<u8>> { std::fs::read(format!("/proc/{pid}/environ")).ok().map(|e| [vec![0], e].concat()) }
    #[cfg(target_os = "macos")]
    fn all() -> Vec<i32> {
        let mut pids = vec![0i32; 32_768];
        // SAFETY: the size passed is the buffer's size in bytes.
        let n = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), (pids.len() * 4) as i32) }.max(0) as usize;
        pids.truncate(n);
        pids
    }
    /// Its arguments and environment, which the system hands out for our own processes.
    #[cfg(target_os = "macos")]
    fn env(pid: i32) -> Option<Vec<u8>> {
        use std::ptr::null_mut;
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
        let mut len = 0usize;
        // SAFETY: a null buffer asks for the size, and the second call gets a buffer of that size.
        unsafe {
            if libc::sysctl(mib.as_mut_ptr(), 3, null_mut(), &mut len, null_mut(), 0) != 0 { return None; }
            let mut buf = vec![0u8; len];
            if libc::sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr().cast(), &mut len, null_mut(), 0) != 0 { return None; }
            buf.truncate(len);
            Some(buf)
        }
    }
    fn mark(pid: i32) -> Option<String> {
        let (env, needle) = (env(pid)?, format!("\0{MARK}="));
        let at = env.windows(needle.len()).position(|w| w == needle.as_bytes())? + needle.len();
        Some(String::from_utf8_lossy(env[at..].split(|b| *b == 0).next()?).into_owned())
    }
    /// Kill whatever is in the session, or carries a mark that `ours` accepts. It takes
    /// both: macOS hides the environment of its own programs, and services leave the session.
    pub fn kill(session: Option<i32>, ours: impl Fn(&str) -> bool) {
        for pid in all().into_iter().filter(|p| *p > 1 && *p != std::process::id() as i32) {
            // SAFETY: getsid only reads, and what gets killed is in a session or carries a mark that Orson made.
            unsafe { if session.is_some_and(|s| libc::getsid(pid) == s) || mark(pid).is_some_and(|m| ours(&m)) { libc::kill(pid, libc::SIGKILL); } }
        }
    }
}
/// Stop agents that a crashed Orson left running.
pub fn sweep() { strays::kill(None, |m| m.split('-').next().and_then(|p| p.parse().ok()).is_some_and(|p| !strays::alive(p))); }
pub fn alive(pid: i32) -> bool { strays::alive(pid) }

/// Where to start things that aren't about a project. Some agents take settings from the folder
/// they start in, so it can't be one that a confined agent could have put something in.
pub const NOWHERE: &str = "/";
/// Run something short and wait for it.
pub fn quick(argv: &[&str], secs: u64) -> Output {
    let argv: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
    run(Run::new(&argv, Path::new(NOWHERE), Duration::from_secs(secs)))
}

pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\u{1b}' { out.push(c); continue; }
        match it.next() {
            // Colours and cursor moves end at the first letter or symbol from @ to ~.
            Some('[') => { while it.next().is_some_and(|c| !('@'..='~').contains(&c)) {} }
            // Titles and links end with a bell or ESC \.
            Some(']') => while let Some(c) = it.next() {
                if c == '\u{7}' { break; }
                if c == '\u{1b}' { it.next(); break; }
            },
            _ => {}
        }
    }
    out
}

/// Where a program is, if it's anywhere.
pub fn which(program: &str) -> Option<std::path::PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let runs = |p: &std::path::PathBuf| p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    if program.contains('/') { return Some(program.into()).filter(runs); }
    std::env::split_paths(&path()).map(|d| d.join(program)).find(runs)
}

/// Where to look for programs. Kept here because the environment itself can't safely
/// change while the engine runs, and installing something can change this.
static PATH: LazyLock<Mutex<OsString>> = LazyLock::new(|| Mutex::new(std::env::var_os("PATH").unwrap_or_default()));
pub fn path() -> OsString { PATH.hold().clone() }
/// Look again after something was installed. Installers add their folder to the settings of
/// the user's shell, but not every shell's, so the usual folders are added either way.
pub fn find_path() {
    let shell = shell_env().into_iter().find(|(k, _)| k == "PATH").map(|(_, v)| v).unwrap_or_default();
    let home = std::env::var("HOME").map(PathBuf::from).unwrap_or_default();
    let usual = [".local/bin", ".opencode/bin", ".grok/bin"].map(|d| home.join(d)).into_iter().chain(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from)).filter(|d| d.is_absolute() && d.is_dir());
    let mut path = PATH.hold();
    *path = joined([shell.as_ref(), path.as_os_str()], usual);
}
/// Every folder once, in the order they come.
fn joined<'a>(paths: impl IntoIterator<Item = &'a OsStr>, more: impl IntoIterator<Item = PathBuf>) -> OsString {
    let mut all: Vec<PathBuf> = vec![];
    for d in paths.into_iter().flat_map(std::env::split_paths).chain(more) { if !d.as_os_str().is_empty() && !all.contains(&d) { all.push(d); } }
    std::env::join_paths(all).unwrap_or_default()
}
fn shell_env() -> Vec<(String, String)> {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
    let out = quick(&[&shell, "-ilc", "printf '\\n__ENV__\\n'; env"], 8);
    let env = out.text.split_once("__ENV__\n").map_or("", |s| s.1);
    env.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

/// Apps opened from the Dock get almost no environment: no PATH to find agents
/// with, and none of the keys some of them sign in with. The user's shell has both.
pub fn load_shell_env() {
    for (k, v) in shell_env() {
        let (k, v) = (k.as_str(), v.as_str());
        let ok = !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !matches!(k, "_" | "PWD" | "OLDPWD" | "SHLVL" | MARK);
        // PATH is worth replacing. Anything else already set was set on purpose.
        if ok && (k == "PATH" || std::env::var_os(k).is_none()) {
            // SAFETY: called once at startup, before any other thread exists.
            unsafe { std::env::set_var(k, v) };
            if k == "PATH" { *PATH.hold() = v.into(); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn newly_installed_programs_are_looked_for_after_the_users_own() {
        let p = joined(["/a:/b".as_ref(), "/b:/c".as_ref()], ["/a", "/d"].map(PathBuf::from));
        assert_eq!(p, "/a:/b:/c:/d");
        assert_eq!(joined(["".as_ref(), "/c".as_ref()], []), "/c", "a shell that says nothing changes nothing");
    }
}
