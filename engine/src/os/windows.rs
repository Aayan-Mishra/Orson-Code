//! Windows 10 and 11.

use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, STILL_ACTIVE};
use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject};
use windows_sys::Win32::System::SystemInformation::{GetLocalTime, GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, CREATE_SUSPENDED, DETACHED_PROCESS, GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA, PROCESS_TERMINATE};

pub use uds_windows::{UnixListener, UnixStream};

/// Windows puts \\?\ in front of these, which Git and most other programs can't work with.
pub fn real(p: &Path) -> std::io::Result<PathBuf> {
    let r = p.canonicalize()?;
    Ok(match r.to_str().and_then(|s| s.strip_prefix(r"\\?\")) { Some(s) => s.strip_prefix(r"UNC\").map_or_else(|| s.into(), |s| format!(r"\\{s}").into()), None => r })
}
/// Nothing to do. What's in a user's own folders is closed to others from the start.
pub fn private(_: &Path) -> std::io::Result<()> { Ok(()) }
/// Year, month and day where the user is.
pub fn today() -> [i32; 3] {
    // SAFETY: it only writes to what it's given.
    let t = unsafe { let mut t = std::mem::zeroed(); GetLocalTime(&mut t); t };
    [t.wYear.into(), t.wMonth.into(), t.wDay.into()]
}
/// What an agent leaves as a program is one because of its name.
pub fn runs(p: &Path) -> bool { p.extension().is_some_and(|x| ENDINGS.iter().chain(&["ps1", "psm1", "vbs", "dll", "msi", "scr"]).any(|e| x.eq_ignore_ascii_case(e))) && p.is_file() }
const ENDINGS: [&str; 4] = ["exe", "com", "cmd", "bat"];
/// The file that runs when someone asks for this one. `claude` can be claude.exe or claude.cmd.
pub fn program(p: PathBuf) -> Option<PathBuf> {
    if p.extension().is_some_and(|x| ENDINGS.iter().any(|e| x.eq_ignore_ascii_case(e))) { return Some(p).filter(|p| p.is_file()); }
    ENDINGS.iter().map(|e| { let mut n = p.clone().into_os_string(); n.push("."); n.push(e); PathBuf::from(n) }).find(|p| p.is_file())
}
/// A link needs a permission most people don't have, but a junction to a folder doesn't.
pub fn link(target: &Path, at: &Path) -> std::io::Result<()> {
    let full = at.parent().unwrap_or(at).join(target);
    if !full.is_dir() { return std::os::windows::fs::symlink_file(target, at).or_else(|_| std::fs::copy(full, at).map(|_| ())); }
    if std::os::windows::fs::symlink_dir(target, at).is_ok() { return Ok(()); }
    let made = quiet(Command::new("cmd.exe").args(["/d", "/c", "mklink", "/J"]).arg(at).arg(real(&full)?)).output()?;
    if made.status.success() { Ok(()) } else { Err(std::io::Error::other(String::from_utf8_lossy(&made.stderr).trim().to_string())) }
}

pub fn shell(line: &str) -> Vec<String> { ["cmd.exe", "/d", "/s", "/c", line].map(String::from).into() }
pub fn makers_shell(line: &str) -> Vec<String> { ["powershell.exe", "-NoLogo", "-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", line].map(String::from).into() }
pub fn own_shell() -> Vec<String> { vec![if crate::proc::which("pwsh").is_some() { "pwsh.exe" } else { "powershell.exe" }.into(), "-NoLogo".into()] }

pub fn command(argv: &[String]) -> Command {
    // cmd takes its line as it is. The quotes an argument usually gets would end up in it.
    if let [sh, flags @ .., line] = argv && sh == "cmd.exe" && flags.last().is_some_and(|f| f == "/c") {
        let mut c = Command::new(sh);
        c.args(flags).raw_arg(format!("\"{line}\""));
        return c;
    }
    let found = crate::proc::which(&argv[0]);
    let mut c = match found.as_deref().and_then(behind) {
        Some((program, Some(script))) => { let mut c = Command::new(program); c.arg(script); c }
        Some((program, None)) => Command::new(program),
        None => Command::new(found.unwrap_or_else(|| argv[0].clone().into())),
    };
    c.args(&argv[1..]);
    c
}
/// What a command that npm made really starts. Going through its .cmd file means going through
/// cmd, which can't pass on more than one line.
fn behind(cmd: &Path) -> Option<(PathBuf, Option<PathBuf>)> {
    if !cmd.extension()?.eq_ignore_ascii_case("cmd") { return None; }
    let text = std::fs::read_to_string(cmd).ok()?;
    let line = text.lines().rev().find(|l| l.contains("%*"))?;
    let inner = line.split('"').rfind(|p| p.starts_with(r"%dp0%\") || p.starts_with(r"%~dp0\"))?;
    let file = real(&cmd.parent()?.join(inner.split_once('\\')?.1)).ok()?;
    if file.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe")) { return Some((file, None)); }
    let node = program(cmd.parent()?.join("node")).or_else(|| crate::proc::which("node"))?;
    std::fs::read_to_string(&file).is_ok_and(|t| t.lines().next().is_some_and(|l| l.contains("node")) || file.extension().is_some_and(|x| x == "js" || x == "mjs" || x == "cjs")).then_some((node, Some(file)))
}
pub fn quiet(c: &mut Command) -> &mut Command { c.creation_flags(CREATE_NO_WINDOW) }
pub fn detach(c: &mut Command) { c.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP); }
/// One for cmd and PowerShell, and one for the agents that use Git's bash.
pub fn write_command(dir: &Path, name: &str, program: &Path, arg: &str) -> std::io::Result<()> {
    let program = program.to_string_lossy();
    std::fs::write(dir.join(format!("{name}.cmd")), format!("@\"{}\" {arg} %*\r\n", program.replace('%', "%%")))?;
    std::fs::write(dir.join(name), format!("#!/bin/sh\nexec '{}' {arg} \"$@\"\n", program.replace('\\', "/").replace('\'', "'\\''")))
}

#[link(name = "ntdll")]
unsafe extern "system" { fn NtResumeProcess(process: HANDLE) -> i32; }

/// A program and all it starts, held together by a job. Nothing in it can leave.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Group(isize);
impl Group {
    /// It waits until it's in its group, or something could slip out before.
    pub fn prepare(c: &mut Command) { c.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP | CREATE_SUSPENDED); }
    pub fn of(child: &Child) -> Group {
        // SAFETY: the child's handle stays open as long as `child`, and it was started suspended.
        unsafe { let g = Group::around(child.as_raw_handle(), true); NtResumeProcess(child.as_raw_handle()); g }
    }
    pub fn in_terminal(pid: u32) -> Option<Group> {
        // SAFETY: a handle is only used if there is one, and closed again.
        unsafe {
            let p = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
            if p.is_null() { return None; }
            // What an installer leaves running should stay.
            let g = Group::around(p, false);
            CloseHandle(p);
            Some(g)
        }
    }
    /// With `strict` it all ends with Orson, even if that crashes.
    unsafe fn around(process: HANDLE, strict: bool) -> Group {
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if strict {
                let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size_of_val(&limits) as u32);
            }
            AssignProcessToJobObject(job, process);
            Group(job as isize)
        }
    }
    // SAFETY, for both: `done` is only called by whoever takes the group out of use.
    pub fn kill(self) { unsafe { TerminateJobObject(self.0 as HANDLE, 1); } }
    pub fn done(self) { unsafe { CloseHandle(self.0 as HANDLE); } }
    /// There is no polite way that every program understands.
    pub fn ask(self) { self.kill(); }
    pub fn hang_up(self) { self.kill(); }
}
pub fn alive(pid: i32) -> bool {
    // SAFETY: a handle is only used if there is one, and closed again.
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid as u32);
        if p.is_null() { return std::io::Error::last_os_error().raw_os_error() == Some(5); }
        let mut code = 0;
        let ok = GetExitCodeProcess(p, &mut code) != 0 && code == STILL_ACTIVE as u32;
        CloseHandle(p);
        ok
    }
}
pub fn stop(c: &mut Child) { let _ = c.kill(); let _ = c.wait(); }

/// The socket is a file in the user's own folder, and it takes the right to write there to connect.
pub fn ours(_: &UnixStream) -> bool { true }
pub fn memory() -> u64 {
    // SAFETY: the struct says how big it is, and all zeros is fine for the rest.
    unsafe { let mut m: MEMORYSTATUSEX = std::mem::zeroed(); m.dwLength = size_of::<MEMORYSTATUSEX>() as u32; if GlobalMemoryStatusEx(&mut m) == 0 { 0 } else { m.ullTotalPhys } }
}
pub fn ids() -> (u32, u32) { (0, 0) }
