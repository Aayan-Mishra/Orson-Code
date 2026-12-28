//! Auto: Orson choosing who does what. No real agent is within reach here, so none can be chosen.
#![cfg(unix)]
mod common;
use common::*;
use orson::types::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::LazyLock;

const AGENTS: &[(&str, &str)] = &[
    ("loser", "echo never > answer.txt"),
    ("solver", "echo right > answer.txt; echo 'Fixed it.'"),
    ("talker", "echo 'Just an answer.'"),
    // Works until it's asked about its limit.
    ("limited", "case \"$1\" in *limit*) echo half > half.txt; echo 'Usage limit reached' >&2; exit 3;; esac; echo right > answer.txt"),
    ("scribe", "printf '%s' \"$1\" > prompt.txt; echo right > answer.txt"),
];
static COMPUTER: LazyLock<()> = LazyLock::new(|| {
    let home = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("auto-computer");
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(home.join("programs")).unwrap();
    let home = home.canonicalize().unwrap();
    for name in ["claude", "codex", "opencode", "agy", "grok", "devin", "hermes", "ollama", "docker", "podman", "container"] {
        let f = home.join("programs").join(name);
        std::fs::write(&f, "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::set_permissions(f, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", home.join("programs").display());
    // SAFETY: every test waits for this before doing anything else.
    unsafe { for (k, v) in [("HOME", home.to_str().unwrap()), ("PATH", &path), ("SHELL", "/bin/sh"), ("ORSON_OLLAMA_URL", "http://127.0.0.1:9")] { std::env::set_var(k, v); } }
});
fn app(names: &[&str]) -> App {
    LazyLock::force(&COMPUTER);
    let a = App::new(&AGENTS.iter().filter(|(n, _)| names.contains(n)).copied().collect::<Vec<_>>());
    a.engine.refresh();
    a
}
fn rules(a: &App, auto: &[(Task, &str)]) -> Result<Value, String> {
    let auto: BTreeMap<_, _> = auto.iter().map(|(t, who)| (*t, Member { agent: who.to_string(), model: "default".into() })).collect();
    a.call("changeSettings", json!({ "settings": Settings { auto, ..Settings::default() } }))
}
fn why(t: &Turn) -> (&str, Task, &str) { let a = t.auto.as_ref().expect("Auto chose this one"); (&t.agent, a.task, &a.why) }
fn pick(a: &App, project: &str, task: &str) -> Value { a.call("picks", json!({ "project": project })).unwrap().as_array().unwrap().iter().find(|p| p["task"] == task).unwrap().clone() }

#[test]
fn whoever_did_best_at_something_gets_it_and_keeps_the_thread() {
    let a = app(&["loser", "solver"]);
    let (_, p) = a.repo(FILES);
    assert_eq!(pick(&a, &p, "fix")["agent"], "loser", "without any results, the first one");
    for who in ["solver", "loser"] { a.settle(&a.start(&p, who, "Fix the wrong answer", json!({}))); }
    let id = a.start(&p, "auto", "Fix the bug in the answer", json!({}));
    let t = a.settle(&id);
    assert_eq!(why(&t.turns[0]), ("solver", Task::Fix, "passed 1 of 1 first try on bug fixes here"));
    assert_eq!((t.agent.as_str(), t.agent_name.as_str(), t.auto, t.turns[0].passed), ("solver", "solver", true, Some(true)));
    let said = pick(&a, &p, "fix");
    assert_eq!((&said["agent"], &said["why"], &said["rule"]), (&json!("solver"), &json!("passed 2 of 2 first try on bug fixes here"), &json!(false)));
    assert_eq!(pick(&a, &p, "tests")["why"], "passed 2 of 2 first try in this project");

    a.send(&id, "auto", "Why was it wrong?");
    assert_eq!(why(&a.settle(&id).turns[1]), ("solver", Task::Question, "carries on"));
    a.send(&id, "loser", "Try it yourself");
    let t = a.settle(&id);
    assert!(!t.auto && t.turns[2].auto.is_none(), "choosing someone turns Auto off");
}

#[test]
fn the_user_has_the_last_word() {
    let a = app(&["solver", "talker"]);
    let (_, p) = a.repo(FILES);
    a.settle(&a.start(&p, "solver", "Explain the answer", json!({})));
    rules(&a, &[(Task::Question, "talker"), (Task::Docs, "muse")]).unwrap();
    assert!(rules(&a, &[(Task::Fix, "nobody")]).is_err());
    let id = a.start(&p, "auto", "Why is the answer wrong?", json!({}));
    assert_eq!(why(&a.settle(&id).turns[0]), ("talker", Task::Question, "your choice for this"));
    a.send(&id, "auto", "Fix it then");
    assert_eq!(a.settle(&id).turns[1].agent, "talker", "whoever has the thread keeps it, if there's no rule");
    assert_eq!(pick(&a, &p, "question")["rule"], true);
    assert_eq!((pick(&a, &p, "docs")["agent"].as_str(), pick(&a, &p, "docs")["rule"].as_bool()), (Some("solver"), Some(false)), "someone who isn't ready can't be given anything");
}

#[test]
fn someone_else_takes_over_when_an_agent_cant_go_on() {
    let a = app(&["limited", "scribe"]);
    let (_, p) = a.repo(FILES);
    a.settle(&a.start(&p, "limited", "Fix the answer", json!({})));
    let id = a.start(&p, "auto", "Fix the limit bug", json!({}));
    let t = a.settle(&id);
    assert_eq!((t.turns.len(), t.turns[0].outcome, t.turns[0].passed), (1, Some(Outcome::Done), Some(true)));
    assert_eq!(why(&t.turns[0]), ("scribe", Task::Fix, "took over from limited"));
    assert!(a.events(&id).iter().any(|e| e.kind == Kind::Note && e.body.contains("limited couldn't go on: Usage limit reached") && e.body.contains("scribe is taking over")));
    let prompt = std::fs::read_to_string(a.worktree(&id).join("prompt.txt")).unwrap();
    for part in ["Fix the limit bug", "limited started on this but couldn't go on", "You are in your own copy"] { assert!(prompt.contains(part), "missing {part:?} in:\n{prompt}"); }
    assert!(a.worktree(&id).join("half.txt").exists(), "what was done so far stays");
    assert_eq!(pick(&a, &p, "fix")["agent"], "scribe", "it's left alone for a while");

    // With an agent the user chose, that's for the user to decide.
    let t = a.settle(&a.start(&p, "limited", "Fix the limit bug", json!({})));
    assert_eq!((t.turns[0].agent.as_str(), t.turns[0].outcome), ("limited", Some(Outcome::Error)));
}

#[test]
fn a_failure_brings_in_someone_else_if_there_is_anyone() {
    let a = app(&["loser", "solver"]);
    let (_, p) = a.repo(FILES);
    let id = a.start(&p, "loser", "Fix the answer", json!({}));
    a.settle(&id);
    a.send(&id, "auto", "Still broken");
    assert_eq!(why(&a.settle(&id).turns[1]), ("solver", Task::Fix, "loser didn’t get there"));

    let a = app(&["loser"]);
    let (_, p) = a.repo(FILES);
    let id = a.start(&p, "auto", "Fix the answer", json!({}));
    assert_eq!(why(&a.settle(&id).turns[0]), ("loser", Task::Fix, "the only agent that’s ready"));
    a.send(&id, "auto", "Try again");
    assert_eq!(a.settle(&id).turns[1].agent, "loser");
}

#[test]
fn auto_needs_somebody_and_works_alone() {
    let a = app(&[]);
    let (_, p) = a.repo(FILES);
    let t = a.settle(&a.start(&p, "auto", "Fix the answer", json!({})));
    assert!(t.turns[0].error.as_ref().unwrap().contains("No agent is ready"), "{:?}", t.turns[0].error);
    assert_eq!(t.agent_name, "Auto");
    let team = json!({ "project": p, "place": "worktree", "message": { "text": "x", "agent": "auto", "model": "default", "access": "write", "team": [{ "agent": "claude", "model": "default" }] } });
    assert!(a.call("newThread", team).unwrap_err().contains("choose who leads"));
}
