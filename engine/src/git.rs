//! Git, for worktrees, snapshots and getting work back to the user.

use crate::{Hold, os};
use crate::types::{Commit, FileStat, Ref, RefKind, Shown, Tree};
use std::collections::{BinaryHeap, HashMap};
use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub type Res<T> = Result<T, String>;

/// Set when Orson itself is started from a git hook, and would point everything at that repository.
const FROM_A_HOOK: [&str; 7] = ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_OBJECT_DIRECTORY", "GIT_COMMON_DIR", "GIT_PREFIX", "GIT_CONFIG_PARAMETERS"];

// ---- A project's own Git settings
//
// A project can come from anyone, and its .git/config can name programs for Git to run: hooks,
// filters, a file system monitor and a dozen more. Orson's Git runs outside the sandbox, so it only
// takes those from the user's own settings. The rest of a project's settings count as usual.

/// Whoever set them. Submodules are in here because Git looks into one with that one's settings,
/// which nothing here reaches, and an agent can make a folder that passes for one.
const ALWAYS: [(&str, &str); 8] = [
    ("core.hooksPath", "/dev/null"), ("core.fsmonitor", "false"), ("maintenance.auto", "false"), ("gc.auto", "0"),
    ("submodule.recurse", "false"), ("push.recurseSubmodules", "no"), ("diff.ignoreSubmodules", "dirty"), ("diff.submodule", "short"),
];
/// If this setting names a program, or a way to listen in, what to use instead of a project's own.
fn instead(key: &str) -> Option<&'static str> {
    let (section, name) = (key.split('.').next()?, key.rsplit('.').next()?);
    Some(match (section, name) {
        // Nothing can stand in for a filter, so `settings` also says no to these.
        ("filter", "clean" | "smudge" | "process") => "",
        ("filter", "required") => "false",
        ("core", "sshcommand") => "ssh",
        ("core", "askpass") | ("lfs", "standalonetransferagent") => "",
        ("core", "pager") | ("pager", _) | ("interactive", "difffilter") | ("diff", "textconv") => "cat",
        ("core" | "sequence", "editor") => "false",
        ("core", "alternaterefscommand") | ("gc", "recentobjectshook") | ("diff", "external" | "command") | ("trailer", "command" | "cmd") | ("hook", "command") | ("gpg", "defaultkeycommand") => "true",
        // What Git does by itself. Leaving it empty would quietly keep one side.
        ("merge", "driver") => "git merge-file --marker-size=%L %A %O %B",
        ("gpg", "program") => if key.starts_with("gpg.ssh.") { "ssh-keygen" } else if key.starts_with("gpg.x509.") { "gpgsm" } else { "gpg" },
        ("submodule", "update") => "none",
        ("remote", "uploadpack") => "git-upload-pack",
        ("lfs", _) if key.starts_with("lfs.customtransfer.") => "false",
        ("lfs", "clean" | "smudge") => "cat",
        ("http", "sslverify") => "true",
        ("http" | "remote", "proxy") => "",
        _ => return None,
    })
}
struct Setting { theirs: bool, key: String, value: String }
fn listed(cwd: &Path, env: &[(&str, &OsStr)]) -> Res<Vec<Setting>> {
    let mut c = Command::new("git");
    for k in FROM_A_HOOK { c.env_remove(k); }
    os::quiet(&mut c);
    let out = c.args(["config", "--list", "--show-scope", "-z"]).current_dir(cwd).envs(env.iter().copied()).stdin(Stdio::null()).output().map_err(no_git)?;
    if !out.status.success() { return Err(String::from_utf8_lossy(&out.stderr).trim().into()); }
    let text = String::from_utf8_lossy(&out.stdout);
    let parts: Vec<&str> = text.split('\0').collect();
    Ok(parts.chunks_exact(2).map(|p| {
        // Without a value it means yes.
        let (key, value) = p[1].split_once('\n').unwrap_or((p[1], "true"));
        Setting { theirs: !["system", "global", "command"].contains(&p[0]), key: key.into(), value: value.into() }
    }).collect())
}
/// What to put in the environment so that Git runs nothing a project asks for, and why it can't work on the project's files, if so.
fn settings(cwd: &Path, env: &[(&str, &OsStr)]) -> Res<(Vec<(String, String)>, Option<String>)> {
    let all = listed(cwd, env)?;
    let mut use_: Vec<(String, String)> = ALWAYS.map(|(k, v)| (k.into(), v.into())).into();
    let mut no = None;
    let helper = |s: &&Setting| s.key.starts_with("credential.") && s.key.ends_with(".helper");
    for s in all.iter().filter(|s| s.theirs) {
        let Some(other) = instead(&s.key) else { continue };
        let own = all.iter().rev().find(|o| !o.theirs && o.key == s.key).map(|o| o.value.clone());
        if own.is_none() && s.key.starts_with("filter.") && !s.key.ends_with(".required") && !s.value.is_empty() {
            no = Some(format!("This project's Git settings would run a program on your files:\n{} = {}\nA project can come from anyone, so Orson only runs what's in your own Git settings. If you know this program and trust it, add it to those (~/.gitconfig) and try again.", s.key, s.value));
        }
        use_.push((s.key.clone(), own.unwrap_or(other.into())));
    }
    // These add up instead of replacing each other, so start over with only the user's.
    if all.iter().filter(helper).any(|s| s.theirs) {
        use_.push(("credential.helper".into(), String::new()));
        use_.extend(all.iter().filter(helper).filter(|s| !s.theirs).map(|s| (s.key.clone(), s.value.clone())));
    }
    let first: usize = std::env::var("GIT_CONFIG_COUNT").ok().and_then(|n| n.parse().ok()).unwrap_or(0);
    let mut out = vec![("GIT_CONFIG_COUNT".to_string(), (first + use_.len()).to_string())];
    for (i, (k, v)) in use_.into_iter().enumerate() { out.extend([(format!("GIT_CONFIG_KEY_{}", first + i), k), (format!("GIT_CONFIG_VALUE_{}", first + i), v)]); }
    Ok((out, no))
}
/// Whether Orson can work with this project, going by its Git settings.
pub fn vet(path: &Path) -> Res<()> {
    let Ok(top) = root(path) else { return Ok(()) };
    // The settings can also say that the files are somewhere else, such as the user's whole home folder.
    let at = |p: &Path| line(p, &["rev-parse", "--absolute-git-dir"]);
    if !top.join(".git").exists() || at(&top)? != at(path)? { return Err(format!("This project's Git settings say its files are in {}, so Orson won't open it.", top.display())); }
    settings(path, &[])?.1.map_or(Ok(()), Err)
}

const SERVERS: &str = "https:http:ssh";
fn no_git(e: std::io::Error) -> String { if e.kind() == std::io::ErrorKind::NotFound { "Git isn't installed".into() } else { e.to_string() } }
fn git_out(cwd: &Path, args: &[&str], env: &[(&str, &OsStr)], input: Option<&[u8]>) -> Res<std::process::Output> {
    let (safe, no) = settings(cwd, env)?;
    // The others don't read or write a project's files, and cleaning up should always work.
    if let Some(no) = no && args.iter().any(|a| ["add", "apply", "commit", "status", "checkout-index", "update-index"].contains(a)) { return Err(no); }
    let mut c = Command::new("git");
    for k in FROM_A_HOOK { c.env_remove(k); }
    // Git fetches what a project says is missing, even just to look at it. A project may say to get it
    // from a folder, and then that folder's side runs here too. Only servers are fine.
    c.args(args).current_dir(cwd).env("GIT_TERMINAL_PROMPT", "0").env("GIT_OPTIONAL_LOCKS", "0").env("GIT_ALLOW_PROTOCOL", SERVERS).envs(safe).envs(env.iter().copied());
    os::quiet(&mut c).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(no_git)?;
    let mut stdin = child.stdin.take().unwrap();
    let input = input.unwrap_or_default().to_vec();
    let writer = std::thread::spawn(move || { let _ = stdin.write_all(&input); });
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let _ = writer.join();
    Ok(out)
}
fn git_raw(cwd: &Path, args: &[&str], env: &[(&str, &OsStr)], input: Option<&[u8]>) -> Res<Vec<u8>> {
    let out = git_out(cwd, args, env, input)?;
    if out.status.success() { return Ok(out.stdout); }
    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Err(if err.is_empty() { format!("git {} failed", args.first().unwrap_or(&"")) } else { err })
}
pub fn git(cwd: &Path, args: &[&str]) -> Res<String> { git_raw(cwd, args, &[], None).map(|o| String::from_utf8_lossy(&o).into_owned()) }
fn line(cwd: &Path, args: &[&str]) -> Res<String> { git(cwd, args).map(|s| s.trim().to_string()) }

pub fn root(path: &Path) -> Res<PathBuf> { line(path, &["rev-parse", "--show-toplevel"]).map(PathBuf::from) }
pub fn common_dir(path: &Path) -> Res<PathBuf> { line(path, &["rev-parse", "--path-format=absolute", "--git-common-dir"]).map(PathBuf::from) }
pub fn head(path: &Path) -> Res<String> { line(path, &["rev-parse", "--verify", "HEAD"]) }
pub fn branch(path: &Path) -> Res<String> { line(path, &["rev-parse", "--abbrev-ref", "HEAD"]) }
pub fn dirty(path: &Path) -> Res<bool> { git(path, &["status", "--porcelain", "--ignore-submodules=dirty"]).map(|s| !s.is_empty()) }
/// Every file git knows about or would, for @mentions.
pub fn files(path: &Path) -> Res<Vec<String>> {
    let out = git(path, &["ls-files", "-z", "--cached", "--others", "--exclude-standard"])?;
    Ok(out.split('\0').filter(|s| !s.is_empty()).take(20_000).map(String::from).collect())
}

/// Which entries of an index are other repositories. `list` is what `ls-files --stage -z` says.
fn links(list: &str) -> Vec<String> { list.split('\0').filter(|l| l.starts_with("160000 ")).filter_map(|l| l.split_once('\t')).map(|l| l.1.to_string()).collect() }
/// `add` asks Git about the inside of every repository it already knows in a folder, and that runs
/// with the inner one's settings. This only notes which commit it's on.
const NOTE_LINKS: [&str; 5] = ["update-index", "--add", "--remove", "-z", "--stdin"];
/// Commit these files in the user's own folder, and nothing else that's there.
pub fn commit_files(project: &Path, files: &[&str], message: &str) -> Res<()> {
    let known = links(&git(project, &["ls-files", "--stage", "-z"])?);
    let (inner, plain): (Vec<&str>, Vec<&str>) = files.iter().partition(|f| known.iter().any(|k| k == *f));
    // Names like [id].tsx are patterns to git unless told otherwise.
    if !plain.is_empty() { git(project, &[&["--literal-pathspecs", "add", "-A", "--"], &plain[..]].concat())?; }
    if !inner.is_empty() { git_raw(project, &NOTE_LINKS, &[], Some(inner.join("\0").as_bytes()))?; }
    git(project, &[&["--literal-pathspecs", "commit", "--quiet", "-m", message, "--"], files].concat()).map(|_| ())
}

/// Copy a folder. File copies share disk blocks with the original where the disk supports it.
pub fn copy_dir(from: &Path, to: &Path, skip: &[&str]) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        if skip.iter().any(|s| e.file_name() == *s) { continue; }
        let (kind, dest) = (e.file_type()?, to.join(e.file_name()));
        if kind.is_symlink() { os::link(&std::fs::read_link(e.path())?, &dest)?; }
        else if kind.is_dir() { copy_dir(&e.path(), &dest, skip)?; }
        else if kind.is_file() { std::fs::copy(e.path(), dest)?; }
    }
    Ok(())
}
#[cfg(target_os = "macos")]
fn clone_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes()).unwrap();
    let (f, t) = (c(from), c(to));
    // SAFETY: both are valid C strings that outlive the call. APFS clones the whole tree at once.
    if unsafe { libc::clonefile(f.as_ptr(), t.as_ptr(), 0) } == 0 { Ok(()) } else { copy_dir(from, to, &[]) }
}
#[cfg(not(target_os = "macos"))]
fn clone_dir(from: &Path, to: &Path) -> std::io::Result<()> { copy_dir(from, to, &[]) }

/// Git makes a worktree in several steps, and trips over one that is only half there.
static WORKTREES: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// Detached, so threads don't fill the branch list until they're worth keeping.
pub fn add_worktree(project: &Path, dir: &Path, base: &str) -> Res<()> {
    for tries_left in (0..5).rev() {
        let _one_at_a_time = WORKTREES.hold();
        match git(project, &["worktree", "add", "--detach", "--quiet", &dir.to_string_lossy(), base]) {
            // Other programs make worktrees as well, and don't wait for Orson.
            Err(e) if tries_left > 0 && e.contains("worktrees/") && !dir.exists() => std::thread::sleep(std::time::Duration::from_millis(100)),
            r => { r?; break; }
        }
    }
    let (deps, dest) = (project.join("node_modules"), dir.join("node_modules"));
    if deps.is_dir() && !dest.exists() && git(project, &["check-ignore", "-q", "node_modules"]).is_ok() {
        clone_dir(&deps, &dest).map_err(|e| format!("Couldn't copy node_modules: {e}"))?;
    }
    Ok(())
}
pub fn remove_worktree(project: &Path, dir: &Path) {
    if !dir.exists() { return; }
    let _one_at_a_time = WORKTREES.hold();
    let _ = git(project, &["worktree", "remove", "--force", &dir.to_string_lossy()]);
    // If Git wouldn't, because the project is gone or the folder was only half made.
    if dir.exists() { let _ = std::fs::remove_dir_all(dir); let _ = git(project, &["worktree", "prune"]); }
}

/// A folder's files as git objects.
///
/// This uses the main repository and an index the agent can't reach. A
/// worktree's own .git is agent-writable, and git runs programs named in its
/// config, so reading that config here would let an agent out of its sandbox.
pub struct Snapshots { pub common_dir: PathBuf, pub worktree: PathBuf, pub index: PathBuf }
#[derive(Clone, Debug, PartialEq)]
pub struct Snap { pub commit: String, pub tree: String }

const JUNK: [&str; 5] = ["node_modules", ".venv", "__pycache__", ".pytest_cache", ".DS_Store"];
/// "Everything", apart from files nobody means to save.
fn everything(but: &[&str]) -> Vec<String> {
    let mut args: Vec<String> = ["add", "-A", "--", "."].map(String::from).into();
    args.extend(JUNK.iter().chain(but).flat_map(|n| [format!(":(exclude,glob)**/{n}"), format!(":(exclude,glob)**/{n}/**")]));
    args
}
fn refs(a: &[String]) -> Vec<&str> { a.iter().map(String::as_str).collect() }

/// Turn a folder into a repository with everything in it so far, except keys.
pub fn start_repo(path: &Path) -> Res<()> {
    git(path, &["init", "--quiet"])?;
    git(path, &refs(&everything(&[".env", ".env.*"])))?;
    let named = git(path, &["config", "user.email"]).is_ok();
    let me: &[&str] = if named { &[] } else { &["-c", "user.name=Orson Code", "-c", "user.email=orson@localhost"] };
    git(path, &[me, &["commit", "--quiet", "--allow-empty", "-m", "Start"]].concat()).map(|_| ())
}

impl Snapshots {
    fn run(&self, args: &[&str], input: Option<&[u8]>) -> Res<String> {
        let env = [("GIT_DIR", self.common_dir.as_os_str()), ("GIT_WORK_TREE", self.worktree.as_os_str()), ("GIT_INDEX_FILE", self.index.as_os_str())];
        git_raw(&self.worktree, args, &env, input).map(|o| String::from_utf8_lossy(&o).trim().to_string())
    }
    /// Snapshots are Orson's, so they work before the user has told git their name.
    fn save_tree(&self, tree: &str, parent: &str, message: &str) -> Res<String> {
        let me = ["GIT_AUTHOR_NAME", "GIT_COMMITTER_NAME", "GIT_AUTHOR_EMAIL", "GIT_COMMITTER_EMAIL"].map(|k| (k, OsStr::new(if k.ends_with("NAME") { "Orson Code" } else { "orson@localhost" })));
        let env = [&me[..], &[("GIT_DIR", self.common_dir.as_os_str())]].concat();
        git_raw(&self.worktree, &["commit-tree", tree, "-p", parent, "-F", "-"], &env, Some(message.as_bytes())).map(|o| String::from_utf8_lossy(&o).trim().to_string())
    }
    fn write_tree(&self, base: &str) -> Res<String> {
        if !self.index.exists() { self.run(&["read-tree", base], None)?; }
        let inner = links(&self.run(&["ls-files", "--stage", "-z"], None)?);
        let mut add = everything(&[]);
        add.extend(inner.iter().map(|l| format!(":(exclude,top,literal){l}")));
        self.run(&refs(&add), None)?;
        if !inner.is_empty() { self.run(&NOTE_LINKS, Some(inner.join("\0").as_bytes()))?; }
        self.run(&["write-tree"], None)
    }
    /// Save the current files. The ref keeps them until the thread is deleted.
    pub fn take(&self, base: &str, name: &str, message: &str) -> Res<Snap> {
        let tree = self.write_tree(base)?;
        let commit = self.save_tree(&tree, base, message)?;
        self.run(&["update-ref", name, &commit], None)?;
        Ok(Snap { commit, tree })
    }
    /// The files right now, without saving a commit.
    pub fn now(&self, base: &str) -> Res<String> { self.write_tree(base) }
    pub fn tree_of(&self, commit: &str) -> Res<String> { self.run(&["rev-parse", &format!("{commit}^{{tree}}")], None) }
    /// Put the files back as they were in `target`. `expect` is the tree that should be there now.
    pub fn restore(&self, base: &str, expect: &str, target: &str) -> Res<()> {
        let now = self.write_tree(base)?;
        if now != expect { return Err("Files changed after that message, so undoing it would lose them.".into()); }
        let gone = self.run(&["diff", "--name-only", "--no-renames", "--diff-filter=D", "-z", &now, target], None)?;
        for f in gone.split('\0').filter(|f| !f.is_empty()) {
            let path = self.worktree.join(f);
            std::fs::remove_file(&path).map_err(|e| format!("Couldn't remove {f}: {e}"))?;
            // Git doesn't track folders, so an empty one is just left over.
            let mut dir = path.parent();
            while let Some(d) = dir.filter(|d| *d != self.worktree) { if std::fs::remove_dir(d).is_err() { break; } dir = d.parent(); }
        }
        // -m remembers which files are already right, so builds don't start from scratch.
        self.run(&["read-tree", "-m", target], None)?;
        self.run(&["checkout-index", "--all", "--force"], None)?;
        Ok(())
    }
    /// Save files that were put together elsewhere, and make the folder match them.
    pub fn put(&self, base: &str, expect: &str, tree: &str, name: &str, message: &str) -> Res<Snap> {
        let commit = self.save_tree(tree, base, message)?;
        self.run(&["update-ref", name, &commit], None)?;
        self.restore(base, expect, &commit).map_err(|_| "Files changed while the team's work was being put together. Try again.")?;
        Ok(Snap { commit, tree: tree.into() })
    }
}

pub enum Merged { Clean(String), Clash { tree: String, files: Vec<String>, notes: String } }
/// Combine what two sides changed since `base`, without touching any folder.
/// A clash still gives a tree, with conflict markers in it.
pub fn merge(project: &Path, base: &str, ours: &str, theirs: &str) -> Res<Merged> {
    let out = git_out(project, &["merge-tree", "--write-tree", "--name-only", "--messages", "-z", &format!("--merge-base={base}"), ours, theirs], &[], None)?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut fields = text.split('\0');
    let tree = fields.next().unwrap_or_default().to_string();
    match out.status.code() {
        Some(0) => Ok(Merged::Clean(tree)),
        Some(1) if !tree.is_empty() => {
            let files = fields.by_ref().take_while(|f| !f.is_empty()).map(String::from).collect();
            let notes = fields.filter(|f| f.starts_with("CONFLICT") && f.contains("): ")).map(str::trim).collect::<Vec<_>>().join("\n");
            Ok(Merged::Clash { tree, files, notes })
        }
        _ => Err(format!("Couldn't merge: {}", String::from_utf8_lossy(&out.stderr).trim())),
    }
}
/// Which of these files still have conflict markers in them.
pub fn marked(project: &Path, commit: &str, files: &[String]) -> Res<Vec<String>> {
    if files.is_empty() { return Ok(vec![]); }
    let out = git_out(project, &[&["--literal-pathspecs", "grep", "-l", "-z", "-E", "^(<<<<<<<|>>>>>>>)( |$)", commit, "--"], &refs(files)[..]].concat(), &[], None)?;
    // It says 1 when nothing matches.
    if out.status.code().is_none_or(|c| c > 1) { return Err(String::from_utf8_lossy(&out.stderr).trim().into()); }
    Ok(String::from_utf8_lossy(&out.stdout).split('\0').filter_map(|f| f.split_once(':')).map(|f| f.1.to_string()).collect())
}
/// Merging without a folder came with Git 2.40.
pub fn can_merge() -> bool {
    static OK: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| git(Path::new("/"), &["version"]).is_ok_and(|v| {
        let mut n = v.split_whitespace().nth(2).unwrap_or_default().split('.').map(|n| n.parse::<u32>().unwrap_or(0));
        (n.next().unwrap_or(0), n.next().unwrap_or(0)) >= (2, 40)
    }));
    *OK
}

/// Write a commit's files into an empty folder.
pub fn export(project: &Path, commit: &str, to: &Path) -> Res<()> {
    let index = to.with_extension("index");
    let env = [("GIT_INDEX_FILE", index.as_os_str())];
    let r = git_raw(project, &["read-tree", commit], &env, None).and_then(|_| git_raw(project, &["checkout-index", "--all", &format!("--prefix={}/", to.display())], &env, None));
    let _ = std::fs::remove_file(index);
    r.map(|_| ())
}

/// A commit by the user, made without touching their checkout.
pub fn commit_tree(project: &Path, tree: &str, parent: &str, message: &str) -> Res<String> {
    git_raw(project, &["commit-tree", tree, "-p", parent, "-F", "-"], &[], Some(message.as_bytes())).map(|o| String::from_utf8_lossy(&o).trim().to_string())
}
pub fn tree_of(project: &Path, commit: &str) -> Res<String> { line(project, &["rev-parse", "--verify", &format!("{commit}^{{tree}}")]) }

/// For talking to a remote, which can hang in ways local commands don't.
fn remote(cwd: &Path, argv: &[&str]) -> Res<String> {
    let argv: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
    let mut env = settings(cwd, &[])?.0;
    env.extend([("GIT_TERMINAL_PROMPT", "0"), ("GH_PROMPT_DISABLED", "1"), ("GIT_ALLOW_PROTOCOL", SERVERS)].map(|(k, v)| (k.to_string(), v.to_string())));
    let r = crate::proc::run(crate::proc::Run { env, ..crate::proc::Run::new(&argv, cwd, std::time::Duration::from_secs(120)) });
    if r.ok() { return Ok(r.text.trim().into()); }
    Err(if r.missing { format!("{} isn't installed", argv[0]) } else if r.timed_out { "Took longer than 2 minutes".into() } else { crate::proc::tail(r.text.trim(), 1_500).to_string() })
}
pub fn push(project: &Path, branch: &str) -> Res<()> {
    // The program on the other end is the one setting where the project's would win, so it's said here.
    let r = remote(project, &["git", "push", "--receive-pack=git-receive-pack", "--set-upstream", "origin", &format!("refs/heads/{branch}:refs/heads/{branch}")]);
    r.map(|_| ()).map_err(|e| if e.contains("transport '") && e.contains("not allowed") { "Orson only pushes to a server. A folder can have programs of its own that run when something is pushed there, so do that in a terminal.".into() } else { e })
}
/// Run the GitHub tool on a project. It runs Git by itself, so it gets a stand-in for the
/// project, with the same remotes and none of its other settings.
pub fn gh(project: &Path, tmp: &Path, args: &[&str]) -> Res<String> {
    std::fs::create_dir_all(tmp).map_err(|e| e.to_string())?;
    let dir = tmp.join(format!("gh-{}", crate::vm::id()));
    let r = std::fs::create_dir(&dir).map_err(|e| e.to_string()).and_then(|_| {
        git(&dir, &["init", "--quiet"])?;
        for s in listed(project, &[])?.iter().filter(|s| s.theirs) {
            let wanted = (s.key.starts_with("remote.") && ["url", "pushurl", "fetch", "gh-resolved"].iter().any(|n| s.key.ends_with(&format!(".{n}")))) || (s.key.starts_with("branch.") && [".remote", ".merge"].iter().any(|n| s.key.ends_with(n)));
            if wanted { git(&dir, &["config", "--add", &s.key, &s.value])?; }
        }
        remote(&dir, &[&["gh"], args].concat())
    });
    let _ = std::fs::remove_dir_all(dir);
    r
}
/// The GitHub page for a repository, from any of the ways a remote can be written.
pub fn github_page(project: &Path) -> Option<String> {
    let url = line(project, &["remote", "get-url", "origin"]).ok()?;
    let rest = ["git@github.com:", "ssh://git@github.com/", "https://github.com/"].iter().find_map(|p| url.strip_prefix(p))?;
    Some(format!("https://github.com/{}", rest.trim_end_matches('/').trim_end_matches(".git")))
}

pub fn diff(project: &Path, from: &str, to: &str) -> Res<String> { git(project, &["diff", "--no-color", "--no-ext-diff", "--no-textconv", "--find-renames", from, to]) }
pub fn stats(project: &Path, from: &str, to: &str) -> Res<Vec<FileStat>> {
    let run = |what| git(project, &["diff", "--no-ext-diff", "--no-textconv", "--no-renames", "-z", what, from, to]);
    let (nums, names) = (run("--numstat")?, run("--name-status")?);
    let parts: Vec<&str> = names.split('\0').collect();
    let status: HashMap<&str, &str> = parts.chunks_exact(2).map(|p| (p[1], p[0])).collect();
    Ok(nums.split('\0').filter(|r| !r.is_empty()).filter_map(|r| {
        let mut p = r.splitn(3, '\t');
        let (added, removed, path) = (p.next()?, p.next()?, p.next()?);
        Some(FileStat { path: path.into(), status: status.get(path).unwrap_or(&"M").to_string(), added: added.parse().unwrap_or(0), removed: removed.parse().unwrap_or(0) })
    }).collect())
}

// ---- The tree of commits

/// Unlike `log`, `rev-list` takes no settings from the project, which could have it run a program.
/// Orson's own snapshots aren't in here: they're neither branches nor tags.
pub fn tree(project: &Path, most: usize) -> Res<Tree> {
    let on = line(project, &["symbolic-ref", "--quiet", "HEAD"]).ok();
    let head = head(project).ok();
    let mut refs: HashMap<String, Vec<Ref>> = HashMap::new();
    // A tag can point at a note about it, and that one at the commit.
    for l in git(project, &["for-each-ref", "--format=%(refname)%00%(objectname)%00%(*objectname)%00%(symref)", "refs/heads", "refs/remotes", "refs/tags"])?.lines() {
        let [name, id, inner, points] = l.split('\0').collect::<Vec<_>>()[..] else { continue };
        // What a remote calls its main branch, which is listed by its own name too.
        if name.starts_with("refs/remotes/") && !points.is_empty() { continue; }
        let (kind, name) = if let Some(n) = name.strip_prefix("refs/heads/") { (if on.as_deref() == Some(name) { RefKind::Head } else { RefKind::Branch }, n) }
            else if let Some(n) = name.strip_prefix("refs/remotes/") { (RefKind::Remote, n) } else { (RefKind::Tag, name.trim_start_matches("refs/tags/")) };
        refs.entry(if inner.is_empty() { id } else { inner }.into()).or_default().push(Ref { kind, name: name.into() });
    }
    let Some(h) = &head else { if refs.is_empty() { return Ok(Tree::default()) } else { return list(project, most, None, refs) } };
    // In between branches, as after checking out a tag.
    if on.is_none() { refs.entry(h.clone()).or_default().push(Ref { kind: RefKind::Head, name: String::new() }); }
    list(project, most, head, refs)
}
fn list(project: &Path, most: usize, head: Option<String>, mut refs: HashMap<String, Vec<Ref>>) -> Res<Tree> {
    let count = format!("--max-count={}", most + 1);
    let mut args = vec!["rev-list", &count, "--encoding=UTF-8", "--format=%P%x00%ct%x00%an%x00%s", "--branches", "--remotes", "--tags"];
    if head.is_some() { args.push("HEAD"); }
    let out = git(project, &args)?;
    let (mut commits, mut id) = (vec![], None);
    // First the commit's name on a line of its own, then what was asked for.
    for l in out.split('\n') {
        let Some(name) = id.take() else { id = l.strip_prefix("commit ").map(String::from); continue };
        let mut p = l.splitn(4, '\0');
        let (Some(parents), Some(at), Some(author), Some(subject)) = (p.next(), p.next(), p.next(), p.next()) else { continue };
        let mut refs = refs.remove(&name).unwrap_or_default();
        refs.sort();
        commits.push(Commit { id: name, parents: parents.split(' ').filter(|p| !p.is_empty()).map(String::from).collect(), at: at.parse::<i64>().unwrap_or(0) * 1000, author: author.into(), subject: subject.into(), refs });
    }
    let more = commits.len() > most;
    commits.truncate(most);
    Ok(Tree { commits: in_order(commits), head, more })
}
/// Git goes by date here, since anything else makes it read a big project's whole history first. A
/// computer with its clock wrong can then put a commit before the ones that build on it.
fn in_order(commits: Vec<Commit>) -> Vec<Commit> {
    let at: HashMap<String, usize> = commits.iter().enumerate().map(|(i, c)| (c.id.clone(), i)).collect();
    let mut children = vec![0; commits.len()];
    for p in commits.iter().flat_map(|c| &c.parents).filter_map(|p| at.get(p)) { children[*p] += 1; }
    // As close to the order they came in as it gets.
    let mut free: BinaryHeap<_> = children.iter().enumerate().filter(|(_, n)| **n == 0).map(|(i, _)| std::cmp::Reverse(i)).collect();
    let mut from: Vec<_> = commits.into_iter().map(Some).collect();
    let mut out = Vec::with_capacity(from.len());
    while let Some(std::cmp::Reverse(i)) = free.pop() {
        let Some(c) = from[i].take() else { continue };
        for p in c.parents.iter().filter_map(|p| at.get(p)) { children[*p] -= 1; if children[*p] == 0 { free.push(std::cmp::Reverse(*p)); } }
        out.push(c);
    }
    out
}
/// More than this takes the window seconds to draw, and nobody reads it there.
const MOST_DIFF: usize = 3_000_000;
/// What a commit says and changed. A merge is compared with the branch it went into.
pub fn show(project: &Path, commit: &str) -> Res<Shown> {
    if !(commit.len() == 40 || commit.len() == 64) || !commit.bytes().all(|b| b.is_ascii_hexdigit()) { return Err("That isn't a commit".into()); }
    let out = git(project, &["rev-list", "--max-count=1", "--encoding=UTF-8", "--format=%P%n%B", commit])?;
    let mut l = out.splitn(3, '\n').skip(1);
    let parent = l.next().unwrap_or_default().split(' ').next().unwrap_or_default().to_string();
    let message = l.next().unwrap_or_default().trim().to_string();
    // The first one is compared with nothing.
    let before = if parent.is_empty() { line(project, &["hash-object", "-t", "tree", "--stdin"])? } else { parent };
    let diff = diff(project, &before, commit)?;
    let big = diff.len() > MOST_DIFF;
    Ok(Shown { message, diff: if big { String::new() } else { diff }, big })
}

/// Put changes in the user's checkout, staged. All or nothing.
pub fn apply(project: &Path, from: &str, to: &str) -> Res<()> {
    let patch = git_raw(project, &["diff", "--binary", "--full-index", "--no-ext-diff", "--no-textconv", "--no-color", "--src-prefix=a/", "--dst-prefix=b/", from, to], &[], None)?;
    git_raw(project, &["apply", "--index", "--whitespace=nowarn", "-"], &[], Some(&patch)).map(|_| ())
}

fn is_test(path: &str) -> bool {
    let p = path.to_lowercase();
    let (dirs, file) = p.rsplit_once('/').unwrap_or(("", &p));
    dirs.split('/').any(|d| matches!(d, "test" | "tests" | "__tests__" | "spec" | "specs" | "e2e"))
        || ["test", "tests", "spec", "specs"].iter().any(|t| [".", "_", "-"].iter().any(|s| file.contains(&format!("{s}{t}."))))
        || (file.ends_with(".py") && (file.starts_with("test_") || file == "conftest.py"))
}
/// Things worth a look before trusting a passing check.
pub fn flags(project: &Path, base: &str, commit: &str, files: &[FileStat]) -> Vec<String> {
    let count = |f: &dyn Fn(&FileStat) -> bool| files.iter().filter(|x| is_test(&x.path) && f(x)).count();
    let s = |n: usize| if n == 1 { "" } else { "s" };
    let mut out = vec![];
    let edited = count(&|f| f.status == "M" && f.removed > 0);
    if edited > 0 { out.push(format!("Edited {edited} existing test file{}", s(edited))); }
    let deleted = count(&|f| f.status == "D");
    if deleted > 0 { out.push(format!("Deleted {deleted} test file{}", s(deleted))); }
    if files.iter().any(|f| f.path == "package.json" && f.status == "M") {
        let scripts = |rev: &str| git(project, &["cat-file", "blob", &format!("{rev}:package.json")]).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()).map(|v| v["scripts"].clone());
        if scripts(base) != scripts(commit) { out.push("Changed the scripts in package.json".into()); }
    }
    out
}

/// Best guesses at how a project sets up and checks itself. The user can change them.
pub fn detect(path: &Path) -> (String, String, String, String) {
    let has = |f: &str| path.join(f).exists();
    let s = String::from;
    if has("package.json") {
        let pkg: serde_json::Value = std::fs::read_to_string(path.join("package.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let pm = if has("pnpm-lock.yaml") { "pnpm" } else if has("yarn.lock") { "yarn" } else if has("bun.lock") || has("bun.lockb") { "bun" } else { "npm" };
        let script = |n: &str| pkg["scripts"][n].as_str().filter(|v| !v.contains("no test specified")).map(|_| format!("{pm} run {n}"));
        let both: Vec<String> = ["typecheck", "test"].iter().filter_map(|n| script(n)).collect();
        let check = if both.is_empty() { script("build").unwrap_or_default() } else { both.join(" && ") };
        let deps = pkg["dependencies"].is_object() || pkg["devDependencies"].is_object();
        let vm = match pm { _ if !deps => s(""), "pnpm" => s("corepack enable && pnpm install --frozen-lockfile"), "yarn" => s("corepack enable && yarn install"), "npm" if has("package-lock.json") => s("npm ci --no-audit --no-fund"), _ => s("npm install --no-audit --no-fund") };
        return (check, if deps && !has("node_modules") { format!("{pm} install") } else { s("") }, s("docker.io/library/node:24-slim"), vm);
    }
    if has("Cargo.toml") { return (s("cargo test"), s(""), s("docker.io/library/rust:slim"), s("")); }
    if has("go.mod") { return (s("go test ./..."), s(""), s("docker.io/library/golang:1"), s("")); }
    if has("pyproject.toml") || has("requirements.txt") || has("pytest.ini") {
        let check = if has("uv.lock") { "uv run pytest" } else { "python3 -m pytest" };
        let setup = if has("requirements.txt") { "pip install -q pytest -r requirements.txt" } else if has("pyproject.toml") { "pip install -q pytest ." } else { "pip install -q pytest" };
        return (s(check), s(""), s("docker.io/library/python:3.14-slim"), s(setup));
    }
    (if has("Makefile") { s("make test") } else { s("") }, s(""), s("docker.io/library/debian:stable-slim"), s(""))
}

/// What probably starts a project's website, if it has one.
pub fn serves(path: &Path) -> String {
    let has = |f: &str| path.join(f).exists();
    if let Some(pkg) = std::fs::read_to_string(path.join("package.json")).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) {
        let pm = if has("pnpm-lock.yaml") { "pnpm" } else if has("yarn.lock") { "yarn" } else if has("bun.lock") || has("bun.lockb") { "bun" } else { "npm" };
        if let Some(n) = ["dev", "start", "serve"].iter().find(|n| pkg["scripts"][**n].is_string()) { return format!("{pm} run {n}"); }
    }
    if has("manage.py") { return "python3 manage.py runserver".into(); }
    // Any free port, so several threads can each have theirs.
    if has("index.html") { "python3 -u -m http.server 0 --bind 127.0.0.1".into() } else { String::new() }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A commit at a time of its own, so the order doesn't depend on how fast this runs.
    fn commit(at: &Path, when: i64, what: &str, more: &[&str]) -> String {
        let date = format!("{when} +0000");
        let env = [("GIT_COMMITTER_DATE", OsStr::new(&date)), ("GIT_AUTHOR_DATE", OsStr::new(&date))];
        git_raw(at, &[&["-c", "user.name=Søren Test", "-c", "user.email=test@example.invalid"], more, &["-m", what]].concat(), &env, None).unwrap();
        head(at).unwrap()
    }
    const EMPTY: [&str; 3] = ["commit", "-q", "--allow-empty"];
    #[test]
    fn the_tree_has_every_branch_and_tag() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path();
        git(p, &["init", "-q", "-b", "main"]).unwrap();
        assert!(tree(p, 10).unwrap().commits.is_empty(), "nothing in it yet");
        let day = 1_700_000_000;
        std::fs::write(p.join("a.txt"), "one\n").unwrap();
        git(p, &["add", "a.txt"]).unwrap();
        let first = commit(p, day, "First: \"quotes\" & <b>tags</b> ☂", &["commit", "-q"]);
        git(p, &["switch", "-q", "-c", "feature/x"]).unwrap();
        std::fs::write(p.join("b.txt"), "two\n").unwrap();
        git(p, &["add", "b.txt"]).unwrap();
        let side = commit(p, day + 10, "On the side", &["commit", "-q"]);
        git(p, &["switch", "-q", "main"]).unwrap();
        let second = commit(p, day + 20, "Second\n\nWith more to say.\nAnd more.", &EMPTY);
        let joined = commit(p, day + 30, "Join", &["merge", "-q", "--no-ff", "feature/x"]);
        git(p, &["-c", "user.name=T", "-c", "user.email=t@example.invalid", "tag", "-a", "v1", "-m", "One", &second]).unwrap();
        // One that isn't on a commit, a remote's name for its main branch, and one of Orson's own.
        let blob = line(p, &["rev-parse", "HEAD:a.txt"]).unwrap();
        git(p, &["tag", "odd", &blob]).unwrap();
        git(p, &["update-ref", "refs/remotes/origin/main", &second]).unwrap();
        git(p, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main"]).unwrap();
        let snap = line(p, &["-c", "user.name=T", "-c", "user.email=t@example.invalid", "commit-tree", "HEAD^{tree}", "-m", "Snapshot"]).unwrap();
        git(p, &["update-ref", "refs/orson/x/1-after", &snap]).unwrap();

        let t = tree(p, 10).unwrap();
        assert_eq!(t.commits.iter().map(|c| &c.id).collect::<Vec<_>>(), [&joined, &second, &side, &first]);
        assert_eq!((t.head.as_ref(), t.more), (Some(&joined), false));
        assert_eq!(t.commits[0].parents, [second.clone(), side.clone()]);
        let refs = |i: usize| t.commits[i].refs.iter().map(|r| (r.kind, r.name.as_str())).collect::<Vec<_>>();
        assert_eq!((refs(0), refs(1), refs(2), refs(3)), (vec![(RefKind::Head, "main")], vec![(RefKind::Remote, "origin/main"), (RefKind::Tag, "v1")], vec![(RefKind::Branch, "feature/x")], vec![]));
        let c = &t.commits[3];
        assert_eq!((c.author.as_str(), c.subject.as_str(), c.at, c.parents.len()), ("Søren Test", "First: \"quotes\" & <b>tags</b> ☂", day * 1000, 0));
        let some = tree(p, 2).unwrap();
        assert_eq!((some.commits.len(), some.more), (2, true));

        // In between branches.
        git(p, &["switch", "-q", "--detach", &first]).unwrap();
        let t = tree(p, 10).unwrap();
        assert_eq!((t.head.as_ref(), &t.commits[3].refs), (Some(&first), &vec![Ref { kind: RefKind::Head, name: String::new() }]));
        assert_eq!(t.commits[0].refs[0].kind, RefKind::Branch);

        let s = show(p, &first).unwrap();
        assert!(s.diff.contains("+one") && s.diff.contains("new file") && !s.big, "the first one is all new: {}", s.diff);
        let s = show(p, &second).unwrap();
        assert_eq!((s.message.as_str(), s.diff.as_str()), ("Second\n\nWith more to say.\nAnd more.", ""));
        let s = show(p, &joined).unwrap();
        assert!(s.diff.contains("b/b.txt") && !s.diff.contains("a.txt"), "a merge shows what it brought in");
        for bad in ["", "HEAD", "--output=x", "0000000000000000000000000000000000000000"] { assert!(show(p, bad).is_err(), "{bad}"); }
    }
    #[test]
    fn a_commit_never_comes_before_one_that_builds_on_it() {
        let c = |id: &str, parents: &[&str]| Commit { id: id.into(), parents: parents.iter().map(|p| p.to_string()).collect(), at: 0, author: String::new(), subject: String::new(), refs: vec![] };
        let order = |l: Vec<Commit>| in_order(l).into_iter().map(|c| c.id).collect::<String>();
        assert_eq!(order(vec![c("d", &["b", "c"]), c("a", &[]), c("c", &["a"]), c("b", &["a"])]), "dcba", "one with a wrong clock");
        assert_eq!(order(vec![c("d", &["c"]), c("y", &["x"]), c("c", &["b"]), c("x", &["b"])]), "dycx", "what's fine stays as it is");
    }
    #[test]
    fn many_threads_can_start_and_end_at_once() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("project");
        std::fs::create_dir(&project).unwrap();
        for args in [&["init", "-q"][..], &["-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "-q", "--allow-empty", "-m", "start"]] { git(&project, args).unwrap(); }
        let base = head(&project).unwrap();
        let failed: Vec<String> = std::thread::scope(|s| {
            let all: Vec<_> = (0..8).map(|k| { let (project, base, tmp) = (&project, &base, tmp.path()); s.spawn(move || (0..12).filter_map(|i| {
                let dir = tmp.join(format!("{k}-{i}"));
                let r = add_worktree(project, &dir, base);
                remove_worktree(project, &dir);
                r.err()
            }).collect::<Vec<_>>()) }).collect();
            all.into_iter().flat_map(|t| t.join().unwrap()).collect()
        });
        assert!(failed.is_empty(), "{} of 96 failed, like: {}", failed.len(), failed[0]);
        assert_eq!(git(&project, &["worktree", "list"]).unwrap().lines().count(), 1);
    }
}
