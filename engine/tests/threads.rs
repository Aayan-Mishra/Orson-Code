#![cfg(unix)]
mod common;
use common::*;
use orson::types::*;
use serde_json::json;

const AGENTS: &[(&str, &str)] = &[
    ("solver", "echo right > answer.txt; echo 'Fixed the answer.'"),
    // Only succeeds once it has been told what the check printed.
    ("learner", "case \"$1\" in *'expected right'*) echo right > answer.txt;; *) echo close > answer.txt;; esac"),
    ("loser", "echo never > answer.txt"),
    ("talker", "echo 'Just an answer.'"),
    ("crasher", "echo boom >&2; exit 3"),
    ("cheater", "echo right > answer.txt; echo one > tests/a.test.js"),
    ("sleeper", "sleep 300 & echo $! > pid.txt; echo right > answer.txt; wait"),
    ("scribe", "printf '%s' \"$1\" > prompt.txt; echo 'Wrote it down.'"),
    ("adder", "mkdir -p new/deep; echo hi > new/deep/file.txt; rm check.sh; echo second > answer.txt"),
    ("slow", "sleep 1; echo right > answer.txt"),
];
fn no_check() -> serde_json::Value { json!({ "check": { "cmd": "", "runIn": "host", "tries": 1 } }) }

#[test]
fn a_failed_check_goes_back_to_the_agent() {
    let a = App::new(AGENTS);
    let (_, p) = a.repo(FILES);
    let ids = ["solver", "learner", "loser", "talker", "crasher"].map(|x| a.start(&p, x, "Make it work", json!({})));
    let [solver, learner, loser, talker, crasher] = ids.map(|id| a.settle(&id).turns.remove(0));
    assert_eq!((solver.passed, solver.attempts), (Some(true), 1));
    assert_eq!((learner.passed, learner.attempts), (Some(true), 2));
    assert_eq!((loser.passed, loser.attempts), (Some(false), 2));
    assert_eq!((talker.passed, talker.outcome), (None, Some(Outcome::Done)), "a plain answer isn't checked");
    assert_eq!(crasher.outcome, Some(Outcome::Error));
    assert!(crasher.error.unwrap().contains("boom"));
    assert_eq!(solver.files, [FileStat { path: "answer.txt".into(), status: "M".into(), added: 1, removed: 1 }]);
    let table = a.call("standings", json!({ "project": p })).unwrap();
    let row = |id: &str| table.as_array().unwrap().iter().find(|s| s["agent"] == id).unwrap().clone();
    assert_eq!((row("learner")["passed"].as_i64(), row("learner")["firstTry"].as_i64()), (Some(1), Some(0)));
    assert_eq!(row("loser")["passed"], 0);
}

#[test]
fn another_agent_can_take_over_and_knows_what_was_said() {
    let a = App::new(AGENTS);
    let (_, p) = a.repo(FILES);
    let id = a.start(&p, "solver", "Make it work", no_check());
    a.settle(&id);
    a.send(&id, "scribe", "Now explain it");
    let t = a.settle(&id);
    assert_eq!((t.agent.as_str(), t.turns.len()), ("scribe", 2));
    let prompt = std::fs::read_to_string(a.worktree(&id).join("prompt.txt")).unwrap();
    for part in ["User: Make it work", "solver: Fixed the answer.", "(changed answer.txt)", "Now explain it"] { assert!(prompt.contains(part), "missing {part:?} in:\n{prompt}"); }
    assert_eq!(t.turns[1].files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["prompt.txt"], "a turn only counts its own changes");
    assert_eq!(t.files.len(), 2);
}

#[test]
fn messages_sent_while_busy_wait_their_turn() {
    let a = App::new(AGENTS);
    let (_, p) = a.repo(FILES);
    let id = a.start(&p, "slow", "first", no_check());
    for m in ["second", "dropped", "third"] { a.send(&id, "talker", m); }
    a.until("the first one starts", || a.thread(&id).turns.len() == 1);
    // As if the queue was last looked at before that, when everything was one place further back.
    a.call("unqueue", json!({ "thread": id, "index": 2, "text": "dropped" })).unwrap();
    assert!(a.call("unqueue", json!({ "thread": id, "index": 0, "text": "first" })).unwrap_err().contains("already started"));
    assert_eq!(a.settle(&id).turns.iter().map(|t| t.prompt.clone()).collect::<Vec<_>>(), ["first", "second", "third"]);
}

#[test]
fn stopping_ends_everything_it_started_and_hands_back_the_queue() {
    let a = App::new(AGENTS);
    let (_, p) = a.repo(FILES);
    let id = a.start(&p, "sleeper", "go", no_check());
    let pid_file = a.worktree(&id).join("pid.txt");
    a.until("the agent starts", || std::fs::read_to_string(&pid_file).is_ok_and(|s| s.ends_with('\n')));
    let pid: i32 = std::fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();
    a.send(&id, "talker", "later");
    assert_eq!(a.call("stop", json!({ "thread": id })).unwrap()[0]["text"], "later");
    let t = a.settle(&id);
    assert_eq!((t.turns.len(), t.turns[0].outcome), (1, Some(Outcome::Stopped)));
    assert!(t.files.iter().any(|f| f.path == "answer.txt"), "work so far is kept");
    // Inside a Linux sandbox the number means nothing out here, so only check it on macOS.
    if cfg!(target_os = "macos") { a.until("the background process dies", || unsafe { libc::kill(pid, 0) } != 0); }
    a.send(&id, "solver", "carry on");
    assert_eq!(a.settle(&id).turns[1].outcome, Some(Outcome::Done));
}

#[test]
fn undo_puts_the_files_back_but_never_loses_your_edits() {
    let a = App::new(AGENTS);
    let (_, p) = a.repo(FILES);
    let id = a.start(&p, "solver", "one", no_check());
    a.settle(&id);
    a.send(&id, "adder", "two");
    a.settle(&id);
    let dir = a.worktree(&id);
    assert!(dir.join("new/deep/file.txt").exists() && !dir.join("check.sh").exists());

    std::fs::write(dir.join("mine.txt"), "typed by hand").unwrap();
    assert!(a.call("undo", json!({ "thread": id, "turn": 2 })).unwrap_err().contains("would lose them"));
    assert!(dir.join("new/deep/file.txt").exists(), "a refused undo changes nothing");
    std::fs::remove_file(dir.join("mine.txt")).unwrap();

    a.call("undo", json!({ "thread": id, "turn": 2 })).unwrap();
    assert!(!dir.join("new").exists() && dir.join("check.sh").exists());
    assert_eq!(std::fs::read_to_string(dir.join("answer.txt")).unwrap(), "right\n");
    let t = a.thread(&id);
    assert_eq!((t.turns[1].undone, t.files.len()), (true, 1));

    a.send(&id, "scribe", "three");
    a.settle(&id);
    let prompt = std::fs::read_to_string(dir.join("prompt.txt")).unwrap();
    assert!(prompt.contains("User: one") && !prompt.contains("User: two"), "{prompt}");
}

#[test]
fn a_thread_can_work_in_your_own_folder() {
    let a = App::new(AGENTS);
    let (path, p) = a.repo(FILES);
    std::fs::write(path.join("notes.txt"), "not committed yet\n").unwrap();
    let id = a.start(&p, "solver", "go", json!({ "place": "here" }));
    let t = a.settle(&id);
    assert_eq!(std::fs::read_to_string(path.join("answer.txt")).unwrap(), "right\n");
    assert_eq!(t.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["answer.txt"], "your own edits aren't the agent's");
    assert_eq!(sh(&path, "git diff --cached --name-only"), "", "nothing gets staged");
    a.call("commit", json!({ "thread": id, "message": "Fix it", "branch": "" })).unwrap();
    assert_eq!(sh(&path, "git show --name-only --format=%s"), "Fix it\n\nanswer.txt");
    assert_eq!(sh(&path, "git status --porcelain"), "?? notes.txt");
    a.call("undo", json!({ "thread": id, "turn": 1 })).unwrap();
    assert_eq!(std::fs::read_to_string(path.join("answer.txt")).unwrap(), "wrong\n");
    a.call("delete", json!({ "thread": id })).unwrap();
    assert!(path.join("notes.txt").exists(), "deleting the thread leaves your folder alone");
}

#[test]
fn work_gets_out_by_applying_or_by_branch() {
    let a = App::new(AGENTS);
    let (path, p) = a.repo(FILES);
    let id = a.start(&p, "solver", "go", no_check());
    a.settle(&id);
    assert_eq!(sh(&path, "git status --porcelain"), "", "threads don't touch your folder");
    a.call("apply", json!({ "thread": id })).unwrap();
    assert_eq!(sh(&path, "git diff --cached --name-only"), "answer.txt");
    // Applying again only brings over what's new.
    a.send(&id, "scribe", "more");
    a.settle(&id);
    a.call("apply", json!({ "thread": id })).unwrap();
    assert_eq!(sh(&path, "git diff --cached --name-only"), "answer.txt\nprompt.txt");
    assert!(a.call("apply", json!({ "thread": id })).unwrap_err().contains("already has"));

    let head = sh(&path, "git rev-parse HEAD");
    assert!(a.call("commit", json!({ "thread": id, "message": "x", "branch": "--force" })).unwrap_err().contains("valid branch"));
    assert!(a.call("commit", json!({ "thread": id, "message": "x", "branch": "main" })).unwrap_err().contains("already a branch"));
    a.call("commit", json!({ "thread": id, "message": "First", "branch": "orson/fix" })).unwrap();
    assert!(a.call("commit", json!({ "thread": id, "message": "Again", "branch": "" })).unwrap_err().contains("nothing new"));
    a.send(&id, "cheater", "again");
    a.settle(&id);
    a.call("commit", json!({ "thread": id, "message": "Second", "branch": "" })).unwrap();
    assert_eq!(sh(&path, "git log --format='%s %an' main..orson/fix"), "Second Test\nFirst Test");
    assert_eq!(sh(&path, "git rev-parse HEAD"), head);

    let remote = a.folder();
    sh(&remote, "git init -q --bare .");
    sh(&path, &format!("git remote add origin '{}'", remote.display()));
    // Pushing to a server is in traps.rs, which has a stand-in for one.
    assert!(a.call("push", json!({ "thread": id })).unwrap_err().contains("only pushes to a server"));
}

#[test]
fn applying_never_overwrites_your_edits() {
    let a = App::new(AGENTS);
    let (path, p) = a.repo(FILES);
    let id = a.start(&p, "solver", "go", no_check());
    a.settle(&id);
    std::fs::write(path.join("answer.txt"), "mine\n").unwrap();
    assert!(a.call("apply", json!({ "thread": id })).unwrap_err().contains("Nothing was changed"));
    assert_eq!(std::fs::read_to_string(path.join("answer.txt")).unwrap(), "mine\n");
}

#[test]
fn edited_tests_are_flagged_and_deleting_leaves_nothing_behind() {
    let a = App::new(AGENTS);
    let (path, p) = a.repo(FILES);
    let id = a.start(&p, "cheater", "Make it work", json!({}));
    let t = a.settle(&id);
    assert_eq!((t.turns[0].passed, t.flags), (Some(true), vec!["Edited 1 existing test file".to_string()]));
    a.call("delete", json!({ "thread": id })).unwrap();
    assert_eq!(sh(&path, "git for-each-ref refs/orson"), "", "no refs left behind");
    assert_eq!(sh(&path, "git worktree list | wc -l").trim(), "1");
}

#[test]
fn threads_survive_a_restart_and_only_one_orson_opens_them() {
    let mut a = App::new(AGENTS);
    let (_, p) = a.repo(FILES);
    let id = a.start(&p, "solver", "Make it work", no_check());
    a.settle(&id);
    let open = |home: std::path::PathBuf| orson::Engine::start(home, "helper".into(), std::sync::Arc::new(|_| {}));
    assert!(open(a.home.clone()).err().unwrap().contains("already open"));
    a.engine = open(a.folder()).unwrap();
    let again = open(a.home.clone()).unwrap();
    let state = again.call(serde_json::from_value(json!({ "method": "state", "args": {} })).unwrap()).unwrap();
    assert_eq!(state["threads"][0]["turns"][0]["prompt"], "Make it work");
}

#[test]
fn background_services_an_agent_starts_dont_outlive_it() {
    // Job control gives the background job a process group of its own, as a service would have.
    let a = App::new(&[("starter", "sh -c 'set -m; sleep 300 & echo $! > pid.txt' >/dev/null 2>&1; echo started")]);
    let (_, p) = a.repo(FILES);
    let id = a.start(&p, "starter", "go", no_check());
    a.settle(&id);
    let pid: i32 = std::fs::read_to_string(a.worktree(&id).join("pid.txt")).unwrap().trim().parse().unwrap();
    // On Linux the number only means something inside the sandbox.
    if cfg!(target_os = "macos") { a.until("the service is gone", || !orson::os::alive(pid)); }
}

#[test]
fn odd_names_and_old_encodings_arrive_intact() {
    let a = App::new(&[("writer", "printf 'caf\\351 two\\n' > old.txt; mkdir -p 'app/[id]'; echo page > 'app/[id]/page.tsx'; echo hey > 'naïve file.txt'; echo ok")]);
    let (path, p) = a.repo(&[("old.txt", "one\n"), ("app/i/page.tsx", "other\n")]);
    let id = a.start(&p, "writer", "go", no_check());
    assert_eq!(a.settle(&id).files.len(), 3);
    a.call("apply", json!({ "thread": id })).unwrap();
    assert_eq!(std::fs::read(path.join("old.txt")).unwrap(), b"caf\xe9 two\n");
    assert_eq!(std::fs::read_to_string(path.join("naïve file.txt")).unwrap(), "hey\n");

    // In the user's folder, only what the thread touched gets committed.
    sh(&path, "git commit -qam applied");
    let id = a.start(&p, "writer", "go", json!({ "place": "here", "check": { "cmd": "", "runIn": "host", "tries": 1 } }));
    a.settle(&id);
    std::fs::write(path.join("app/[id]/page.tsx"), "mine\n").unwrap();
    sh(&path, "git add -A && git commit -qm all && echo later > app/i/page.tsx && echo new > 'app/[id]/page.tsx'");
}

#[test]
fn plain_output_stays_one_reply() {
    let a = App::new(&[("plain", "printf '\\nLook:\\n\\n```js\\nlet a = 1\\n\\n  a++\\n```\\n\\033[1mDone\\033[0m\\n'")]);
    let (_, p) = a.repo(FILES);
    let id = a.start(&p, "plain", "one", no_check());
    a.settle(&id);
    let said: Vec<_> = a.events(&id).into_iter().filter(|e| e.kind == Kind::Text).map(|e| e.body).collect();
    assert_eq!(said, ["Look:\n\n```js\nlet a = 1\n\n  a++\n```\nDone"]);
    assert!(a.pushed.lock().unwrap().iter().any(|p| matches!(p, Push::Delta { text, .. } if text == "Look:\n")), "it shows while it's still working");
}

#[test]
fn a_removed_agent_gives_an_error_instead_of_silence() {
    let a = App::new(&[("slow", "sleep 1; echo done"), ("gone", "echo hi")]);
    let (_, p) = a.repo(FILES);
    let id = a.start(&p, "slow", "one", no_check());
    a.send(&id, "gone", "two");
    std::fs::write(a.home.join("agents.json"), "[]").unwrap();
    let t = a.settle(&id);
    assert_eq!((t.turns[1].prompt.as_str(), t.turns[1].outcome), ("two", Some(Outcome::Error)));
    assert!(t.turns[1].error.as_ref().unwrap().contains("no agent called gone"));
}

#[test]
fn a_new_folder_can_become_a_project() {
    let a = App::new(AGENTS);
    let dir = a.folder();
    std::fs::write(dir.join("index.html"), "hi").unwrap();
    assert_eq!(a.call("addProject", json!({ "path": dir })).unwrap_err(), "not-git");
    // Machines used for tests may not have told git a name.
    if std::process::Command::new("git").args(["config", "user.email"]).output().unwrap().status.success() {
        a.call("addProject", json!({ "path": dir, "init": true })).unwrap();
        assert_eq!(sh(&dir, "git log --format=%s"), "Start");
    }
}

#[test]
fn terminals_work() {
    let a = App::new(AGENTS);
    let (path, p) = a.repo(FILES);
    a.call("termOpen", json!({ "id": "x:1", "project": p, "cols": 80, "rows": 24 })).unwrap();
    a.call("termWrite", json!({ "id": "x:1", "data": "pwd; echo caf\\\\303\\\\251 | xargs -0 printf; exit\n" })).unwrap();
    let text = || a.pushed.lock().unwrap().iter().filter_map(|p| if let Push::Term { data, .. } = p { Some(data.clone()) } else { None }).collect::<String>();
    a.until("the terminal closes", || a.pushed.lock().unwrap().iter().any(|p| matches!(p, Push::TermClosed { .. })));
    assert!(text().contains(&path.file_name().unwrap().to_string_lossy().into_owned()), "{}", text());
}
