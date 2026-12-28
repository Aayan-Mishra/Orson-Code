//! Installing, signing in and updating, on a pretend computer. Every program an agent's maker
//! gives out is a stand-in here, and so is `curl`, so nothing is ever downloaded or signed in to.
#![cfg(unix)]
mod common;
use common::*;
use orson::types::*;
use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::LazyLock;

const PROGRAMS: &[(&str, &str)] = &[
    ("claude", r#"case "$*" in
        --version) echo '2.1.0 (Claude Code)';;
        'auth status') if [ -e "$HOME/claude-in" ]; then echo '{"loggedIn":true}'; else echo '{"loggedIn":false}'; fi;;
        'auth login') [ -z "$CLAUDECODE" ] || { echo 'Already inside Claude Code'; exit 1; }
            [ -t 0 ] || exit 9
            printf 'Paste the code: '; read code
            if [ "$code" = 1234 ]; then touch "$HOME/claude-in"; echo Welcome; else printf '\033[31mThat code is wrong\033[0m\n'; exit 1; fi;;
        update) echo 'Already up to date';;
    esac"#),
    ("codex", r#"case "$1" in
        --version) echo 'codex-cli 1.0.0';;
        update) touch "$HOME/codex-new"; echo Updated;;
        *) [ -e "$HOME/codex-new" ] || { echo "Error loading config: unknown variant" >&2; exit 1; }; [ "$1" = login ] && echo 'Logged in';;
    esac"#),
    // The first download fails, the way it does without a connection.
    ("curl", r##"[ "$*" = '-fsSL https://cli.devin.ai/install.sh' ] || { echo "Unexpected: $*" >&2; exit 2; }
        if [ ! -e "$HOME/online" ]; then echo 'curl: (6) Could not resolve host' >&2; exit 6; fi
        echo 'mkdir -p "$HOME/.local/bin"; printf "#!/bin/sh\necho devin 3.0 not logged in\n" > "$HOME/.local/bin/devin"; chmod +x "$HOME/.local/bin/devin"; echo Installed'"##),
    ("container", r#"case "$*" in
        'system status') [ -e "$HOME/vms-on" ];;
        'system start --enable-kernel-install') touch "$HOME/vms-on";;
    esac"#),
    ("opencode", "exit 1"), ("hermes", r#"exec "$HOME/.hermes/gone/hermes" "$@""#), ("agy", "exit 1"), ("grok", "exit 1"), ("muse", "exit 1"), ("docker", "exit 1"), ("podman", "exit 1"), ("ollama", "exit 1"),
];
/// Its home folder. Every test starts here. It isn't in the temporary folder, which Linux's sandbox hides.
static COMPUTER: LazyLock<PathBuf> = LazyLock::new(|| {
    let home = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("pretend-computer");
    let _ = std::fs::remove_dir_all(&home);
    let bin = home.join("programs");
    std::fs::create_dir_all(&bin).unwrap();
    let home = home.canonicalize().unwrap();
    for (name, script) in PROGRAMS {
        std::fs::write(bin.join(name), format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", bin.display());
    std::fs::write(home.join(".profile"), format!("PATH=\"$HOME/.local/bin:{path}\"\n")).unwrap();
    // SAFETY: every test waits for this before doing anything else.
    unsafe { for (k, v) in [("HOME", home.to_str().unwrap()), ("PATH", &path), ("SHELL", "/bin/sh"), ("CLAUDECODE", "1"), ("ORSON_OLLAMA_URL", "http://127.0.0.1:9")] { std::env::set_var(k, v); } }
    home
});

fn state(a: &App) -> Value { a.call("state", json!({})).unwrap() }
fn agent(a: &App, id: &str) -> Value { state(a)["machine"]["agents"].as_array().unwrap().iter().find(|x| x["id"] == id).unwrap().clone() }
fn set_up(a: &App, tool: &str, need: Option<&str>) -> Result<Value, String> { a.call("setUp", json!({ "tool": tool, "need": need, "cols": 80, "rows": 24 })) }
fn shown(a: &App, tool: &str) -> String { a.pushed.lock().unwrap().iter().filter_map(|p| if let Push::Term { id, data } = p { (*id == format!("setup:{tool}")).then(|| data.clone()) } else { None }).collect() }
/// Wait for a tool's setup to end, and give what went wrong.
fn ended(a: &App, tool: &str) -> Option<String> {
    let find = || state(a)["setups"].as_array().unwrap().iter().find(|s| s["tool"] == tool).cloned();
    a.until("the setup ends", || find().is_none_or(|s| s["running"] == false));
    find().map(|s| s["error"].as_str().unwrap().to_string())
}

#[test]
fn signing_in_happens_in_a_terminal_you_can_type_in() {
    LazyLock::force(&COMPUTER);
    let a = App::new(&[]);
    assert!(set_up(&a, "claude", None).unwrap_err().contains("still looking"));
    a.engine.refresh();
    let c = agent(&a, "claude");
    assert_eq!((&c["ready"], &c["reason"]), (&json!(false), &json!("Not signed in")));
    assert_eq!((&c["fix"]["need"], &c["fix"]["command"]), (&json!("signIn"), &json!("claude auth login")));
    let asks = |n: usize| a.until("it asks for the code", || shown(&a, "claude").matches("Paste the code").count() == n);

    set_up(&a, "claude", None).unwrap();
    asks(1);
    assert_eq!(a.engine.busy(), 1, "quitting now would cut it short");
    set_up(&a, "claude", None).unwrap();
    a.call("termWrite", json!({ "id": "setup:claude", "data": "9999\r" })).unwrap();
    let error = ended(&a, "claude").expect("a wrong code doesn't sign you in");
    assert!(error.ends_with("That code is wrong"), "{error:?}");
    assert_eq!(shown(&a, "claude").matches("Paste the code").count(), 1, "asking twice doesn't start it twice");

    // Closing it is a choice, not a failure.
    set_up(&a, "claude", None).unwrap();
    asks(2);
    a.call("termClose", json!({ "id": "setup:claude" })).unwrap();
    assert_eq!((ended(&a, "claude"), &agent(&a, "claude")["ready"]), (None, &json!(false)));

    set_up(&a, "claude", None).unwrap();
    asks(3);
    a.call("termWrite", json!({ "id": "setup:claude", "data": "1234\r" })).unwrap();
    assert_eq!(ended(&a, "claude"), None);
    let c = agent(&a, "claude");
    assert_eq!((&c["ready"], &c["reason"], &c["fix"]), (&json!(true), &Value::Null, &Value::Null));

    // Nothing is wrong now, but it can still be updated.
    assert!(set_up(&a, "claude", None).unwrap_err().contains("ready to use"));
    assert!(set_up(&a, "claude", Some("install")).is_err());
    set_up(&a, "claude", Some("update")).unwrap();
    assert_eq!(ended(&a, "claude"), None);
    assert!(shown(&a, "claude").contains("Already up to date"));
    assert!(set_up(&a, "nobody", None).is_err());
}

#[test]
fn installing_only_counts_once_the_program_is_there() {
    let home = LazyLock::force(&COMPUTER);
    let a = App::new(&[]);
    a.engine.refresh();
    let d = agent(&a, "devin");
    assert_eq!((&d["reason"], &d["fix"]["command"]), (&json!("Not installed"), &json!("curl -fsSL https://cli.devin.ai/install.sh | bash")));
    // All that's left of this one is a script that used to start it.
    let h = agent(&a, "hermes");
    assert_eq!((&h["reason"], &h["fix"]["need"]), (&json!("Not installed"), &json!("install")));
    set_up(&a, "devin", None).unwrap();
    let error = ended(&a, "devin").expect("a failed download isn't a success");
    assert!(error.contains("Could not resolve host"), "{error:?}");

    std::fs::write(home.join("online"), "").unwrap();
    set_up(&a, "devin", None).unwrap();
    assert_eq!(ended(&a, "devin"), None);
    // It went somewhere that wasn't on the PATH, and signing in is what's left.
    let d = agent(&a, "devin");
    assert_eq!((&d["reason"], &d["fix"]["need"], &d["version"]), (&json!("Not signed in"), &json!("signIn"), &json!("devin 3.0 not logged in")));

    let c = agent(&a, "codex");
    assert_eq!((&c["fix"]["need"], &c["reason"]), (&json!("update"), &json!("Error loading config: unknown variant")));
    set_up(&a, "codex", None).unwrap();
    assert_eq!((ended(&a, "codex"), &agent(&a, "codex")["ready"]), (None, &json!(true)));
}

#[test]
fn an_agent_that_only_says_so_when_asked_can_still_be_signed_in_to() {
    let home = LazyLock::force(&COMPUTER);
    let a = App::with(vec![json!({ "id": "shy", "name": "Shy", "login": "touch \"$HOME/shy-in\"",
        "command": ["/bin/sh", "-c", format!("if [ -e '{}/shy-in' ]; then echo hello; else echo 'You are not logged in' >&2; exit 1; fi", home.display())] })]);
    let (_, p) = a.repo(FILES);
    a.engine.refresh();
    assert_eq!(agent(&a, "shy")["ready"], true);
    let id = a.start(&p, "shy", "hi", json!({}));
    assert_eq!(a.settle(&id).turns[0].error.as_deref(), Some("Not signed in. Run: touch \"$HOME/shy-in\""));
    assert_eq!((&agent(&a, "shy")["ready"], &agent(&a, "shy")["fix"]["need"]), (&json!(false), &json!("signIn")));
    a.engine.refresh();
    assert_eq!(agent(&a, "shy")["ready"], false, "looking again doesn't forget what it said");
    set_up(&a, "shy", None).unwrap();
    assert_eq!((ended(&a, "shy"), &agent(&a, "shy")["ready"]), (None, &json!(true)));
    a.send(&id, "shy", "hi again");
    assert_eq!(a.settle(&id).turns[1].outcome, Some(Outcome::Done));
}

#[test]
fn your_own_agent_can_be_added_and_removed() {
    LazyLock::force(&COMPUTER);
    let a = App::new(&[]);
    let add = |agent: Value| a.call("saveAgent", json!({ "agent": agent }));
    let echo = json!({ "id": "", "name": "My Agent", "command": ["/bin/sh", "-c", "echo \"you said: $1\"", "agent", "{prompt}"] });
    add(echo.clone()).unwrap();
    assert_eq!((&agent(&a, "my-agent")["name"], &agent(&a, "my-agent")["ready"]), (&json!("My Agent"), &json!(true)));
    let (_, p) = a.repo(FILES);
    let id = a.start(&p, "my-agent", "hello", json!({}));
    a.settle(&id);
    assert!(a.events(&id).iter().any(|e| e.kind == Kind::Text && e.body.contains("you said: hello")));
    add(echo).unwrap();
    assert_eq!(agent(&a, "my-agent-2")["ready"], true, "the same name twice is fine");
    assert!(add(json!({ "id": "claude", "name": "Not Claude", "command": ["x"] })).unwrap_err().contains("already taken"));
    assert!(add(json!({ "id": "", "name": "Nosy", "command": ["x"], "folders": ["../elsewhere"] })).is_err());
    a.call("removeAgent", json!({ "id": "my-agent" })).unwrap();
    let left: Vec<String> = state(&a)["machine"]["agents"].as_array().unwrap().iter().map(|x| x["id"].as_str().unwrap().to_string()).filter(|x| x.starts_with("my-")).collect();
    assert_eq!(left, ["my-agent-2"], "a refused change leaves the others alone");
}

#[test]
fn vms_can_be_switched_on() {
    LazyLock::force(&COMPUTER);
    let a = App::new(&[]);
    a.engine.refresh();
    let vm = state(&a)["machine"]["vm"].clone();
    if cfg!(target_os = "macos") {
        assert_eq!((&vm["ready"], &vm["fix"]["need"]), (&json!(false), &json!("start")));
        set_up(&a, "vm", None).unwrap();
        assert_eq!(ended(&a, "vm"), None);
        assert_eq!(state(&a)["machine"]["vm"]["name"], "Apple container");
    } else {
        assert!(vm["fix"]["page"].as_str().unwrap().starts_with("https://"));
        assert!(set_up(&a, "vm", None).unwrap_err().contains("by hand"));
    }
}

#[test]
fn auto_leaves_an_agent_that_may_be_signed_out_for_last() {
    LazyLock::force(&COMPUTER);
    let a = App::new(&[("solver", "echo right > answer.txt")]);
    a.engine.refresh();
    assert_eq!(agent(&a, "muse")["ready"], true, "it can't say, so it might be");
    let (_, p) = a.repo(FILES);
    let picks = a.call("picks", json!({ "project": p })).unwrap();
    assert!(picks.as_array().unwrap().iter().all(|p| p["agent"] != "muse"), "{picks}");
}
