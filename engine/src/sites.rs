//! Websites being served on this computer, to look at in Orson's browser.

use crate::Hold;
use crate::proc;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// `own` means it runs in the folder that was asked about.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Site { pub port: u16, pub program: String, pub folder: String, pub own: bool }

#[derive(Debug, PartialEq)]
struct Listening { pid: i32, program: String, port: u16 }

/// Programs that wait for connections, and the folders they were started in.
#[cfg(target_os = "macos")]
fn listening() -> (Vec<Listening>, HashMap<i32, PathBuf>) {
    let all = parse(&proc::quick(&["/usr/sbin/lsof", "-nP", "-iTCP", "-sTCP:LISTEN", "-Fpcn"], 5).text);
    let pids = all.iter().map(|l| l.pid.to_string()).collect::<HashSet<_>>().into_iter().collect::<Vec<_>>().join(",");
    if pids.is_empty() { return (all, HashMap::new()); }
    let (mut folders, mut pid) = (HashMap::new(), 0);
    for l in proc::quick(&["/usr/sbin/lsof", "-a", "-d", "cwd", "-p", &pids, "-Fpn"], 5).text.lines() {
        match l.split_at_checked(1) { Some(("p", p)) => pid = p.parse().unwrap_or(0), Some(("n", path)) => { folders.insert(pid, path.into()); } _ => {} }
    }
    (all, folders)
}
/// What `lsof -Fpcn` says: a line per fact, starting with what it's about.
#[cfg(any(target_os = "macos", test))]
fn parse(text: &str) -> Vec<Listening> {
    let (mut all, mut pid, mut program) = (vec![], 0, String::new());
    for l in text.lines() {
        match l.split_at_checked(1) {
            Some(("p", p)) => pid = p.parse().unwrap_or(0),
            Some(("c", c)) => program = c.into(),
            Some(("n", at)) => if let Some(port) = at.rsplit(':').next().and_then(|p| p.parse().ok()) { all.push(Listening { pid, program: program.clone(), port }); },
            _ => {}
        }
    }
    all
}
#[cfg(target_os = "linux")]
fn listening() -> (Vec<Listening>, HashMap<i32, PathBuf>) {
    // Each line has the address in hex, the state (0A is listening) and the socket's number.
    let sockets: HashMap<String, u16> = ["/proc/net/tcp", "/proc/net/tcp6"].iter().filter_map(|f| std::fs::read_to_string(f).ok()).flat_map(|t| t.lines().skip(1).filter_map(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.get(3) != Some(&"0A") { return None; }
        Some((f.get(9)?.to_string(), u16::from_str_radix(f[1].rsplit(':').next()?, 16).ok()?))
    }).collect::<Vec<_>>()).collect();
    let (mut all, mut folders) = (vec![], HashMap::new());
    for p in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(pid) = p.file_name().to_str().and_then(|n| n.parse::<i32>().ok()) else { continue };
        let ports: HashSet<u16> = std::fs::read_dir(p.path().join("fd")).into_iter().flatten().flatten().filter_map(|f| {
            let to = std::fs::read_link(f.path()).ok()?;
            sockets.get(to.to_str()?.strip_prefix("socket:[")?.strip_suffix(']')?).copied()
        }).collect();
        if ports.is_empty() { continue; }
        let program = std::fs::read_to_string(p.path().join("comm")).unwrap_or_default().trim().to_string();
        if let Ok(f) = std::fs::read_link(p.path().join("cwd")) { folders.insert(pid, f); }
        all.extend(ports.into_iter().map(|port| Listening { pid, program: program.clone(), port }));
    }
    (all, folders)
}
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn listening() -> (Vec<Listening>, HashMap<i32, PathBuf>) { Default::default() }

/// Whether it answers the way websites do. Databases and debuggers wait for connections too.
fn answers(port: u16) -> bool {
    [SocketAddr::from((Ipv4Addr::LOCALHOST, port)), SocketAddr::from((Ipv6Addr::LOCALHOST, port))].iter().any(|at| {
        let Ok(mut s) = TcpStream::connect_timeout(at, Duration::from_millis(300)) else { return false };
        let _ = s.set_read_timeout(Some(Duration::from_millis(1_500)));
        let mut start = [0u8; 5];
        write!(s, "HEAD / HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n").is_ok() && s.read_exact(&mut start).is_ok() && &start == b"HTTP/"
    })
}

/// Agents talk to their own windows and tools this way. That's nothing to look at.
const NOT_SITES: &[&str] = &["claude", "codex", "agy", "grok", "muse", "devin", "opencode", "ollama"];

/// The ones known to answer, so each is only asked until it does.
#[derive(Default)]
pub struct Sites(Mutex<HashSet<(i32, u16)>>);
impl Sites {
    /// Those running in `own`, and other projects of the user's. Not what's in `hidden`, nor what the system or an app runs for itself.
    pub fn look(&self, own: &Path, hidden: &Path) -> Vec<Site> {
        let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.into());
        let (own, hidden, home) = (real(own), real(hidden), real(Path::new(&std::env::var("HOME").unwrap_or("/".into()))));
        let (all, folders) = listening();
        let mut found: Vec<((i32, u16), Site)> = vec![];
        for l in all {
            let Some(folder) = folders.get(&l.pid).filter(|_| l.pid != std::process::id() as i32) else { continue };
            let mine = folder.starts_with(&own);
            let someones = folder != Path::new("/") && *folder != home && !folder.starts_with(&hidden) && !["/Applications", "/System", "/Library", "/usr", "/var", "/private/var", "/opt"].iter().any(|d| folder.starts_with(d)) && !folder.starts_with(home.join("Library"));
            if !(mine || someones) || NOT_SITES.contains(&l.program.as_str()) || found.iter().any(|(_, s)| s.port == l.port) { continue; }
            found.push(((l.pid, l.port), Site { port: l.port, program: l.program, folder: folder.file_name().map_or(String::new(), |n| n.to_string_lossy().into()), own: mine }));
        }
        let known = self.0.hold().clone();
        let here: HashSet<(i32, u16)> = std::thread::scope(|s| {
            let asked: Vec<_> = found.iter().map(|(k, _)| (*k, (!known.contains(k)).then(|| s.spawn(|| answers(k.1))))).collect();
            asked.into_iter().filter_map(|(k, a)| a.is_none_or(|a| a.join().unwrap_or(false)).then_some(k)).collect()
        });
        found.retain(|(k, _)| here.contains(k));
        *self.0.hold() = here;
        found.sort_by_key(|(_, s)| (!s.own, s.port));
        found.into_iter().map(|(_, s)| s).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lsof_is_understood() {
        let l = |pid, program: &str, port| Listening { pid, program: program.into(), port };
        assert_eq!(parse("p12\ncnode\nf23\nn127.0.0.1:5173\nf24\nn[::1]:5173\np40\ncPython\nf3\nn*:8000\n"), [l(12, "node", 5173), l(12, "node", 5173), l(40, "Python", 8000)]);
        assert_eq!(parse(""), []);
    }
}
