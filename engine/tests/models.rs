//! Which models each agent offers, asked of stand-ins that answer the way the real ones do.
#![cfg(unix)]
mod common;
use common::*;
use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::LazyLock;

const PROGRAMS: &[(&str, &str)] = &[
    ("claude", r#"case "$*" in
        --version) echo '2.1.358 (Claude Code)';;
        'auth status') echo '{"loggedIn":true}';;
        *--safe-mode*) read hello
            [ -e "$HOME/old-claude" ] && { echo "error: unknown option '--safe-mode'" >&2; exit 1; }
            case "$hello" in *'"subtype":"initialize"'*) echo '{"type":"system"}'; cat "$HOME/menu.json";; esac;;
        *) for a; do [ "$last" = --model ] && model="$a"; last="$a"; done
            echo '{"type":"assistant","message":{"content":[{"type":"text","text":"I am '"$model"'"}]}}'
            echo '{"type":"result","subtype":"success","result":"I am '"$model"'","session_id":"s1"}';;
    esac"#),
    ("agy", r#"case "$1" in models) printf 'gemini-helium-high\tGemini Helium (High)\ngemini-helium-low\tGemini Helium (Low)\n';; *) echo 1.6.4;; esac"#),
    ("opencode", r#"case "$1" in models) printf 'nvidia/translator\nnvidia/z-ai/glm-5.3-flash\nnvidia/z-ai/glm-9\n';; *) echo 2.6.7;; esac"#),
    ("codex", "exit 1"), ("grok", "exit 1"), ("muse", "exit 1"), ("devin", "exit 1"), ("hermes", "exit 1"), ("docker", "exit 1"), ("podman", "exit 1"), ("container", "exit 1"), ("ollama", "exit 1"),
];
static HOME: LazyLock<PathBuf> = LazyLock::new(|| {
    let home = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("models-computer");
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(home.join("programs")).unwrap();
    std::fs::create_dir_all(home.join("cache/opencode")).unwrap();
    let home = home.canonicalize().unwrap();
    for (name, script) in PROGRAMS {
        let f = home.join("programs").join(name);
        std::fs::write(&f, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(f, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let menu = json!({ "type": "control_response", "response": { "subtype": "success", "request_id": "orson", "response": { "account": { "email": "someone@example.com", "organization": "Example" }, "models": [
        { "value": "default", "resolvedModel": "claude-opus-5-6", "displayName": "Default (recommended)" },
        { "value": "opus", "resolvedModel": "claude-opus-5-6", "displayName": "Opus 5.6" },
        { "value": "claude-opus-5-5", "resolvedModel": "claude-opus-5-5", "displayName": "Opus 5.5", "overflow": true }] } } });
    std::fs::write(home.join("menu.json"), format!("{menu}\n")).unwrap();
    std::fs::write(home.join("cache/opencode/models.json"), json!({ "nvidia": { "models": {
        "translator": { "name": "Translator", "tool_call": false },
        "z-ai/glm-9": { "name": "GLM-9", "description": "Not known to Orson.", "tool_call": true, "cost": { "input": 0, "output": 0 } } } } }).to_string()).unwrap();
    let path = format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", home.join("programs").display());
    let cache = home.join("cache");
    // SAFETY: every test waits for this before doing anything else.
    unsafe { for (k, v) in [("HOME", home.to_str().unwrap()), ("PATH", &path), ("SHELL", "/bin/sh"), ("XDG_CACHE_HOME", cache.to_str().unwrap()), ("ORSON_OLLAMA_URL", "http://127.0.0.1:9")] { std::env::set_var(k, v); } }
    home
});
fn agent(a: &App, id: &str) -> Value { a.call("state", json!({})).unwrap()["machine"]["agents"].as_array().unwrap().iter().find(|x| x["id"] == id).unwrap().clone() }

/// One test, because they share a computer and change what's on it.
#[test]
fn every_agent_says_what_it_offers() {
    let home = &*HOME;
    let a = App::new(&[]);
    a.engine.refresh();
    let c = agent(&a, "claude");
    assert_eq!(c["models"], json!(["default", "claude-opus-5-6", "claude-opus-5-5"]));
    let x = &c["about"]["claude-opus-5-6"];
    assert_eq!((&x["name"], &x["price"], &x["smart"], &x["fast"], &x["older"]), (&json!("Opus 5.6"), &json!(2), &json!(5), &json!(3), &json!(false)));
    assert_eq!(c["about"]["claude-opus-5-5"]["older"], true);
    // The answer says whose account it is. That stays out of everything Orson keeps and shows.
    assert!(!a.call("state", json!({})).unwrap().to_string().contains("example.com"));

    let g = agent(&a, "antigravity");
    assert_eq!(g["models"], json!(["default", "gemini-helium-low", "gemini-helium-high"]));
    assert_eq!(g["about"]["gemini-helium-low"]["name"], "Gemini Helium (Low)");

    let o = agent(&a, "opencode");
    assert_eq!(o["models"], json!(["nvidia/z-ai/glm-5.3-flash", "nvidia/z-ai/glm-9"]));
    assert_eq!((&o["about"]["nvidia/z-ai/glm-9"]["note"], &o["about"]["nvidia/z-ai/glm-9"]["price"], &o["about"]["nvidia/z-ai/glm-9"]["smart"]), (&json!("Not known to Orson"), &json!(5), &Value::Null));

    // A thread from before Orson knew full names still runs, and what it did counts for the model it was.
    let (_, p) = a.repo(FILES);
    for model in ["opus", "claude-opus-5-5", "opus"] {
        let id = a.start(&p, "claude", "What does this do?", json!({ "message": { "text": "What does this do?", "agent": "claude", "model": model, "access": "write" } }));
        a.settle(&id);
        assert!(a.events(&id).iter().any(|e| e.body == format!("I am {model}")), "{:?}", a.events(&id).iter().map(|e| &e.body).collect::<Vec<_>>());
    }
    let picks = a.call("picks", json!({ "project": p })).unwrap();
    assert_eq!((&picks[0]["agent"], &picks[0]["model"]), (&json!("claude"), &json!("claude-opus-5-6")));

    // An older Claude Code can't say, so its short names have to do.
    std::fs::write(home.join("old-claude"), "").unwrap();
    a.engine.refresh();
    let c = agent(&a, "claude");
    assert_eq!((&c["ready"], &c["models"]), (&json!(true), &json!(["default", "opus", "sonnet", "haiku", "fable"])));
    assert_eq!((&c["about"]["opus"]["name"], &c["about"]["opus"]["smart"]), (&json!("Opus"), &Value::Null));
}
