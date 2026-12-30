//! The user's choices: how many agents at once, what to be told about, and a project's own check.
#![cfg(unix)]
mod common;
use common::*;
use orson::types::*;
use serde_json::{Value, json};
use std::time::Duration;

const AGENTS: &[(&str, &str)] = &[
    ("solver", "echo right > answer.txt"),
    ("loser", "echo never > answer.txt"),
    ("talker", "echo 'Just an answer.'"),
    ("crasher", "echo boom >&2; exit 3"),
    ("slow", "sleep 0.4; echo hi"),
    ("waiter", "touch here; while [ ! -e go ]; do sleep 0.05; done; echo done"),
];
fn settings(a: &App) -> Settings { serde_json::from_value(a.call("state", json!({})).unwrap()["settings"].clone()).unwrap() }
fn change(a: &App, f: impl FnOnce(&mut Settings)) -> Result<Value, String> { let mut s = settings(a); f(&mut s); a.call("changeSettings", json!({ "settings": s })) }
fn work(t: &Thread) -> (i64, i64) { let s = t.turns[0].segments.iter().find(|s| s.phase == Phase::Work).unwrap(); (s.start, s.end.unwrap()) }

#[test]
fn choices_are_checked_and_kept() {
    let a = App::new(AGENTS);
    assert_eq!(settings(&a), Settings::default());
    let room = a.call("state", json!({})).unwrap()["room"].clone();
    assert!(room["suits"].as_u64().unwrap() >= 2 && room["most"].as_u64() >= room["suits"].as_u64(), "{room}");
    change(&a, |s| { s.theme = Theme::Dark; s.at_once = Some(99); s.agent = Some(Member { agent: "solver".into(), model: "default".into() }); }).unwrap();
    assert_eq!(settings(&a).at_once, Some(8), "as many as there can be");
    assert!(change(&a, |s| s.agent = Some(Member { agent: "nobody".into(), model: "x".into() })).is_err());
    assert_eq!(settings(&a).agent.unwrap().agent, "solver", "a refused change changes nothing");
    assert_eq!(a.pushed.lock().unwrap().iter().filter(|p| matches!(p, Push::Settings { .. })).count(), 1);

    // What a new Orson would find on disk.
    let home = a.folder();
    for f in ["orson.db", "orson.db-wal", "orson.db-shm", "agents.json"] { let _ = std::fs::copy(a.home.join(f), home.join(f)); }
    let again = orson::Engine::start(home, "helper".into(), std::sync::Arc::new(|_| {})).unwrap();
    let s = again.call(serde_json::from_value(json!({ "method": "state", "args": {} })).unwrap()).unwrap()["settings"].clone();
    assert_eq!(serde_json::from_value::<Settings>(s).unwrap(), settings(&a));
}

#[test]
fn with_room_for_one_agent_threads_go_first_come_first_served() {
    let a = App::new(AGENTS);
    change(&a, |s| s.at_once = Some(1)).unwrap();
    let (_, p) = a.repo(FILES);
    let first = a.start(&p, "waiter", "go", json!({}));
    a.until("the first one is at work", || a.worktree(&first).join("here").exists());
    let rest: Vec<String> = (0..4).map(|_| { let id = a.start(&p, "slow", "go", json!({})); std::thread::sleep(Duration::from_millis(60)); id }).collect();
    std::thread::sleep(Duration::from_millis(500));
    assert!(rest.iter().all(|id| a.thread(id).status == Status::Queued), "nobody else gets in");
    std::fs::write(a.worktree(&first).join("go"), "").unwrap();
    let mut before = work(&a.settle(&first)).1;
    for id in &rest { let (start, end) = work(&a.settle(id)); assert!(start >= before, "in the order they came, one at a time"); before = end; }
}

#[test]
fn a_new_limit_counts_right_away_but_stops_nobody() {
    let a = App::new(AGENTS);
    change(&a, |s| s.at_once = Some(1)).unwrap();
    let (_, p) = a.repo(FILES);
    let start = || a.start(&p, "waiter", "go", json!({}));
    let at_work = |id: &str| a.worktree(id).join("here").exists();
    let ids = [start(), start(), start()];
    a.until("one starts", || ids.iter().any(|i| at_work(i)));
    change(&a, |s| s.at_once = Some(3)).unwrap();
    a.until("the others get in too", || ids.iter().all(|i| at_work(i)));
    change(&a, |s| s.at_once = Some(1)).unwrap();
    let last = start();
    std::fs::write(a.worktree(&ids[0]).join("go"), "").unwrap();
    assert_eq!(a.settle(&ids[0]).turns[0].outcome, Some(Outcome::Done));
    std::thread::sleep(Duration::from_millis(400));
    assert!(!at_work(&last), "two are still at it");
    // Giving up a place in line lets the next one through.
    a.call("stop", json!({ "thread": last })).unwrap();
    let next = start();
    for i in &ids[1..] { std::fs::write(a.worktree(i).join("go"), "").unwrap(); }
    a.until("it's the next one's turn", || at_work(&next));
    std::fs::write(a.worktree(&next).join("go"), "").unwrap();
    assert_eq!(a.settle(&next).turns[0].outcome, Some(Outcome::Done));
}

#[test]
fn you_hear_how_it_ended_unless_youre_looking() {
    let a = App::new(AGENTS);
    let (_, p) = a.repo(FILES);
    let run = |agent: &str| { let id = a.start(&p, agent, "Make it work", json!({})); a.settle(&id); id };
    // It's told after the thread is free again.
    let told = |id: &str| { a.until("the user hears", || a.notices().iter().any(|n| n.0 == id)); let all: Vec<_> = a.notices().into_iter().filter(|n| n.0 == id).collect(); assert_eq!(all.len(), 1); (all[0].1, all[0].2.clone()) };
    assert_eq!(told(&run("solver")), (News::Done, "solver changed 1 file. Tests pass.".into()));
    assert_eq!(told(&run("talker")), (News::Done, "talker answered.".into()));
    assert_eq!(told(&run("loser")), (News::Failing, "Tests still fail after 2 tries.".into()));
    assert_eq!(told(&run("crasher")), (News::Error, "crasher couldn't go on: boom".into()));

    // Several messages in a row are one thing to hear about.
    let id = a.start(&p, "slow", "one", json!({}));
    a.send(&id, "slow", "two");
    a.settle(&id);
    told(&id);

    let quiet = |id: &str| { std::thread::sleep(Duration::from_millis(200)); assert!(a.notices().iter().all(|n| n.0 != id), "{:?}", a.notices()); };
    let id = a.start(&p, "waiter", "go", json!({}));
    a.until("it's at work", || a.worktree(&id).join("here").exists());
    a.call("stop", json!({ "thread": id })).unwrap();
    a.settle(&id);
    quiet(&id);

    let id = a.start(&p, "waiter", "go", json!({}));
    a.call("watching", json!({ "thread": id })).unwrap();
    a.until("it's at work", || a.worktree(&id).join("here").exists());
    std::fs::write(a.worktree(&id).join("go"), "").unwrap();
    a.settle(&id);
    quiet(&id);
    a.call("watching", json!({ "thread": null })).unwrap();

    change(&a, |s| s.tell_done = false).unwrap();
    quiet(&run("solver"));
    told(&run("loser"));
    change(&a, |s| (s.tell_done, s.tell_stuck) = (true, false)).unwrap();
    quiet(&run("crasher"));
    told(&run("solver"));
}

#[test]
fn threads_use_their_projects_check_unless_told_otherwise() {
    let a = App::new(AGENTS);
    let (_, p) = a.repo(FILES);
    let project = |id: &str| -> Value { a.call("state", json!({})).unwrap()["projects"].as_array().unwrap().iter().find(|p| p["id"] == id).unwrap().clone() };
    let mut mine = project(&p);
    assert_eq!((&mine["checkIn"], &mine["tries"]), (&Value::Null, &json!(3)));
    (mine["checkCmd"], mine["checkIn"], mine["tries"]) = (json!("sh check.sh"), json!("host"), json!(1));
    a.call("editProject", json!({ "project": mine })).unwrap();
    let new = |agent: &str| a.call("newThread", json!({ "project": p, "message": { "text": "go", "agent": agent, "model": "default", "access": "write" }, "place": "worktree" })).unwrap()["id"].as_str().unwrap().to_string();
    let t = a.settle(&new("loser"));
    assert_eq!((t.check.cmd.as_str(), t.check.run_in, t.turns[0].passed, t.turns[0].attempts), ("sh check.sh", RunIn::Host, Some(false), 1));
}

/// Something that hands out the same text to whoever asks, and counts them.
fn hand_out(text: &str) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use std::io::{Read, Write};
    let (server, asked, text) = (std::net::TcpListener::bind("127.0.0.1:0").unwrap(), std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)), text.to_string());
    let (at, n) = (format!("http://{}/latest.txt", server.local_addr().unwrap()), asked.clone());
    std::thread::spawn(move || for mut s in server.incoming().flatten() {
        let _ = s.read(&mut [0; 4096]);
        n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let _ = write!(s, "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}", text.len());
    });
    (at, asked)
}
#[test]
fn a_newer_version_is_mentioned_unless_the_user_would_rather_not_know() {
    let count = |n: &std::sync::atomic::AtomicUsize| n.load(std::sync::atomic::Ordering::SeqCst);
    let newer = |a: &App| a.call("state", json!({})).unwrap()["newer"].clone();
    let a = App::new(AGENTS);
    assert_eq!(newer(&a), Value::Null, "nobody looks until told where");
    let (at, asked) = hand_out("version=99.1.0\nmacos-arm64=a.tar.gz 1 ff\n");
    a.engine.look_for_newer(&at);
    a.until("it's found", || newer(&a) == "99.1.0");
    a.until("the interface hears it", || a.pushed.lock().unwrap().iter().any(|p| matches!(p, Push::Newer { version: Some(v) } if v == "99.1.0")));
    assert_eq!(count(&asked), 1);
    // Other changes don't make it look again.
    change(&a, |s| s.wrap = false).unwrap();
    change(&a, |s| s.tell_new = false).unwrap();
    assert_eq!(newer(&a), Value::Null, "they don't want to hear about it");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(count(&asked), 1, "and then it doesn't look either");
    change(&a, |s| s.tell_new = true).unwrap();
    a.until("it looks right away", || newer(&a) == "99.1.0");
    assert_eq!(count(&asked), 2);

    // The one that's out is this one, or whatever is at that address isn't a list at all.
    for text in [format!("version={}\n", orson::link::VERSION), "<html>Sign in to the airport's Wi-Fi. 99.9.9</html>".into()] {
        let a = App::new(AGENTS);
        let (at, asked) = hand_out(&text);
        a.engine.look_for_newer(&at);
        a.until("it has looked", || count(&asked) == 1);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(newer(&a), Value::Null, "{text}");
    }
}
