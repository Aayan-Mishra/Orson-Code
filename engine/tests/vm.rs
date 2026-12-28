//! Needs a running VM tool. Without one there is nothing to test, and these say so.
#![cfg(unix)]
mod common;
use common::*;
use orson::types::*;
use serde_json::json;
use std::sync::LazyLock;

static VM: LazyLock<VmInfo> = LazyLock::new(orson::vm::probe);
fn ready() -> bool { if !VM.ready { eprintln!("skipped: {}", VM.reason.as_deref().unwrap_or("no VM tool")); } VM.ready }
const FILES: &[(&str, &str)] = &[("answer.txt", "wrong\n"), ("package.json", "{\"name\":\"x\"}"), ("check.sh", "uname -s; grep -q right answer.txt || exit 1; [ \"$(uname -s)\" = Linux ]\n")];

#[test]
fn an_agent_can_wreck_a_vm_without_touching_its_own_files_or_yours() {
    if !ready() { return; }
    let a = App::new(&[("wrecker", r#"
        echo right > answer.txt
        orson-vm 'uname -s; test -e /Users && echo visible || echo hidden; cat answer.txt; rm -rf /work/*; ls /work | wc -l' > inside.txt 2>&1
        orson-vm 'echo oops >&2; exit 7' > failed.txt 2>&1; echo "code $?" >> failed.txt"#)]);
    let (path, p) = a.repo(FILES);
    let id = a.start(&p, "wrecker", "go", json!({ "check": { "cmd": "test -f answer.txt", "runIn": "host", "tries": 1 } }));
    let t = a.settle(&id);
    assert_eq!(t.turns[0].passed, Some(true), "{:?}", t.turns[0].error);
    let show = |f: &str| sh(&path, &format!("git show {}:{f}", t.commit.as_ref().unwrap())).lines().map(|l| l.trim().to_string())
        // Tests running at the same time may have taken every VM there is room for.
        .filter(|l| !l.starts_with("[orson-vm] Waiting")).collect::<Vec<_>>();
    assert_eq!(show("inside.txt"), ["Linux", "hidden", "right", "0"]);
    assert_eq!(show("failed.txt"), ["oops", "code 7"]);
    assert_eq!(show("answer.txt"), ["right"]);
    assert_eq!(a.events(&id).iter().filter(|e| e.kind == Kind::Vm).map(|e| e.ok).collect::<Vec<_>>(), [Some(true), Some(false)]);
}

#[test]
fn the_check_can_run_on_a_clean_linux_machine() {
    if !ready() { return; }
    let a = App::new(&[("solver", "echo right > answer.txt")]);
    let (_, p) = a.repo(FILES);
    let id = a.start(&p, "solver", "go", json!({ "check": { "cmd": "sh check.sh", "runIn": "vm", "tries": 1 } }));
    let t = a.settle(&id);
    assert_eq!(t.turns[0].passed, Some(true), "{:?}", a.events(&id));
    assert!(a.events(&id).iter().any(|e| e.kind == Kind::Check && e.body.contains("Linux")));
}

#[test]
fn stopping_a_thread_takes_its_vm_down_too() {
    if !ready() { return; }
    let a = App::new(&[("dawdler", "orson-vm 'echo started; sleep 120'")]);
    let (_, p) = a.repo(FILES);
    let id = a.start(&p, "dawdler", "go", json!({}));
    let copies = a.home.join("vm");
    a.until("a VM starts", || std::fs::read_dir(&copies).is_ok_and(|d| d.count() == 1));
    std::thread::sleep(std::time::Duration::from_secs(2));
    a.call("stop", json!({ "thread": id })).unwrap();
    assert_eq!(a.settle(&id).turns[0].outcome, Some(Outcome::Stopped));
    a.until("its copy of the files is deleted", || std::fs::read_dir(&copies).is_ok_and(|d| d.count() == 0));
}
