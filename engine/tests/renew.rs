//! Claude Code's login runs out every few hours. Behind the sandbox it can't save the new one, so Orson
//! has it do that outside. Asked of a stand-in that says and does what the real one does.
#![cfg(target_os = "macos")]
mod common;
use common::*;
use orson::types::*;
use serde_json::json;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::LazyLock;

/// `keychain` holds its login. Like the real one, that's a file it can only change from outside.
const CLAUDE: &str = r#"#!/bin/sh
k="$HOME/Library/Keychains/login"
case "$*" in
    --version) echo '2.1.358 (Claude Code)';;
    'auth status') echo asked >> "$HOME/checks"; [ -e "$HOME/broken" ] || [ -s "$k" ] || echo good > "$k"; echo '{"loggedIn":true}';;
    *--safe-mode*) ;;
    *) said=$(cat); echo '{"type":"system","subtype":"init","session_id":"s1"}'
        text() { echo '{"type":"assistant","message":{"content":[{"type":"text","text":"'"$1"'"}]}}'; }
        out() { echo '{"type":"result","is_error":true,"total_cost_usd":0.5,"session_id":"s1","result":"Failed to refresh OAuth token: can'"'"'t save to the Keychain. If locked, run `security unlock-keychain`. If sandboxed, use `claude setup-token`. Otherwise, retry, then `claude auth login`"}'; exit 1; }
        # A new login can't be saved from in here.
        [ -s "$k" ] || { echo new > "$k"; } 2>/dev/null
        [ -s "$k" ] || out
        case "$said$*" in
            *'Carry on'*'--resume s1'*) text 'And the other half'; echo done >> both.txt;;
            *long*) text 'One half'; echo half > both.txt; out;;
            *window*) text "$(/usr/bin/security authorize system.privilege.admin 2>&1)";;
            *) text 'All of it';;
        esac
        echo '{"type":"result","is_error":false,"total_cost_usd":0.25,"session_id":"s1","result":"ok"}';;
esac
"#;
static HOME: LazyLock<PathBuf> = LazyLock::new(|| {
    let home = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("renew-computer");
    let _ = std::fs::remove_dir_all(&home);
    for d in ["programs", "Library/Keychains", ".claude"] { std::fs::create_dir_all(home.join(d)).unwrap(); }
    let home = home.canonicalize().unwrap();
    for name in ["claude", "agy", "opencode", "codex", "grok", "muse", "devin", "hermes", "docker", "podman", "container", "ollama"] {
        let f = home.join("programs").join(name);
        std::fs::write(&f, if name == "claude" { CLAUDE } else { "#!/bin/sh\nexit 1\n" }).unwrap();
        std::fs::set_permissions(f, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", home.join("programs").display());
    // SAFETY: every test waits for this before doing anything else.
    unsafe { for (k, v) in [("HOME", home.to_str().unwrap()), ("PATH", &path), ("SHELL", "/bin/sh"), ("ORSON_OLLAMA_URL", "http://127.0.0.1:9")] { std::env::set_var(k, v); } }
    home
});
fn said(a: &App, id: &str) -> Vec<String> { a.events(id).into_iter().filter(|e| e.kind == Kind::Text).map(|e| e.body).collect() }

/// One test, because they share a computer and change what's on it.
#[test]
fn a_login_that_runs_out_is_renewed_outside_the_sandbox() {
    let home = &*HOME;
    let a = App::new(&[]);
    let (_, p) = a.repo(FILES);
    let checks = || std::fs::read_to_string(home.join("checks")).unwrap_or_default().lines().count();
    let keychain = home.join("Library/Keychains/login");
    let go = |text: &str| { let id = a.start(&p, "claude", text, json!({ "check": { "cmd": "", "runIn": "host", "tries": 1 } })); let t = a.settle(&id); (id, t) };

    // It ran out before the message: nobody notices.
    std::fs::write(&keychain, "").unwrap();
    let before = checks();
    let (id, t) = go("short");
    assert_eq!((t.turns[0].outcome, &t.turns[0].error), (Some(Outcome::Done), &None));
    assert_eq!(said(&a, &id), ["All of it"]);
    assert!(checks() > before);

    // It runs out halfway: it goes on in the same conversation, and nothing it did is lost or done twice.
    let (id, t) = go("long");
    assert_eq!((t.turns[0].outcome, &t.turns[0].error), (Some(Outcome::Done), &None));
    assert_eq!(said(&a, &id), ["One half", "And the other half"]);
    assert_eq!(std::fs::read_to_string(a.worktree(&id).join("both.txt")).unwrap(), "half\ndone\n");
    assert_eq!(t.turns[0].cost, 0.75, "both halves count");

    // And no window from macOS asks the user for anything. It would say -60007 if it only wasn't allowed to show one.
    let (id, _) = go("window");
    assert!(said(&a, &id)[0].contains("-60005"), "{:?}", said(&a, &id));

    // It can't be renewed at all: say what helps, once.
    std::fs::write(home.join("broken"), "").unwrap();
    std::fs::write(&keychain, "").unwrap();
    let (_, t) = go("short");
    let e = t.turns[0].error.clone().unwrap();
    assert!(e.contains("couldn't renew its sign-in") && e.contains("run `claude` once"), "{e}");
    assert_eq!(std::fs::read_to_string(&keychain).unwrap(), "", "the sandbox still keeps it out of the keychain");
}
