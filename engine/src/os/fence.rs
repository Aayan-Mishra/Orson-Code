//! Windows has no command that confines another one, so Orson brings its own.
//!
//! `orson fence <file> -- <command>` starts the command with a token that Windows checks twice
//! whenever something is written: once as the user, and once as a short list of made-up identities.
//! Each folder an agent may write to has one, and says so in its permissions. Nothing else does, so
//! everything else stays as it is: files, the registry, and the pipes other programs listen on.
//! What's written in a folder's permissions means nothing to anyone without that identity.
//!
//! Reading isn't checked twice. Programs would no longer find their own settings.
//!
//! If anything here goes wrong, the command doesn't start.

use super::imp::command;
use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use std::io::{Error, Result};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, GENERIC_ALL, HANDLE, HANDLE_FLAG_INHERIT, LocalFree, SetHandleInformation, WAIT_OBJECT_0};
use windows_sys::Win32::Security::Authorization::{DENY_ACCESS, EXPLICIT_ACCESS_W, GRANT_ACCESS, GetNamedSecurityInfoW, NO_MULTIPLE_TRUSTEE, SE_FILE_OBJECT, SetEntriesInAclW, SetNamedSecurityInfoW, TRUSTEE_IS_SID, TRUSTEE_IS_UNKNOWN, TRUSTEE_W};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, AllocateAndInitializeSid, CreateRestrictedToken, CreateWellKnownSid, DACL_SECURITY_INFORMATION, DISABLE_MAX_PRIVILEGE, EqualSid, FreeSid, GetAce, GetTokenInformation, INHERITED_ACE, LUA_TOKEN, NO_INHERITANCE, PSID, SECURITY_MAX_SID_SIZE,
    SID_AND_ATTRIBUTES, SID_IDENTIFIER_AUTHORITY, SUB_CONTAINERS_AND_OBJECTS_INHERIT, SetTokenInformation, TOKEN_ALL_ACCESS, TOKEN_DEFAULT_DACL, TOKEN_GROUPS, TOKEN_USER, TokenDefaultDacl, TokenGroups, TokenUser, WRITE_RESTRICTED, WinLocalSystemSid, WinWorldSid,
};
use windows_sys::Win32::Storage::FileSystem::{DELETE, FILE_APPEND_DATA, FILE_DELETE_CHILD, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_WRITE_ATTRIBUTES, FILE_WRITE_DATA, FILE_WRITE_EA, WRITE_DAC, WRITE_OWNER};
use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_UILIMIT_DESKTOP, JOB_OBJECT_UILIMIT_DISPLAYSETTINGS, JOB_OBJECT_UILIMIT_EXITWINDOWS, JOB_OBJECT_UILIMIT_GLOBALATOMS, JOB_OBJECT_UILIMIT_HANDLES, JOB_OBJECT_UILIMIT_READCLIPBOARD, JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS, JOB_OBJECT_UILIMIT_WRITECLIPBOARD, JOBOBJECT_BASIC_UI_RESTRICTIONS, JobObjectBasicUIRestrictions, SetInformationJobObject};
use windows_sys::Win32::System::Threading::{CREATE_SUSPENDED, CreateProcessAsUserW, GetCurrentProcess, GetExitCodeProcess, INFINITE, OpenProcessToken, PROCESS_INFORMATION, ResumeThread, STARTF_USESTDHANDLES, STARTUPINFOW, TerminateProcess, WaitForSingleObject};

/// Folders and files the command may change, and what in there it may not.
#[derive(Default, Serialize, Deserialize)]
pub struct Fence { pub open: Vec<PathBuf>, pub closed: Vec<PathBuf> }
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

/// Everything needed to change what's in a folder, but not who else may. Deleting is up to each file, so that one can be kept.
const CHANGE: u32 = FILE_GENERIC_READ | FILE_GENERIC_WRITE | FILE_GENERIC_EXECUTE | DELETE;
const NEVER: u32 = FILE_WRITE_DATA | FILE_APPEND_DATA | FILE_WRITE_EA | FILE_WRITE_ATTRIBUTES | FILE_DELETE_CHILD | DELETE | WRITE_DAC | WRITE_OWNER;

fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> { s.as_ref().encode_wide().chain([0]).collect() }
fn ok(r: i32) -> Result<()> { if r == 0 { Err(Error::last_os_error()) } else { Ok(()) } }
fn code(r: u32) -> Result<()> { if r == ERROR_SUCCESS { Ok(()) } else { Err(Error::from_raw_os_error(r as i32)) } }

/// A place to keep one of Windows' identities in.
struct Id(PSID);
impl Id {
    /// Made from the path, so it's the same every time and means nothing anywhere else.
    fn of(p: &Path) -> Result<Id> {
        let (mut parts, text) = ([0u32; 4], p.to_string_lossy().to_lowercase());
        for (i, x) in parts.iter_mut().enumerate() {
            // FNV-1a, started differently for each part.
            let h = text.bytes().fold(0xcbf2_9ce4_8422_2325u64 ^ (i as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15), |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
            *x = (h ^ (h >> 32)) as u32;
        }
        // 9 is for programs that make up their own. The first number says it's Orson's.
        let (nine, mut sid) = (SID_IDENTIFIER_AUTHORITY { Value: [0, 0, 0, 0, 0, 9] }, null_mut());
        // SAFETY: five numbers are given and the count says so.
        ok(unsafe { AllocateAndInitializeSid(&nine, 5, 0x4f72_736f, parts[0], parts[1], parts[2], parts[3], 0, 0, 0, &mut sid) })?;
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
/// Put an identity in a file's or folder's permissions, unless it's in there already.
fn mark(p: &Path, id: &Id, deny: bool) -> Result<()> {
    let name = wide(p);
    let (mut acl, mut all) = (null_mut::<ACL>(), null_mut::<c_void>());
    // SAFETY: what Windows hands out is used while `all` lives, and freed once.
    unsafe {
        code(GetNamedSecurityInfoW(name.as_ptr(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, null_mut(), null_mut(), &mut acl, null_mut(), &mut all))?;
        let there = !acl.is_null() && (0..(*acl).AceCount as u32).any(|i| {
            let mut ace = null_mut::<c_void>();
            if GetAce(acl, i, &mut ace) == 0 { return false; }
            let head = &*ace.cast::<ACE_HEADER>();
            // Types 0 and 1 allow and deny, and look the same.
            head.AceType == u8::from(deny) && head.AceFlags as u32 & INHERITED_ACE == 0 && EqualSid((&raw const (*ace.cast::<ACCESS_ALLOWED_ACE>()).SidStart).cast_mut().cast(), id.0) != 0
        });
        // Without a list everyone may do anything, and the second check passes as well.
        let r = if there || acl.is_null() { Ok(()) } else {
            let (new, mut list) = (entry(id.0, if deny { NEVER } else { CHANGE }, deny, p.is_dir()), null_mut::<ACL>());
            code(SetEntriesInAclW(1, &new, acl, &mut list)).and_then(|_| {
                let r = code(SetNamedSecurityInfoW(name.as_ptr(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, null_mut(), null_mut(), list, null()));
                LocalFree(list.cast());
                r
            })
        };
        LocalFree(all);
        r
    }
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
/// The user's own token with the second check added.
fn token(ids: &[Id]) -> Result<HANDLE> {
    const LOGON: u32 = 0xC000_0000;
    // SAFETY: every buffer is as big as Windows is told and outlives the calls that use it.
    unsafe {
        let mut own = null_mut();
        ok(OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &mut own))?;
        let known = |which| -> Result<Vec<u64>> { let mut sid = vec![0u64; (SECURITY_MAX_SID_SIZE as usize).div_ceil(8)]; let mut len = SECURITY_MAX_SID_SIZE; ok(CreateWellKnownSid(which, null_mut(), sid.as_mut_ptr().cast(), &mut len))?; Ok(sid) };
        let (mut everyone, mut system) = (known(WinWorldSid)?, known(WinLocalSystemSid)?);
        let (user, groups) = (about(own, TokenUser)?, about(own, TokenGroups)?);
        let groups = &*groups.as_ptr().cast::<TOKEN_GROUPS>();
        // This sign-in. Programs with a window need it for the desktop.
        let session = std::slice::from_raw_parts(groups.Groups.as_ptr(), groups.GroupCount as usize).iter().find(|g| g.Attributes & LOGON == LOGON).map(|g| g.Sid);
        let list: Vec<SID_AND_ATTRIBUTES> = ids.iter().map(|i| i.0).chain([everyone.as_mut_ptr().cast()]).chain(session).map(|sid| SID_AND_ATTRIBUTES { Sid: sid, Attributes: 0 }).collect();
        let mut new = null_mut();
        ok(CreateRestrictedToken(own, DISABLE_MAX_PRIVILEGE | LUA_TOKEN | WRITE_RESTRICTED, 0, null(), 0, null(), list.len() as u32, list.as_ptr(), &mut new))?;
        CloseHandle(own);
        // What it makes for itself, such as pipes, has to pass the second check too.
        let user = (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        let may: Vec<EXPLICIT_ACCESS_W> = [user, system.as_mut_ptr().cast()].into_iter().chain(session).chain(ids.first().map(|i| i.0)).map(|s| entry(s, GENERIC_ALL, false, false)).collect();
        let mut acl = null_mut();
        code(SetEntriesInAclW(may.len() as u32, may.as_ptr(), null(), &mut acl))?;
        let usual = TOKEN_DEFAULT_DACL { DefaultDacl: acl };
        let r = ok(SetTokenInformation(new, TokenDefaultDacl, (&raw const usual).cast(), size_of_val(&usual) as u32));
        LocalFree(acl.cast());
        r.map(|_| new)
    }
}
/// Whether this Windows can do it.
pub fn possible() -> Result<()> {
    // SAFETY: the token isn't used after this.
    token(&[Id::of(Path::new("test"))?]).map(|t| unsafe { CloseHandle(t); })
}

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
    let mut ids = vec![];
    for p in f.open.iter().filter(|p| p.exists()) {
        let id = Id::of(p)?;
        // First what's closed, so there's no moment in which it isn't.
        for c in f.closed.iter().filter(|c| c.starts_with(p) && c.exists()) { mark(c, &id, true).map_err(|e| Error::other(format!("{}: {e}", c.display())))?; }
        mark(p, &id, false).map_err(|e| Error::other(format!("{}: {e}", p.display())))?;
        ids.push(id);
    }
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
        ok(CreateProcessAsUserW(token(&ids)?, me.as_ptr(), line.as_mut_ptr(), null(), null(), 1, CREATE_SUSPENDED, null(), null(), &si, &mut pi))?;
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
