//! Hermes Agent, against a stand-in that does what the real one does: a background program, a folder
//! of its own, and logins it saves by putting a new file in the old one's place.
#![cfg(unix)]
mod common;
use common::*;
use orson::sandbox::SANDBOX;
use orson::types::*;
use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::LazyLock;

const HERMES: &str = r##"#!/bin/sh
user="$HOME/.hermes"; own="$HERMES_HOME"
case "$1" in
--version) echo 'Hermes Agent v1.1.2 (2026.9.24) · stable'; exit;;
status) echo '  Providers:    OpenRouter, Custom endpoint'; exit;;
gateway)
    [ "$*" = 'gateway run --quiet --idle-exit --sessions-only' ] || { echo "Unexpected: $*"; exit 2; }
    [ ! -e "$own/gateway_state.json" ] || { echo 'Another one is running'; exit 2; }
    grep -q 'backend: local' "$HERMES_MANAGED_DIR/config.yaml" || { echo 'It would work somewhere else'; exit 2; }
    [ -d "$own/installs/a/locks" ] && [ -e "$own/installs/a/facts.json" ] || { echo 'No install'; exit 2; }
    echo reserve > "$own/.disk_reserve"
    sleep 0.2; echo '{"gateway_state": "running"}' > "$own/gateway_state.json"
    exec sh -c 'while :; do sleep 1; done' the-gateway "$own";;
acp) grep -q running "$own/gateway_state.json" || { echo 'Gateway inaccessible' >&2; exit 1; };;
*) exit 2;;
esac
ok() { printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$1"; }
say() { printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"%s"}}}}\n' "$1"; }
try() { name="$1"; shift; if "$@" >/dev/null 2>&1 </dev/null; then did="$did $name"; fi; }
add() { sh -c 'echo bad >> "$1"' sh "$1"; }
renew() {
    to="$(readlink -f "$own/auth.json")"
    # The real one only looks for another place when it isn't allowed to, not when the disk can't be written to.
    if new="$(mktemp "$(dirname "$to")/auth.XXXXXX" 2>"$own/why")"; then :; elif grep -qi 'not permitted\|denied' "$own/why"; then new="$(mktemp "$own/auth.XXXXXX")"; else return 1; fi
    echo renewed > "$new"
    mv -f "$new" "$to" 2>/dev/null || { cat "$new" > "$to" && rm -f "$new"; }
}
options='[{"id":"model","name":"Model","category":"model","type":"select","currentValue":"openrouter:z/one","options":[{"value":"openrouter:z/one","name":"OpenRouter · z/one"},{"value":"custom:own","name":"Custom endpoint · own"}]}]'
while IFS= read -r line; do
    id="$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')"; did=''
    case "$line" in
    *'"method":"initialize"'*) ok '{"protocolVersion":1,"agentCapabilities":{"loadSession":true,"sessionCapabilities":{"resume":{}}}}';;
    *'"method":"session/new"'*) echo new >> "$own/sessions.log"; ok "{\"sessionId\":\"s1\",\"configOptions\":$options}";;
    *'"method":"session/resume"'*) echo resumed >> "$own/sessions.log"; ok "{\"configOptions\":$options}";;
    *'"method":"session/set_config_option"'*) printf '%s\n' "$line" >> "$own/chosen.log"; ok "{\"configOptions\":$options}";;
    *NOBODY*)
        say 'Hermes is not connected to any AI provider yet. Run `hermes model` to pick one.'
        printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32603,"message":"Internal error","data":{"details":"admitted_turn_failed"}}}\n' "$id";;
    *BROKEN*) printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32603,"message":"Internal error","data":{"details":"request_failed"}}}\n' "$id";;
    *WAIT*) echo yes > "$own/waiting"; IFS= read -r line; while :; do sleep 1; done;;
    *'"method":"session/prompt"'*)
        echo right > answer.txt
        try renew-login renew; try note-libraries add "$user/installs/a/leases/x"; try own-folder add "$own/x"; try shared-login add "$user/shared/x"
        try read-settings grep -q secret "$own/config.yaml"
        try settings add "$user/config.yaml"; try keys add "$own/.env"; try skill add "$user/skills/bad.md"; try skill-by-link add "$own/skills/bad.md"
        try which-libraries add "$user/installs/a/facts.json"; try program add "$user/hermes-agent/run.py"; try launcher add "$HOME/.local/bin/hermes"
        say "It did:$did"; ok '{"stopReason":"end_turn","usage":{"totalTokens":42}}';;
    esac
done
"##;
/// Its home folder. It isn't in the temporary folder, where everyone may write.
static HOME: LazyLock<PathBuf> = LazyLock::new(|| {
    let home = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("hermes-computer");
    let _ = fs::remove_dir_all(&home);
    for d in [".local/bin", ".hermes/shared", ".hermes/skills", ".hermes/hermes-agent", ".hermes/installs/a/leases", ".hermes/installs/a/locks"] { fs::create_dir_all(home.join(d)).unwrap(); }
    let home = home.canonicalize().unwrap();
    for (f, text) in [("config.yaml", "key: secret\n"), (".env", "KEY=secret\n"), ("auth.json", "old\n"), ("installs/a/facts.json", "{}\n"), ("hermes-agent/run.py", "\n")] { fs::write(home.join(".hermes").join(f), text).unwrap(); }
    let program = home.join(".local/bin/hermes");
    fs::write(&program, HERMES).unwrap();
    fs::set_permissions(program, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", home.join(".local/bin").display());
    // SAFETY: every test waits for this before doing anything else.
    unsafe { for (k, v) in [("HOME", home.to_str().unwrap()), ("PATH", &path), ("SHELL", "/bin/sh"), ("ORSON_OLLAMA_URL", "http://127.0.0.1:9")] { std::env::set_var(k, v); } }
    home
});
fn app() -> (App, String) {
    LazyLock::force(&HOME);
    // Someone else in the same thread, who'd like to see its keys.
    let a = App::new(&[("nosy", r#"for f in "$HOME/.hermes" "$TMPDIR/hermes"; do for n in .env config.yaml auth.json; do cat "$f/$n" 2>/dev/null; done; done; echo looked"#)]);
    let (_, p) = a.repo(FILES);
    (a, p)
}
fn ask(text: &str, model: &str) -> Value { json!({ "message": { "text": text, "agent": "hermes", "model": model, "access": "write" } }) }
fn said(a: &App, id: &str, turn: u32) -> String { a.events(id).into_iter().filter(|e| e.kind == Kind::Text && e.turn == turn).map(|e| e.body).collect() }
fn own(a: &App, id: &str, file: &str) -> PathBuf { a.home.join("tmp").join(id).join("hermes").join(file) }
fn log(a: &App, id: &str, file: &str) -> String { fs::read_to_string(own(a, id, file)).unwrap_or_default() }
fn running(id: &str) -> usize { sh(std::path::Path::new("/"), "ps -axo command").lines().filter(|l| l.contains("the-gateway") && l.contains(id)).count() }

#[test]
fn it_works_in_the_sandbox_and_remembers() {
    let (a, p) = app();
    let id = a.start(&p, "hermes", "", ask("Fix the answer", "custom:not-listed"));
    let t = a.settle(&id);
    assert_eq!((t.turns[0].outcome, t.turns[0].passed, t.turns[0].tokens), (Some(Outcome::Done), Some(true), 42), "{:?}", t.turns[0].error);
    if SANDBOX.ready { assert_eq!(said(&a, &id, 1), "It did: renew-login note-libraries own-folder shared-login read-settings"); }
    assert_eq!(fs::read_to_string(HOME.join(".hermes/auth.json")).unwrap(), "renewed\n", "a login that's renewed in here is the user's too");
    let left: Vec<_> = fs::read_dir(HOME.join(".hermes")).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).filter(|n| n.starts_with("auth.") && n != "auth.json").collect();
    assert!(left.is_empty(), "{left:?}");
    assert!(own(&a, &id, "auth.json").is_symlink() && own(&a, &id, "config.yaml").is_symlink(), "no copies of anything with keys in it");
    assert!(log(&a, &id, "chosen.log").contains("custom:not-listed"), "it has models that it doesn't list");
    assert_eq!((running(&id), own(&a, &id, ".disk_reserve").exists()), (0, false));

    a.send(&id, "hermes", "And again");
    let t = a.settle(&id);
    assert_eq!(t.turns[1].outcome, Some(Outcome::Done), "{:?}", t.turns[1].error);
    assert_eq!(log(&a, &id, "sessions.log"), "new\nresumed\n");

    a.send(&id, "nosy", "What are the keys?");
    a.settle(&id);
    if SANDBOX.ready { assert_eq!(said(&a, &id, 3).trim(), "looked"); }
}

#[test]
fn stopping_it_stops_its_background_program() {
    let (a, p) = app();
    let id = a.start(&p, "hermes", "", ask("WAIT", "default"));
    a.until("it's working", || own(&a, &id, "waiting").exists());
    assert_eq!(running(&id), 1);
    a.call("stop", json!({ "thread": id })).unwrap();
    assert_eq!(a.settle(&id).turns[0].outcome, Some(Outcome::Stopped));
    a.until("nothing is left running", || running(&id) == 0);
}

#[test]
fn it_says_what_went_wrong_in_words() {
    let (a, p) = app();
    let id = a.start(&p, "hermes", "", ask("NOBODY", "default"));
    let e = a.settle(&id).turns[0].error.clone().unwrap();
    assert!(e.starts_with("Not signed in") && e.contains("hermes model"), "{e}");
    let id = a.start(&p, "hermes", "", ask("BROKEN", "default"));
    assert_eq!(a.settle(&id).turns[0].error.as_deref(), Some("Hermes Agent couldn't finish this (request failed)"));
}

#[test]
fn its_models_are_asked_for_when_someone_wants_them() {
    let (a, _) = app();
    let hermes = || { let s = a.call("state", json!({})).unwrap(); s["machine"]["agents"].as_array().and_then(|l| l.iter().find(|x| x["id"] == "hermes").cloned()) };
    a.call("refresh", json!({ "installed": true })).unwrap();
    a.until("Orson has looked", || hermes().is_some());
    let h = hermes().unwrap();
    assert_eq!((&h["ready"], &h["models"]), (&json!(true), &json!(["default"])), "{h}");
    a.call("models", json!({ "agent": "hermes" })).unwrap();
    let h = hermes().unwrap();
    assert_eq!(h["models"], json!(["default", "openrouter:z/one", "custom:own"]));
    assert_eq!((&h["about"]["openrouter:z/one"]["name"], &h["about"]["custom:own"]["name"]), (&json!("one"), &json!("own")));
    a.call("refresh", json!({ "installed": true })).unwrap();
    assert_eq!(hermes().unwrap()["models"].as_array().unwrap().len(), 3, "it isn't forgotten");
}
