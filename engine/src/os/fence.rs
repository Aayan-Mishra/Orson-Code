//! Windows has no command that confines another one, so Orson brings its own.
//!
//! `orson fence <file> -- <command>` starts the command on a lower level than everything else the
//! user runs. Windows has these levels to keep web pages away from people's files: whatever a
//! program's rights are, it can only change what's marked with its own level or a lower one. That
//! goes for files, the registry, other programs and the sockets they listen on.
//!
//! There are two. An agent that may only look runs on the lowest, and gets its own settings and a
//! folder for temporary files on that level. One that may change things runs on the level between
//! that and everything else, and so do the folders it works in.
//!
//! Reading isn't affected, and two agents on the same level can change each other's folders.
//!
//! If anything here goes wrong, the command doesn't start.

use super::imp::command;
use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use std::io::{Error, Result};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, ERROR_SUCCESS, GENERIC_ALL, HANDLE, HANDLE_FLAG_INHERIT, LocalFree, SetHandleInformation, WAIT_OBJECT_0};
use windows_sys::Win32::Security::Authorization::{DENY_ACCESS, EXPLICIT_ACCESS_W, GRANT_ACCESS, GetNamedSecurityInfoW, NO_MULTIPLE_TRUSTEE, SE_FILE_OBJECT, SetEntriesInAclW, SetNamedSecurityInfoW, TRUSTEE_IS_SID, TRUSTEE_IS_UNKNOWN, TRUSTEE_W};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_REVISION, AddMandatoryAce, AllocateAndInitializeSid, CreateRestrictedToken, CreateWellKnownSid, DACL_SECURITY_INFORMATION, DISABLE_MAX_PRIVILEGE, EqualSid, FreeSid, GetAce, GetTokenInformation, INHERITED_ACE, InitializeAcl, LABEL_SECURITY_INFORMATION,
    LUA_TOKEN, NO_INHERITANCE, PSID, SECURITY_MAX_SID_SIZE, SID_AND_ATTRIBUTES, SID_IDENTIFIER_AUTHORITY, SUB_CONTAINERS_AND_OBJECTS_INHERIT, SetTokenInformation, TOKEN_ALL_ACCESS, TOKEN_DEFAULT_DACL, TOKEN_GROUPS, TOKEN_MANDATORY_LABEL, TOKEN_USER, TokenDefaultDacl, TokenGroups, TokenIntegrityLevel, TokenUser, WinLocalSystemSid,
};
use windows_sys::Win32::Storage::FileSystem::FILE_DELETE_CHILD;
use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_UILIMIT_DESKTOP, JOB_OBJECT_UILIMIT_DISPLAYSETTINGS, JOB_OBJECT_UILIMIT_EXITWINDOWS, JOB_OBJECT_UILIMIT_GLOBALATOMS, JOB_OBJECT_UILIMIT_HANDLES, JOB_OBJECT_UILIMIT_READCLIPBOARD, JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS, JOB_OBJECT_UILIMIT_WRITECLIPBOARD, JOBOBJECT_BASIC_UI_RESTRICTIONS, JobObjectBasicUIRestrictions, SetInformationJobObject};
use windows_sys::Win32::System::Threading::{CREATE_SUSPENDED, CreateProcessAsUserW, GetCurrentProcess, GetExitCodeProcess, INFINITE, OpenProcessToken, PROCESS_INFORMATION, ResumeThread, STARTF_USESTDHANDLES, STARTUPINFOW, TerminateProcess, WaitForSingleObject};

/// What the command may change: `open` always, `work` if it isn't only `looking`. And what in there it may not.
#[derive(Default, Serialize, Deserialize)]
pub struct Fence { pub open: Vec<PathBuf>, pub work: Vec<PathBuf>, pub closed: Vec<PathBuf>, pub looking: bool }
impl Fence {
    /// In a file, because a command line has a length limit, and where agents can't change it.
    /// It's read once. If it can't be written, there is nothing to read and nothing starts.
    pub fn write_down(&self, data_dir: &Path) -> String {
        let (dir, name) = (data_dir.join("fences"), crate::vm::id());
        let file = dir.join(name);
        let _ = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&file, serde_json::to_vec(self).unwrap_or_default()));
        file.to_string_lossy().into()
    }
}

/// Windows calls the first one low and the last one medium. Anything between them is fine too.
const LOOK: u32 = 0x1000;
const WORK: u32 = 0x1800;
const USUAL: u32 = 0x2000;

fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> { s.as_ref().encode_wide().chain([0]).collect() }
fn ok(r: i32) -> Result<()> { if r == 0 { Err(Error::last_os_error()) } else { Ok(()) } }
fn code(r: u32) -> Result<()> { if r == ERROR_SUCCESS { Ok(()) } else { Err(Error::from_raw_os_error(r as i32)) } }

/// One of Windows' identities. Levels are written down as one too.
struct Id(PSID);
impl Id {
    fn level(level: u32) -> Result<Id> {
        let (labels, mut sid) = (SID_IDENTIFIER_AUTHORITY { Value: [0, 0, 0, 0, 0, 16] }, null_mut());
        // SAFETY: one number is given and the count says so.
        ok(unsafe { AllocateAndInitializeSid(&labels, 1, level, 0, 0, 0, 0, 0, 0, 0, &mut sid) })?;
        Ok(Id(sid))
    }
}
// SAFETY: it came from AllocateAndInitializeSid.
impl Drop for Id { fn drop(&mut self) { unsafe { FreeSid(self.0); } } }

fn entry(sid: PSID, rights: u32, deny: bool, inherit: bool) -> EXPLICIT_ACCESS_W {
    EXPLICIT_ACCESS_W {
        grfAccessPermissions: rights, grfAccessMode: if deny { DENY_ACCESS } else { GRANT_ACCESS }, grfInheritance: if inherit { SUB_CONTAINERS_AND_OBJECTS_INHERIT } else { NO_INHERITANCE },
        Trustee: TRUSTEE_W { pMultipleTrustee: null_mut(), MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE, TrusteeForm: TRUSTEE_IS_SID, TrusteeType: TRUSTEE_IS_UNKNOWN, ptstrName: sid.cast() },
    }
}
/// Which kind of permission this is, whether it came from the folder above, and who it's about.
/// SAFETY: `acl` has to be a list from Windows, or null.
unsafe fn entries(acl: *const ACL) -> Vec<(u8, bool, PSID)> {
    if acl.is_null() { return vec![]; }
    unsafe {
        (0..(*acl).AceCount as u32).filter_map(|i| {
            let mut ace = null_mut::<c_void>();
            if GetAce(acl, i, &mut ace) == 0 { return None; }
            let head = &*ace.cast::<ACE_HEADER>();
            // All the kinds that matter here look the same.
            Some((head.AceType, head.AceFlags as u32 & INHERITED_ACE != 0, (&raw const (*ace.cast::<ACCESS_ALLOWED_ACE>()).SidStart).cast_mut().cast()))
        }).collect()
    }
}
/// Change who may do what with a file or folder. The user already may, unless they only own it.
fn permit(p: &Path, who: &EXPLICIT_ACCESS_W, already: impl Fn(&[(u8, bool, PSID)]) -> bool) -> Result<()> {
    let name = wide(p);
    let (mut acl, mut all) = (null_mut::<ACL>(), null_mut::<c_void>());
    // SAFETY: what Windows hands out is used while `all` lives, and freed once.
    unsafe {
        code(GetNamedSecurityInfoW(name.as_ptr(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, null_mut(), null_mut(), &mut acl, null_mut(), &mut all))?;
        let r = if already(&entries(acl)) { Ok(()) } else {
            let mut list = null_mut::<ACL>();
            code(SetEntriesInAclW(1, who, acl, &mut list)).and_then(|_| {
                let r = code(SetNamedSecurityInfoW(name.as_ptr(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, null_mut(), null_mut(), list, null()));
                LocalFree(list.cast());
                r
            })
        };
        LocalFree(all);
        r
    }
}
/// Put a file, or a folder and all that's in it, on a level. Unless it is already.
fn mark(p: &Path, level: u32, user: PSID) -> Result<()> {
    const LABEL: u8 = 0x11;
    const NO_WRITE_UP: u32 = 1;
    let (name, id) = (wide(p), Id::level(level)?);
    // SAFETY: what Windows hands out is used while `all` lives, and freed once. `list` has room for one label.
    unsafe {
        let (mut now, mut all) = (null_mut::<ACL>(), null_mut::<c_void>());
        code(GetNamedSecurityInfoW(name.as_ptr(), SE_FILE_OBJECT, LABEL_SECURITY_INFORMATION, null_mut(), null_mut(), null_mut(), &mut now, &mut all))?;
        let there = entries(now).first().is_some_and(|(kind, inherited, sid)| *kind == LABEL && !inherited && EqualSid(*sid, id.0) != 0);
        LocalFree(all);
        if there { return Ok(()); }
        let mut list = [0u64; 16];
        ok(InitializeAcl(list.as_mut_ptr().cast(), size_of_val(&list) as u32, ACL_REVISION))?;
        ok(AddMandatoryAce(list.as_mut_ptr().cast(), ACL_REVISION, if p.is_dir() { SUB_CONTAINERS_AND_OBJECTS_INHERIT } else { NO_INHERITANCE }, NO_WRITE_UP, id.0))?;
        let set = || SetNamedSecurityInfoW(name.as_ptr(), SE_FILE_OBJECT, LABEL_SECURITY_INFORMATION, null_mut(), null_mut(), null(), list.as_ptr().cast());
        let mut r = set();
        if r == ERROR_ACCESS_DENIED {
            // Outside of their own folder, people can change what they made but not its level. As the owner they can allow themselves to.
            permit(p, &entry(user, GENERIC_ALL, false, p.is_dir()), |_| false)?;
            r = set();
        }
        code(r)
    }
}
/// Something in a folder can also be deleted or moved with rights to the folder, and those don't
/// depend on the thing's own level. Without that right it's up to each file, where the user has it anyway.
fn hold_on(dir: &Path, user: PSID) -> Result<()> {
    // SAFETY: both are identities from Windows.
    permit(dir, &entry(user, FILE_DELETE_CHILD, true, false), |l| l.iter().any(|(kind, inherited, sid)| *kind == 1 && !inherited && unsafe { EqualSid(*sid, user) } != 0))
}

/// Something about a token, in a buffer that's aligned for it.
fn about(token: HANDLE, what: i32) -> Result<Vec<u64>> {
    let mut len = 0;
    // SAFETY: the first call only asks for the size, and the second gets that much.
    unsafe {
        GetTokenInformation(token, what, null_mut(), 0, &mut len);
        let mut buf = vec![0u64; (len as usize).div_ceil(8).max(1)];
        ok(GetTokenInformation(token, what, buf.as_mut_ptr().cast(), len, &mut len))?;
        Ok(buf)
    }
}
/// The user's own token, on another level and without what administrators may do.
struct Token { handle: HANDLE, user: Vec<u64> }
impl Token {
    fn on(level: u32) -> Result<Token> {
        const LOGON: u32 = 0xC000_0000;
        const INTEGRITY: u32 = 0x20;
        // SAFETY: every buffer is as big as Windows is told and outlives the calls that use it.
        unsafe {
            let (mut own, mut handle) = (null_mut(), null_mut());
            ok(OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &mut own))?;
            let (user, groups) = (about(own, TokenUser)?, about(own, TokenGroups)?);
            ok(CreateRestrictedToken(own, DISABLE_MAX_PRIVILEGE | LUA_TOKEN, 0, null(), 0, null(), 0, null(), &mut handle))?;
            CloseHandle(own);
            let t = Token { handle, user };
            let id = Id::level(level)?;
            let label = TOKEN_MANDATORY_LABEL { Label: SID_AND_ATTRIBUTES { Sid: id.0, Attributes: INTEGRITY } };
            ok(SetTokenInformation(handle, TokenIntegrityLevel, (&raw const label).cast(), size_of_val(&label) as u32))?;
            // An administrator's programs make things for administrators, which this no longer is. So what it makes is for the user.
            let mut system = vec![0u64; (SECURITY_MAX_SID_SIZE as usize).div_ceil(8)];
            let mut len = SECURITY_MAX_SID_SIZE;
            ok(CreateWellKnownSid(WinLocalSystemSid, null_mut(), system.as_mut_ptr().cast(), &mut len))?;
            let groups = &*groups.as_ptr().cast::<TOKEN_GROUPS>();
            let session = std::slice::from_raw_parts(groups.Groups.as_ptr(), groups.GroupCount as usize).iter().find(|g| g.Attributes & LOGON == LOGON).map(|g| g.Sid);
            let may: Vec<EXPLICIT_ACCESS_W> = [t.user(), system.as_mut_ptr().cast()].into_iter().chain(session).map(|s| entry(s, GENERIC_ALL, false, false)).collect();
            let mut acl = null_mut();
            code(SetEntriesInAclW(may.len() as u32, may.as_ptr(), null(), &mut acl))?;
            let usual = TOKEN_DEFAULT_DACL { DefaultDacl: acl };
            let r = ok(SetTokenInformation(handle, TokenDefaultDacl, (&raw const usual).cast(), size_of_val(&usual) as u32));
            LocalFree(acl.cast());
            r.map(|_| t)
        }
    }
    // SAFETY: Windows filled it in.
    fn user(&self) -> PSID { unsafe { (*self.user.as_ptr().cast::<TOKEN_USER>()).User.Sid } }
}
// SAFETY: it's open until now.
impl Drop for Token { fn drop(&mut self) { unsafe { CloseHandle(self.handle); } } }
/// Whether this Windows can do it.
pub fn possible() -> Result<()> { Token::on(LOOK).and(Token::on(WORK)).map(|_| ()) }

/// The way programs take a command line apart.
fn quoted(arg: &str, line: &mut String) {
    line.push('"');
    let mut slashes = 0;
    for c in arg.chars() {
        // Only those in front of a quote mean something.
        if c == '"' { line.extend(std::iter::repeat_n('\\', slashes + 1)); }
        slashes = if c == '\\' { slashes + 1 } else { 0 };
        line.push(c);
    }
    line.extend(std::iter::repeat_n('\\', slashes));
    line.push('"');
}
/// Start this program again on the other side, to start the command from there.
fn across(f: &Fence, argv: &[String]) -> Result<i32> {
    let token = Token::on(if f.looking { LOOK } else { WORK })?;
    let named = |p: &Path, e: Error| Error::other(format!("{}: {e}", p.display()));
    let places = || f.open.iter().map(|p| (p, LOOK)).chain(f.work.iter().map(|p| (p, WORK))).filter(|(p, _)| p.exists());
    // First what's closed, so there's no moment in which it isn't.
    for c in f.closed.iter().filter(|c| c.exists()) {
        mark(c, USUAL, token.user()).map_err(|e| named(c, e))?;
        if let Some(dir) = c.parent().filter(|d| places().any(|(p, _)| d.starts_with(p))) { hold_on(dir, token.user()).map_err(|e| named(dir, e))?; }
    }
    for (p, level) in places() { mark(p, level, token.user()).map_err(|e| named(p, e))?; }
    let me = std::env::current_exe()?;
    let mut line = String::new();
    quoted(&me.to_string_lossy(), &mut line);
    line += " go";
    for a in argv { line.push(' '); quoted(a, &mut line); }
    let (me, mut line) = (wide(me), wide(line));
    // SAFETY: handles are used while they're open, and everything pointed to outlives the calls.
    unsafe {
        let mut si: STARTUPINFOW = std::mem::zeroed();
        (si.cb, si.dwFlags) = (size_of::<STARTUPINFOW>() as u32, STARTF_USESTDHANDLES);
        (si.hStdInput, si.hStdOutput, si.hStdError) = (GetStdHandle(STD_INPUT_HANDLE), GetStdHandle(STD_OUTPUT_HANDLE), GetStdHandle(STD_ERROR_HANDLE));
        for h in [si.hStdInput, si.hStdOutput, si.hStdError] { SetHandleInformation(h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT); }
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        ok(CreateProcessAsUserW(token.handle, me.as_ptr(), line.as_mut_ptr(), null(), null(), 1, CREATE_SUSPENDED, null(), null(), &si, &mut pi))?;
        // Other programs' windows and the clipboard are off limits, or it could type into them.
        let (job, no) = (CreateJobObjectW(null(), null()), JOBOBJECT_BASIC_UI_RESTRICTIONS { UIRestrictionsClass: JOB_OBJECT_UILIMIT_DESKTOP | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS | JOB_OBJECT_UILIMIT_EXITWINDOWS | JOB_OBJECT_UILIMIT_GLOBALATOMS | JOB_OBJECT_UILIMIT_HANDLES | JOB_OBJECT_UILIMIT_READCLIPBOARD | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS | JOB_OBJECT_UILIMIT_WRITECLIPBOARD });
        let held = ok(SetInformationJobObject(job, JobObjectBasicUIRestrictions, (&raw const no).cast(), size_of_val(&no) as u32)).and_then(|_| ok(AssignProcessToJobObject(job, pi.hProcess)));
        if let Err(e) = held { TerminateProcess(pi.hProcess, 1); return Err(e); }
        ResumeThread(pi.hThread);
        if WaitForSingleObject(pi.hProcess, INFINITE) != WAIT_OBJECT_0 { return Err(Error::last_os_error()); }
        let mut code = 1;
        ok(GetExitCodeProcess(pi.hProcess, &mut code))?;
        Ok(code as i32)
    }
}

/// `fence <file with a Fence> -- <command>`.
pub fn main(args: &[String]) -> i32 {
    let [fence, dashes, argv @ ..] = args else { return 2 };
    let text = std::fs::read(fence);
    let _ = std::fs::remove_file(fence);
    let Some(f) = text.ok().and_then(|t| serde_json::from_slice::<Fence>(&t).ok()).filter(|_| dashes == "--" && !argv.is_empty()) else { eprintln!("Orson couldn't confine this, so it didn't start."); return 2 };
    across(&f, argv).unwrap_or_else(|e| { eprintln!("Orson couldn't confine this, so it didn't start: {e}"); 1 })
}
/// `go <command>`: start it from here, in the same terminal if there is one.
pub fn go(argv: &[String]) -> i32 {
    if argv.is_empty() { return 2; }
    match command(argv).status() {
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => { eprintln!("{}: {e}", argv[0]); 127 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn arguments_arrive_as_they_were() {
        let q = |s: &str| { let mut l = String::new(); quoted(s, &mut l); l };
        for (from, to) in [("a b", r#""a b""#), (r#"say "hi""#, r#""say \"hi\"""#), (r"C:\x\", r#""C:\x\\""#), (r#"\\""#, r#""\\\\\"""#), ("", r#""""#)] { assert_eq!(q(from), to); }
    }
}
