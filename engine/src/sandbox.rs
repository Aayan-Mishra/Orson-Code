//! Keeping agents inside their own copy of the project.
//!
//! One set of rules, enforced by whatever the operating system offers:
//!
//! - Nothing is writable except this thread's folder, temporary files, a cache kept apart from
//!   the user's own, and the agent's own state. Even there, settings, hooks and existing
//!   scripts are off limits, since those would run later without a sandbox.
//! - The folder's .git isn't writable either. Git runs programs named in its config, and the
//!   user's own shell prompt may well run git in there.
//! - Keys, browser data, other agents' logins, Orson's own data and other threads can't be read.
//!   Neither can anything in plain sight in the home folder, apart from this project.
//! - VM and container tools are out of reach, because they can mount any folder.
//!   Agents use `orson-vm`, which asks Orson to start the VM instead.
//! - Local sockets are closed, which covers ssh-agent, tmux and the like.

use crate::os;
use crate::types::SandboxInfo;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// What one agent needs beyond the project. Paths are relative to the home folder.
#[derive(Clone, Default)]
pub struct Profile {
    /// Where it keeps sessions and its login.
    pub state: Vec<String>,
    /// Single files it rewrites, in folders that are otherwise closed to it.
    pub files: Vec<String>,
    /// Starts of environment variable names it may see even if they hold secrets.
    pub keys: Vec<String>,
    /// Whether it reads its login with the `security` command.
    pub keychain: bool,
}

#[derive(Clone)]
pub struct Bounds {
    /// The user's checkout. Only writable if it's also the worktree.
    pub project: PathBuf,
    /// Shared .git folder. Only its object store is writable.
    pub common_dir: PathBuf,
    /// This worktree's private git metadata, if it is a separate worktree.
    pub git_dir: Option<PathBuf>,
    pub worktree: PathBuf,
    pub tmp: PathBuf,
    pub data_dir: PathBuf,
    pub can_write: bool,
    pub profile: Profile,
    /// Logins of agents other than this one.
    pub other_logins: Vec<String>,
    /// Orson's other projects.
    pub others: Vec<PathBuf>,
    /// Folders the user lets this project's agents read as well.
    pub reads: Vec<PathBuf>,
    /// Programs this is about to run, wherever the user keeps them. Orson's own comes first.
    pub programs: Vec<PathBuf>,
}

fn home() -> PathBuf { let h = os::home(); if h.as_os_str().is_empty() { "/".into() } else { os::real_or(&h) } }
/// Where these really are. People keep links to a dotfiles folder in here.
fn under<S: AsRef<str>>(names: &[S]) -> Vec<PathBuf> { let h = home(); names.iter().map(|n| { os::real_or(&h.join(n.as_ref())) }).collect() }

/// Names that mean settings, instructions or programs, in any agent's folder.
const PROTECTED: &[&str] = &[
    "bin", "downloads", "bundled", "builtin", "updater", "local", "versions", "packages", "vendor_imports",
    "hooks", "hooks.json", "hooks.v1.json", "plugins", "installed-plugins", "marketplaces", "extensions", "skills", "commands", "agents", "rules", "prompts", "workflows", "output-styles", "completions", "themes",
    "config", "config.toml", "config.json", "config.jsonc", "config.yaml", "settings.json", "settings.local.json", "managed_config.toml", "requirements.toml", "sandbox.toml", "keybindings.json", "lsp.json", "mcp.json", "mcp_config.json", "trustedFolders.json",
    "CLAUDE.md", "AGENTS.md", "AGENTS.override.md", "GEMINI.md",
];
#[cfg(unix)]
const SECRETS: &[&str] = &[
    // Keys and logins
    ".ssh", ".aws", ".azure", ".gnupg", ".netrc", ".git-credentials", ".config/git/credentials", ".password-store", ".Xauthority", ".local/share/keyrings", ".config/op", ".config/age", ".config/sops",
    ".config/gh", ".config/hub", ".config/glab-cli", ".config/gcloud", ".config/doctl", ".config/rclone", ".config/stripe", ".config/netlify", "Library/Preferences/netlify", ".config/configstore/firebase-tools.json", ".config/containers/auth.json",
    ".kube", ".docker", ".orbstack", ".colima", ".vault-token", ".terraform.d/credentials.tfrc.json", ".terraformrc", ".oci", ".aliyun", ".fly", ".railway", ".supabase", ".snowflake", ".databrickscfg", ".sentryclirc", ".s3cfg", ".boto", ".wrangler", ".config/.wrangler", "Library/Preferences/.wrangler",
    ".local/share/com.vercel.cli", "Library/Application Support/com.vercel.cli", ".huggingface/token", ".cache/huggingface/token", ".cache/huggingface/stored_tokens", ".kaggle",
    // Package managers. For npm, agents get a copy of the settings without the logins.
    ".npmrc", ".yarnrc.yml", ".pypirc", ".cargo/credentials", ".cargo/credentials.toml", ".gem/credentials", ".m2/settings.xml", ".m2/settings-security.xml", ".gradle/gradle.properties", ".config/pypoetry/auth.toml", "Library/Application Support/pypoetry/auth.toml",
    // Databases
    ".pgpass", ".my.cnf", ".mylogin.cnf",
    // What was typed, which has a password in it sooner or later
    ".zsh_history", ".zsh_sessions", ".bash_history", ".bash_sessions", ".local/share/fish/fish_history", ".local/share/atuin", ".python_history", ".node_repl_history", ".irb_history", ".psql_history", ".mysql_history", ".sqlite_history", ".rediscli_history",
    // Browsers, mail and messages, Orson's own browser included
    ".mozilla", ".thunderbird", ".var/app", ".config/google-chrome", ".config/chromium", ".config/BraveSoftware", ".config/microsoft-edge", ".config/vivaldi", ".config/opera",
    "Library/Application Support/Google", "Library/Application Support/Chromium", "Library/Application Support/Arc", "Library/Application Support/BraveSoftware", "Library/Application Support/Firefox", "Library/Application Support/Microsoft Edge", "Library/Application Support/Vivaldi",
    "Library/Application Support/com.operasoftware.Opera", "Library/Application Support/com.operasoftware.OperaGX", "Library/Application Support/Orion", "Library/Application Support/zen", "Library/Application Support/Comet", "Library/Application Support/Dia",
    "Library/Application Support/Slack", "Library/Application Support/discord", "Library/Application Support/Signal", "Library/Application Support/Telegram Desktop", "Library/Application Support/1Password", "Library/Application Support/Bitwarden", "Library/Application Support/MobileSync",
    "Library/Safari", "Library/Cookies", "Library/Messages", "Library/Mail", "Library/WebKit", "Library/HTTPStorages", "Library/Containers", "Library/Group Containers",
];
/// Logins, but not to an agent that asks the keychain for its own.
#[cfg(unix)]
const KEYCHAIN: &str = "Library/Keychains";

/// What's in plain sight in the home folder is the user's own: documents, photos, other projects.
/// Programs keep their things in hidden folders and in these.
#[cfg(unix)]
const TOOLS: &[&str] = &["Library", "Applications", "Public", "go", "snap"];
/// These are private to the last file, even with programs in them.
#[cfg(unix)]
const PERSONAL: &[&str] = &["Desktop", "Documents", "Downloads", "Movies", "Music", "Pictures", "Videos", "Library/Mobile Documents", "Library/CloudStorage"];

/// Package managers, pointed at a cache of Orson's own. Programs in the user's
/// cache get run again outside the sandbox, so agents only ever read that one.
pub fn cache_env(data_dir: &Path) -> Vec<(String, String)> {
    let dir = data_dir.join("cache");
    [("npm_config_cache", "npm"), ("PNPM_HOME", "pnpm"), ("YARN_CACHE_FOLDER", "yarn"), ("BUN_INSTALL_CACHE_DIR", "bun"), ("PIP_CACHE_DIR", "pip"), ("UV_CACHE_DIR", "uv"), ("CARGO_HOME", "cargo"), ("GOMODCACHE", "gomod"), ("GOCACHE", "go"), ("GRADLE_USER_HOME", "gradle"), ("XDG_CACHE_HOME", "xdg"), ("CLANG_MODULE_CACHE_PATH", "clang"), ("PYTHONPYCACHEPREFIX", "pyc")]
        .map(|(k, d)| (k.to_string(), dir.join(d).to_string_lossy().into_owned())).into_iter()
        // Upgrade adverts only distract an agent.
        .chain([("npm_config_update_notifier".into(), "false".into()), ("NO_UPDATE_NOTIFIER".into(), "1".into())]).collect()
}
/// npm's settings without the logins in them. Without these an agent would look for a
/// company's own packages on the public registry, where anyone can put one by that name.
pub fn npm_settings(data_dir: &Path) -> Option<(String, String)> {
    let text = std::fs::read_to_string(home().join(".npmrc")).ok()?;
    let harmless = |l: &&str| l.split_once('=').is_some_and(|(k, v)| {
        let k = k.trim();
        (k == "registry" || k.ends_with(":registry") || ["cafile", "strict-ssl", "engine-strict", "legacy-peer-deps", "save-exact"].contains(&k)) && !v.contains('@')
    });
    let to = data_dir.join("bin/npmrc");
    std::fs::write(&to, text.lines().filter(harmless).map(|l| format!("{l}\n")).collect::<String>()).ok()?;
    Some(("npm_config_userconfig".into(), to.to_string_lossy().into_owned()))
}
/// Variables to keep from a confined program: ways to act as the user, and other services' secrets.
pub fn hidden_env(profile: &Profile, vars: impl Iterator<Item = String>) -> Vec<String> {
    const DOORS: [&str; 9] = ["SSH_AUTH_SOCK", "SSH_AGENT_PID", "GPG_AGENT_INFO", "TMUX", "DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY", "DBUS_SESSION_BUS_ADDRESS", "DOCKER_HOST"];
    vars.filter(|k| {
        let secret = ["TOKEN", "SECRET", "PASSWORD", "PASSWD", "CREDENTIAL", "PRIVATE_KEY", "API_KEY", "ACCESS_KEY", "APIKEY"].iter().any(|s| k.to_uppercase().contains(s));
        DOORS.contains(&k.as_str()) || (secret && !profile.keys.iter().any(|p| p == "*" || k.starts_with(p.as_str())))
    }).collect()
}

/// Settings, hooks and programs in an agent's folder, by name.
fn protected_in(b: &Bounds) -> Vec<PathBuf> {
    under(&b.profile.state).iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten()
        .filter(|e| PROTECTED.iter().any(|p| e.file_name().eq_ignore_ascii_case(p))).map(|e| e.path()).collect()
}
/// Scripts and programs already in an agent's folder, wherever they are. Hooks and
/// other running copies of the agent may use them. Also the folders on the way to
/// them, since moving one aside and putting another in its place comes to the same.
fn scripts_in(b: &Bounds) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let (mut files, mut dirs) = (vec![], vec![]);
    fn walk(dir: &Path, depth: u32, files: &mut Vec<PathBuf>, dirs: &mut Vec<PathBuf>) -> bool {
        let mut any = false;
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let (path, Ok(kind)) = (e.path(), e.file_type()) else { continue };
            if kind.is_dir() { if depth > 1 && walk(&path, depth - 1, files, dirs) { dirs.push(path); any = true; } continue; }
            let named = path.extension().is_some_and(|x| ["sh", "bash", "zsh", "js", "mjs", "cjs", "ts", "py", "rb", "pl", "ps1", "cmd", "bat"].iter().any(|s| x == *s));
            if named || (kind.is_file() && os::runs(&path)) { files.push(path); any = true; }
        }
        any
    }
    for d in under(&b.profile.state) { walk(&d, 4, &mut files, &mut dirs); }
    (files, dirs)
}
/// Folders the user's shell looks for programs in, unless they're this thread's own.
#[cfg(unix)]
fn program_dirs(b: &Bounds) -> Vec<PathBuf> {
    std::env::split_paths(&crate::proc::path()).filter_map(|p| os::real(&p).ok())
        .filter(|p| p.is_dir() && p != Path::new("/") && ![&b.worktree, &b.tmp].iter().any(|own| p.starts_with(own))).collect()
}
/// Private things in the home folder that aren't secrets, so the user can let a project read them.
#[cfg(unix)]
fn personal() -> Vec<PathBuf> { under(PERSONAL) }
/// Other projects outside the home folder's plain sight: the ones Orson has, those next to this one, and those on another disk with a link in the home folder.
#[cfg(unix)]
fn other_projects(b: &Bounds) -> Vec<PathBuf> {
    let h = home();
    let list = |d: &Path| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path());
    let linked = list(&h).filter(|p| p.is_symlink() && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'))).filter_map(|p| os::real(&p).ok()).filter(|p| ["/Volumes", "/mnt", "/media", "/run/media"].iter().any(|d| p.starts_with(d)));
    let beside = b.project.parent().into_iter().flat_map(list).filter(|p| p.join(".git").exists()).filter_map(|p| os::real(&p).ok());
    b.others.iter().cloned().chain(beside).chain(linked).filter(|p| p.is_dir() && !h.starts_with(p)).collect()
}
/// Folders of programs the user runs. One in bin/ usually needs what's next to that.
#[cfg(unix)]
fn tools(b: &Bounds) -> Vec<PathBuf> {
    let (h, private) = (home(), personal());
    let whole = |p: PathBuf| match p.parent() { Some(up) if !h.starts_with(up) && !private.iter().any(|d| d == up) => up.to_path_buf(), _ => p };
    // A program may need the rest of its folder, unless that's a folder full of other things.
    let folder = |p: &PathBuf| match p.parent() { Some(up) if !h.starts_with(up) && !private.iter().any(|d| d == up) => up.to_path_buf(), _ => p.clone() };
    under(TOOLS).into_iter().chain(program_dirs(b).into_iter().filter(|p| p.starts_with(&h)).map(whole)).chain(b.programs.iter().filter(|p| p.is_file()).map(folder)).collect()
}
/// What this thread is about, wherever it is.
#[cfg(unix)]
fn its_own(b: &Bounds) -> Vec<PathBuf> { [&b.project, &b.common_dir, &b.worktree, &b.tmp].into_iter().chain(&b.git_dir).chain(&b.reads).cloned().collect() }
#[cfg(unix)]
fn secrets(b: &Bounds) -> Vec<PathBuf> {
    let mut all = [under(SECRETS), under(&b.other_logins)].concat();
    if !b.profile.keychain { all.extend(under(&[KEYCHAIN])); }
    all
}

/// Only macOS can refuse to create a file by name, so anything new gets caught afterwards.
pub struct Guard { before: Vec<PathBuf> }
impl Guard {
    pub fn new(b: &Bounds) -> Guard { Guard { before: protected_in(b) } }
    /// Move anything that turned up during the run out of the way, and say what it was.
    pub fn finish(self, b: &Bounds) -> Vec<String> {
        protected_in(b).into_iter().filter(|p| !self.before.contains(p)).filter_map(|p| {
            let to = b.data_dir.join("quarantine").join(crate::vm::id());
            std::fs::create_dir_all(&to).ok()?;
            std::fs::rename(&p, to.join(p.file_name()?)).ok()?;
            Some(p.to_string_lossy().into_owned())
        }).collect()
    }
}

#[cfg(unix)]
fn quote(p: &Path) -> String { serde_json::to_string(&p.to_string_lossy()).unwrap() }
#[cfg(unix)]
fn paths<P: AsRef<Path>>(kind: &str, paths: impl IntoIterator<Item = P>) -> String {
    paths.into_iter().map(|p| format!("({kind} {})", quote(p.as_ref()))).collect::<Vec<_>>().join(" ")
}
#[cfg(unix)]
fn regex_escape(s: &str) -> String { s.chars().flat_map(|c| (!c.is_alphanumeric() && c != '/').then_some('\\').into_iter().chain([c])).collect() }
/// Any capitalisation, because the Mac's disk doesn't tell them apart.
#[cfg(unix)]
fn any_case(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphabetic() { format!("[{}{}]", c.to_ascii_uppercase(), c.to_ascii_lowercase()) } else { regex_escape(&c.to_string()) }).collect()
}

/// macOS. Later rules win.
#[cfg(unix)]
fn seatbelt(b: &Bounds) -> String {
    let mut p = String::from("(version 1)\n(allow default)\n(deny file-write*)\n");
    // A rule with nothing in it would apply to everything.
    let mut rule = |what: &str, filters: String| if !filters.is_empty() { p += &format!("({what} {filters})\n"); };
    let state = under(&b.profile.state);
    rule("allow file-write*", paths("subpath", ["/dev", "/private/tmp", "/private/var/folders"]));
    // Where the Mac looks up which git, clang or python to run, for every program the user starts.
    rule("deny file-write*", r#"(regex "^/private/(tmp|var/folders)/(.*/)?xcrun_db[^/]*$")"#.into());
    rule("allow file-write*", paths("subpath", &state));
    // One rule per name, because the profile's strings have a length limit.
    let by_name = state.iter().flat_map(|d| PROTECTED.iter().map(|n| format!("(regex {})", serde_json::to_string(&format!("^{}/{}(/|$)", regex_escape(&d.to_string_lossy()), any_case(n))).unwrap())));
    rule("deny file-write*", by_name.collect::<Vec<_>>().join(" "));
    let (scripts, on_the_way) = scripts_in(b);
    rule("deny file-write*", paths("literal", scripts.iter().chain(&on_the_way).chain(&state)));
    rule("allow file-write*", paths("literal", under(&b.profile.files)));
    rule("deny file-write*", paths("subpath", program_dirs(b)));

    rule("deny file-write*", paths("subpath", [&b.project, &b.common_dir, &b.data_dir]));
    if b.can_write {
        rule("allow file-write*", paths("subpath", [&b.worktree]));
        rule("deny file-write*", paths("subpath", [&b.common_dir, &b.worktree.join(".git")]));
    }
    rule("allow file-write*", paths("subpath", [&b.common_dir.join("objects"), &b.tmp, &b.data_dir.join("cache")]));
    if let Some(g) = &b.git_dir {
        rule("allow file-write*", paths("subpath", [g]));
        rule("deny file-write*", paths("literal", ["commondir", "gitdir", "config.worktree"].map(|f| g.join(f))));
    }

    // Only what's inside. Programs still have to be able to find their way through.
    rule("deny file-read-data", format!("(regex {})", serde_json::to_string(&format!("^{}/[^.]", regex_escape(&home().to_string_lossy()))).unwrap()));
    rule("allow file-read-data", paths("subpath", under(TOOLS)));
    rule("deny file-read-data", paths("subpath", personal().iter().chain(&other_projects(b))));
    rule("allow file-read-data", paths("subpath", tools(b).iter().filter(|t| !under(TOOLS).contains(t)).chain(&its_own(b)).chain(&state)));
    // Both, because a rule for reading data beats one for all reading, even one that comes later.
    rule("deny file-read* file-read-data", paths("subpath", secrets(b)));
    rule("deny file-read-data", paths("subpath", [&b.data_dir]));
    rule("allow file-read-data", paths("subpath", [&b.worktree, &b.tmp, &b.data_dir.join("bin"), &b.data_dir.join("cache")]));

    // Network addresses have no path, so this only closes sockets that are files.
    rule("deny network-outbound", "(subpath \"/\")".into());
    rule("allow network-outbound", format!("(literal \"/private/var/run/mDNSResponder\") {}", paths("subpath", [&b.tmp])));
    rule("deny mach-lookup", r#"(global-name-regex "^com\\.apple\\.container")"#.into());
    p += "(deny lsopen)\n(deny appleevent-send)\n";
    // Or macOS puts up a window for what an agent runs, that asks the user for their password or to reset their keychain.
    p += "(deny authorization-right-obtain)\n";
    let mut tools = vec!["/usr/bin/osascript", "/bin/launchctl", "/usr/bin/crontab", "/usr/bin/at"];
    if !b.profile.keychain { tools.push("/usr/bin/security"); }
    p += &format!("(deny process-exec {})\n", paths("literal", tools));
    p
}

/// Linux. A private view of the filesystem, built up in order.
#[cfg(unix)]
fn bubblewrap(b: &Bounds) -> Vec<String> {
    let mut a: Vec<String> = vec![];
    let mut add = |parts: &[&str]| a.extend(parts.iter().map(|s| s.to_string()));
    let s = |p: &Path| p.to_string_lossy().into_owned();
    add(&["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc"]);
    // Private /tmp and /run also hide container engines and the desktop session.
    add(&["--tmpfs", "/tmp", "--tmpfs", "/run", "--ro-bind-try", "/run/systemd/resolve", "/run/systemd/resolve", "--ro-bind-try", "/run/current-system", "/run/current-system"]);
    // Emptied out first, so that what's needed can go back in.
    let hide = |p: &Path| if p.is_dir() { vec!["--tmpfs".to_string(), s(p)] } else { vec!["--ro-bind".into(), "/dev/null".into(), s(p)] };
    let h = home();
    let in_sight = std::fs::read_dir(&h).into_iter().flatten().flatten().filter(|e| { let n = e.file_name(); let n = n.to_string_lossy(); !n.starts_with('.') && !TOOLS.contains(&n.as_ref()) && !e.path().is_symlink() }).map(|e| e.path());
    for p in in_sight.chain(personal()).chain(other_projects(b)).filter(|p| p.exists() && !h.starts_with(p)) { add(&hide(&p).iter().map(String::as_str).collect::<Vec<_>>()); }
    for p in tools(b).iter().chain(&b.reads) { add(&["--ro-bind-try", &s(p), &s(p)]); }
    // A file is saved by putting a new one in its place, and here that only works if there can be one beside it.
    // So its folder is made again in memory, with everything that's in it still closed.
    let files = under(&b.profile.files);
    let mut around: Vec<&Path> = files.iter().filter_map(|p| p.parent()).filter(|d| **d != h && d.is_dir()).collect();
    around.sort(); around.dedup();
    for d in around {
        add(&["--tmpfs", &s(d)]);
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() { let p = s(&e.path()); add(&["--ro-bind-try", &p, &p]); }
    }
    for p in under(&b.profile.state).iter().chain(&files) { add(&["--bind-try", &s(p), &s(p)]); }
    let (scripts, on_the_way) = scripts_in(b);
    // Binding a folder to itself is enough to keep it from being moved.
    for p in on_the_way.iter().rev() { add(&["--bind-try", &s(p), &s(p)]); }
    for p in scripts.iter().chain(&protected_in(b)).chain(&program_dirs(b)) { add(&["--ro-bind-try", &s(p), &s(p)]); }
    for p in [&b.project, &b.common_dir] { add(&["--ro-bind", &s(p), &s(p)]); }
    add(&["--tmpfs", &s(&b.data_dir)]);
    let (bin, cache) = (b.data_dir.join("bin"), b.data_dir.join("cache"));
    add(&["--ro-bind-try", &s(&bin), &s(&bin), "--bind-try", &s(&cache), &s(&cache)]);
    add(&[if b.can_write { "--bind" } else { "--ro-bind" }, &s(&b.worktree), &s(&b.worktree)]);
    let dot_git = s(&b.worktree.join(".git"));
    add(&["--ro-bind-try", &dot_git, &dot_git, "--ro-bind", &s(&b.common_dir), &s(&b.common_dir)]);
    for p in [&b.common_dir.join("objects"), &b.tmp] { add(&["--bind", &s(p), &s(p)]); }
    if let Some(g) = &b.git_dir {
        add(&["--bind", &s(g), &s(g)]);
        for f in ["commondir", "gitdir"] { let f = s(&g.join(f)); add(&["--ro-bind-try", &f, &f]); }
    }
    // Last, because the project or a folder the user allowed might have some of these inside.
    for p in secrets(b).iter().filter(|p| p.exists()) { add(&hide(p).iter().map(String::as_str).collect::<Vec<_>>()); }
    add(&["--unshare-pid", "--unshare-ipc", "--die-with-parent", "--new-session", "--chdir", &s(&b.worktree), "--"]);
    a
}

pub static SANDBOX: LazyLock<SandboxInfo> = LazyLock::new(|| {
    if cfg!(target_os = "macos") {
        let ready = Path::new("/usr/bin/sandbox-exec").exists();
        return SandboxInfo { ready, reason: (!ready).then(|| "This version of macOS has no sandbox-exec.".into()), limits: None };
    }
    #[cfg(windows)]
    return { let r = os::fence::possible(); SandboxInfo { ready: r.is_ok(), reason: r.err().map(|e| format!("Windows won't confine programs here: {e}")), limits: Some(LIMITS.into()) } };
    #[cfg(unix)]
    {
    // Being installed isn't enough: some distributions block what it needs.
    let r = crate::proc::quick(&["bwrap", "--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc", "--unshare-pid", "true"], 10);
    let reason = if r.ok() { None } else if r.missing { Some("Install bubblewrap so agents can be confined, for example: sudo apt install bubblewrap".into()) } else if Path::new("/etc/apparmor.d").exists() { Some("This system blocks bubblewrap until it's told otherwise. Run Orson's installer again, and it offers to change that.".into()) } else { Some(format!("bubblewrap can't start here: {}", r.stderr.trim())) };
    SandboxInfo { ready: r.ok(), reason, limits: None }
    }
});
/// What the user should know about it on Windows.
#[cfg(windows)]
const LIMITS: &str = "On Windows, agents can read all your files. They can only change copies of projects, including those of other threads. Git Bash doesn't start for them, so they use PowerShell.";
#[cfg(windows)]
fn fence(b: &Bounds) -> os::fence::Fence {
    let (scripts, _) = scripts_in(b);
    let open = under(&b.profile.state).into_iter().chain(under(&b.profile.files)).chain([b.tmp.clone(), b.data_dir.join("cache")]);
    let work = b.can_write.then(|| [b.common_dir.join("objects"), b.worktree.clone()]).into_iter().flatten().chain(b.git_dir.clone());
    let closed = scripts.into_iter().chain(protected_in(b)).chain([b.worktree.join(".git"), b.common_dir.clone()]).chain(b.git_dir.iter().flat_map(|g| ["commondir", "gitdir", "config.worktree"].map(|f| g.join(f))));
    os::fence::Fence { open: open.collect(), work: work.collect(), closed: closed.collect(), looking: !b.can_write }
}

pub fn confine(argv: Vec<String>, b: &Bounds) -> Vec<String> {
    let real = os::real_or;
    let b = Bounds {
        project: real(&b.project), common_dir: real(&b.common_dir), git_dir: b.git_dir.as_deref().map(real),
        worktree: real(&b.worktree), tmp: real(&b.tmp), data_dir: real(&b.data_dir), can_write: b.can_write,
        profile: b.profile.clone(), other_logins: b.other_logins.clone(),
        others: b.others.iter().map(|p| real(p)).collect(), reads: b.reads.iter().map(|p| real(p)).collect(), programs: b.programs.iter().map(|p| real(p)).collect(),
    };
    #[cfg(windows)]
    let wrap: Vec<String> = { let me = b.programs.first().cloned().unwrap_or_default(); vec![me.to_string_lossy().into(), "fence".into(), fence(&b).write_down(&b.data_dir), "--".into()] };
    #[cfg(unix)]
    let wrap = if cfg!(target_os = "macos") { vec!["/usr/bin/sandbox-exec".into(), "-p".into(), seatbelt(&b)] } else { [vec!["bwrap".into()], bubblewrap(&b)].concat() };
    [wrap, argv].concat()
}
