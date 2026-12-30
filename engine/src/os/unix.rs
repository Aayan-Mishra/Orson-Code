//! macOS and Linux.

use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

pub use std::os::unix::net::{UnixListener, UnixStream};

pub fn real(p: &Path) -> std::io::Result<PathBuf> { p.canonicalize() }
/// Closed to other users of this computer.
pub fn private(p: &Path) -> std::io::Result<()> { std::fs::set_permissions(p, PermissionsExt::from_mode(if p.is_dir() { 0o700 } else { 0o600 })) }
/// Year, month and day where the user is.
pub fn today() -> [i32; 3] {
    // SAFETY: both only write to what they're given.
    let t = unsafe { let (now, mut t) = (libc::time(std::ptr::null_mut()), std::mem::zeroed::<libc::tm>()); libc::localtime_r(&now, &mut t); t };
    [t.tm_year + 1900, t.tm_mon + 1, t.tm_mday]
}
pub fn runs(p: &Path) -> bool { p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0) }
/// The file that runs when someone asks for this one.
pub fn program(p: PathBuf) -> Option<PathBuf> { Some(p).filter(|p| runs(p)) }
pub fn link(target: &Path, at: &Path) -> std::io::Result<()> { std::os::unix::fs::symlink(target, at) }

/// What to start for a line that's written for a shell.
pub fn shell(line: &str) -> Vec<String> { ["/bin/sh", "-c", line].map(String::from).into() }
/// The same, for commands from an agent's maker. A download that fails has to count, even if the shell it's piped to is happy with nothing.
pub fn makers_shell(line: &str) -> Vec<String> { ["bash", "-o", "pipefail", "-c", line].map(String::from).into() }
/// The user's own.
pub fn own_shell() -> Vec<String> { vec![std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into()), "-l".into()] }

pub fn command(argv: &[String]) -> Command { let mut c = Command::new(&argv[0]); c.args(&argv[1..]); c }
/// Without a window of its own.
pub fn quiet(c: &mut Command) -> &mut Command { c }
/// Start it so that it outlives this program and the terminal it's in.
pub fn detach(c: &mut Command) {
    // SAFETY: setsid is safe to call between fork and exec.
    unsafe { c.pre_exec(|| { libc::setsid(); Ok(()) }); }
}
/// A command that puts a program with this name in reach of agents.
pub fn write_command(dir: &Path, name: &str, program: &Path, arg: &str) -> std::io::Result<()> {
    let script = dir.join(name);
    std::fs::write(&script, format!("#!/bin/sh\nexec '{}' {arg} \"$@\"\n", program.to_string_lossy().replace('\'', "'\\''")))?;
    std::fs::set_permissions(&script, PermissionsExt::from_mode(0o755))
}

/// A program and what it starts, for as long as that doesn't leave.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Group(i32);
impl Group {
    /// Its own session, so stopping it also stops everything it started. It also
    /// leaves nothing to ask for a password on, if Orson runs from a terminal.
    pub fn prepare(c: &mut Command) {
        // SAFETY: setsid is safe to call between fork and exec.
        unsafe { c.pre_exec(|| if libc::setsid() < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }) };
    }
    pub fn of(child: &Child) -> Group { Group(child.id() as i32) }
    /// A terminal's first program leads a group of its own.
    pub fn in_terminal(pid: u32) -> Option<Group> { Some(Group(pid as i32)) }
    // SAFETY, for all of these: kill has no memory effects. A negative id addresses the group.
    pub fn ask(self) { unsafe { libc::kill(-self.0, libc::SIGTERM); } }
    pub fn hang_up(self) { unsafe { libc::kill(-self.0, libc::SIGHUP); } }
    pub fn kill(self) { unsafe { libc::kill(-self.0, libc::SIGKILL); } }
    /// Nobody needs it anymore.
    pub fn done(self) {}
    pub fn session(self) -> i32 { self.0 }
}
pub fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only asks whether it exists.
    unsafe { libc::kill(pid, 0) == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM) }
}
/// Ask our own child to stop, and wait a moment for it.
pub fn stop(c: &mut Child) {
    // SAFETY: this is our own child, and it hasn't been waited for yet.
    unsafe { libc::kill(c.id() as i32, libc::SIGTERM) };
    for _ in 0..60 { if c.try_wait().is_ok_and(|s| s.is_some()) { return; } std::thread::sleep(std::time::Duration::from_millis(50)); }
    let _ = c.kill();
    let _ = c.wait();
}

/// Whether the other end of a socket is this user. The folder is closed to others already. This
/// is in case it's somewhere that ignores permissions.
pub fn ours(s: &UnixStream) -> bool {
    use std::os::fd::AsRawFd;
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

/// In bytes.
pub fn memory() -> u64 {
    // SAFETY: sysconf only reads system settings.
    let (pages, size) = unsafe { (libc::sysconf(libc::_SC_PHYS_PAGES), libc::sysconf(libc::_SC_PAGESIZE)) };
    (pages.max(0) as u64) * (size.max(0) as u64)
}
/// This user and their group, as numbers.
pub fn ids() -> (u32, u32) {
    // SAFETY: these only read the current user's ids.
    unsafe { (libc::getuid(), libc::getgid()) }
}
