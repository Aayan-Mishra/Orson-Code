//! Agents working together. The scripts stand in for agents: they read what Orson tells them and act on it.
#![cfg(unix)]
mod common;
use common::*;
use orson::types::*;
use serde_json::{Value, json};

const FILES: &[(&str, &str)] = &[("app.txt", "one\ntwo\nthree\nfour\nfive\n"), ("check.sh", "test -f api.txt && test -f page.txt && ! grep -q bug api.txt || { echo \"doesn't fit\"; exit 1; }\n")];
const PLANNING: &str = "*'decide who does what'*|*\"couldn't use your plan\"*)";
const WRAPPING: &str = "*'Every part is finished'*)";

fn plan(parts: &[(&str, &str, &str, &[u32])]) -> String {
    let parts: Vec<Value> = parts.iter().map(|(job, agent, brief, needs)| json!({ "job": job, "agent": agent, "brief": brief, "needs": needs })).collect();
    format!("echo 'Splitting it up.'; echo '```json'; echo '{}'; echo '```'", json!({ "parts": parts }))
}
/// A lead that hands out `plan`, does `own` when it gets a part, and `end` when everyone is finished.
fn lead(plan: &str, own: &str, end: &str) -> String { format!("case \"$1\" in {PLANNING} {plan};; {WRAPPING} {end};; {own} esac") }
fn go(a: &App, p: &str, team: &[&str], more: Value) -> String {
    let team: Vec<Value> = team.iter().map(|t| json!({ "agent": t, "model": "default" })).collect();
    let mut args = json!({ "message": { "text": "Build it", "agent": "lead", "model": "default", "access": "write", "team": team }, "check": { "cmd": "", "runIn": "host", "tries": 1 } });
    for (k, v) in more.as_object().unwrap() { args[k] = v.clone(); }
    a.start(p, "lead", "", args)
}
fn part(a: &App, t: &Thread, k: usize) -> Thread { a.thread(&t.turns[0].parts[k].id) }
fn states(t: &Thread) -> Vec<PartState> { t.turns[0].parts.iter().map(|p| p.state).collect() }
fn paths(f: &[FileStat]) -> Vec<&str> { let mut v: Vec<_> = f.iter().map(|f| f.path.as_str()).collect(); v.sort(); v }
fn read(a: &App, t: &Thread, f: &str) -> String { std::fs::read_to_string(a.worktree(&t.id).join(f)).unwrap_or_default() }

#[test]
fn parts_run_side_by_side_and_wait_for_what_they_need() {
    let lead = lead(&plan(&[("API", "lead", "MAKE-API", &[]), ("Page", "helper", "MAKE-PAGE", &[]), ("Tests", "tester", "MAKE-TESTS", &[1, 2])]), "*MAKE-API*) sleep 1; echo api > api.txt; echo 'Made the API.';;", "printf '%s' \"$1\" > said.txt; echo 'All done.'");
    let a = App::new(&[("lead", &lead), ("helper", "sleep 1; echo page > page.txt; echo 'Made the page.'"), ("tester", "cat api.txt page.txt > tests.txt; printf '%s' \"$1\" > brief.txt; echo Tested.")]);
    let (path, p) = a.repo(FILES);
    let id = go(&a, &p, &["helper", "tester"], json!({ "check": { "cmd": "sh check.sh", "runIn": "host", "tries": 1 } }));
    let t = a.settle(&id);
    let x = &t.turns[0];
    assert_eq!((x.outcome, x.passed, &x.error), (Some(Outcome::Done), Some(true), &None));
    assert_eq!(states(&t), [PartState::Joined; 3]);
    assert_eq!(read(&a, &t, "tests.txt"), "api\npage\n", "the last part had both of the others' work");
    let work = |k: usize| { let t = part(&a, &t, k); let s = t.turns[0].segments.iter().find(|s| s.phase == Phase::Work).unwrap().clone(); (s.start, s.end.unwrap()) };
    let (api, page, tests) = (work(0), work(1), work(2));
    assert!(api.0 < page.1 && page.0 < api.1, "the first two overlap: {api:?} {page:?}");
    assert!(tests.0 >= api.1.max(page.1), "the last one waits");

    let brief = read(&a, &t, "brief.txt");
    for s in ["MAKE-TESTS", "The user asked: Build it", "1. API (lead): in your copy", "3. Tests (tester): yours", "orson-team tell"] { assert!(brief.contains(s), "missing {s:?} in:\n{brief}"); }
    let said = read(&a, &t, "said.txt");
    for s in ["1. API (lead): in", "Made the page.", "Build it"] { assert!(said.contains(s), "missing {s:?} in:\n{said}"); }
    assert_eq!(paths(&t.files), ["api.txt", "brief.txt", "page.txt", "said.txt", "tests.txt"]);
    assert_eq!(paths(&part(&a, &t, 1).files), ["page.txt"], "each part shows only its own work");
    let diff = a.call("diff", json!({ "thread": x.parts[1].id, "turn": null })).unwrap();
    assert!(diff.as_str().unwrap().contains("+page") && !diff.as_str().unwrap().contains("+api"));

    let events = a.events(&id);
    assert_eq!(events.iter().filter(|e| e.kind == Kind::Text).map(|e| e.body.as_str()).collect::<Vec<_>>(), ["Splitting it up.", "All done."], "the plan itself isn't shown");
    assert_eq!(events.iter().filter(|e| e.kind == Kind::Join).count(), 3);
    assert_eq!(sh(&path, "git status --porcelain"), "", "your folder isn't touched");
    assert!(!a.worktree(&x.parts[0].id).exists(), "finished parts don't take up space");

    // It comes out like any other thread's work, and leaves nothing behind.
    a.call("apply", json!({ "thread": id })).unwrap();
    assert!(path.join("page.txt").exists());
    for m in ["delete", "apply"] { assert!(a.call(m, json!({ "thread": x.parts[0].id })).unwrap_err().contains("team's thread")); }
    assert!(a.call("send", json!({ "thread": x.parts[0].id, "message": { "text": "hi", "agent": "helper", "model": "default", "access": "write" } })).unwrap_err().contains("finished"));
    a.call("delete", json!({ "thread": id })).unwrap();
    assert_eq!((a.threads().len(), sh(&path, "git for-each-ref refs/orson").as_str(), sh(&path, "git worktree list | wc -l").trim()), (0, "", "1"));
}

#[test]
fn agents_can_ask_each_other_and_get_the_fix() {
    // The tester finds a bug in part 1 and asks for a fix. Part 1 has long finished, so it starts again.
    let lead = lead(&plan(&[("API", "lead", "MAKE-API", &[]), ("Tests", "tester", "MAKE-TESTS", &[1])]), "*'is there a bug'*) echo fixed > api.txt; echo 'Yes, fixed.';; *MAKE-API*) echo bug > api.txt; echo Made.;;", "printf '%s' \"$1\" > said.txt; echo Done.");
    let tester = "case \"$1\" in *'Yes, fixed.'*) cp api.txt seen.txt; echo 'It works now.';; *) cp api.txt first.txt; orson-team ask 1 'is there a bug here?' > sent.txt; orson-team tell lead 'mind the gap' >> sent.txt; orson-team tell 2 hi >> sent.txt; orson-team tell 9 hi >> sent.txt; echo Asked.;; esac";
    let a = App::new(&[("lead", &lead), ("tester", tester)]);
    let (_, p) = a.repo(FILES);
    let t = a.settle(&go(&a, &p, &["tester"], json!({})));
    assert_eq!(states(&t), [PartState::Joined; 2], "{:?}", t.turns[0].parts);
    assert_eq!((read(&a, &t, "first.txt"), read(&a, &t, "seen.txt"), read(&a, &t, "api.txt")), ("bug\n".into(), "fixed\n".into(), "fixed\n".into()));
    let sent = read(&a, &t, "sent.txt");
    for s in ["The answer comes as a new message", "reads it once every part is finished", "your own part", "a part from 1 to 2"] { assert!(sent.contains(s), "missing {s:?} in:\n{sent}"); }
    assert!(read(&a, &t, "said.txt").contains("tester (part 2): mind the gap"));
    let peers: Vec<_> = a.events(&t.id).into_iter().filter(|e| e.kind == Kind::Peer).map(|e| (e.title.unwrap(), e.body)).collect();
    assert_eq!(peers, [("tester to lead", "is there a bug here?"), ("tester to lead", "mind the gap"), ("lead to tester", "Yes, fixed.")].map(|(a, b)| (a.to_string(), b.to_string())));
    assert_eq!(part(&a, &t, 0).joins.len(), 2, "the fix was handed in as well");
    let asked = part(&a, &t, 0).turns[1].clone();
    assert_eq!((asked.from.unwrap().name.as_str(), asked.files.len()), ("tester", 1));
}

#[test]
fn two_agents_cant_chat_forever() {
    // Each answer leads to another question.
    let lead = lead(&plan(&[("A", "lead", "PART-A", &[]), ("B", "chatty", "PART-B", &[])]), "*) orson-team ask 2 'and you?' >/dev/null; echo ok;;", "echo Done.");
    let a = App::new(&[("lead", &lead), ("chatty", "orson-team ask 1 'and you?' >/dev/null; echo ok")]);
    let (_, p) = a.repo(FILES);
    let t = a.settle(&go(&a, &p, &["chatty"], json!({})));
    assert_eq!((t.turns[0].outcome, states(&t)), (Some(Outcome::Done), vec![PartState::Joined; 2]));
    let asked = a.events(&t.id).iter().filter(|e| e.kind == Kind::Peer && e.body == "and you?").count();
    assert_eq!(asked, 10);
}

#[test]
fn the_lead_sorts_out_clashes() {
    let sort = "*'changed the same places'*) grep -vE '^(<<<<<<<|=======|>>>>>>>)' app.txt > x && mv x app.txt; echo Sorted.;;";
    let p2 = [("Left", "left", "LEFT", &[][..]), ("Right", "right", "RIGHT", &[][..]), ("Far", "far", "FAR", &[][..])];
    let agents = |own: &str| [("lead", lead(&plan(&p2), own, "echo Done.")), ("left", "sed -e 's/two/TWO/' app.txt > x && mv x app.txt; echo ok".into()), ("right", "sleep 1; sed -e 's/two/2/' app.txt > x && mv x app.txt; echo ok".into()), ("far", "sed -e 's/five/FIVE/' app.txt > x && mv x app.txt; echo ok".into())];
    let team = ["left", "right", "far"];
    let list = agents(sort);
    let a = App::new(&list.each_ref().map(|x| (x.0, x.1.as_str())));
    let (_, p) = a.repo(FILES);
    let t = a.settle(&go(&a, &p, &team, json!({})));
    assert_eq!(states(&t), [PartState::Joined; 3], "{:?}", t.turns[0].parts);
    assert_eq!(read(&a, &t, "app.txt"), "one\nTWO\n2\nthree\nfour\nFIVE\n", "changes to one file that don't touch are merged, and the rest is sorted out");
    let right = part(&a, &t, 1);
    assert_eq!(right.turns.iter().map(|t| t.agent.as_str()).collect::<Vec<_>>(), ["right", "lead"]);

    // A lead that leaves the markers in doesn't get them into the result.
    let list = agents("*'conflict markers'*|*'changed the same places'*) echo 'Looks fine to me.';;");
    let a = App::new(&list.each_ref().map(|x| (x.0, x.1.as_str())));
    let (_, p) = a.repo(FILES);
    let t = a.settle(&go(&a, &p, &team, json!({})));
    assert_eq!(states(&t), [PartState::Joined, PartState::Failed, PartState::Joined]);
    assert_eq!(read(&a, &t, "app.txt"), "one\nTWO\nthree\nfour\nFIVE\n");
    assert_eq!(t.turns[0].outcome, Some(Outcome::Done), "the lead still gets to finish");
}

#[test]
fn someone_takes_over_from_an_agent_that_cant_go_on() {
    let jobs = plan(&[("Page", "broken", "MAKE-PAGE", &[]), ("Tests", "tester", "MAKE-TESTS", &[1])]);
    let broken = "echo half > half.txt; echo 'Not logged in' >&2; exit 1";
    let list = [("lead", lead(&jobs, "*MAKE-PAGE*) echo page > page.txt; echo ok;;", "echo Done.")), ("broken", broken.into()), ("tester", "cp page.txt copy.txt; echo ok".into())];
    let a = App::new(&list.each_ref().map(|x| (x.0, x.1.as_str())));
    let (_, p) = a.repo(FILES);
    let t = a.settle(&go(&a, &p, &["broken", "tester"], json!({})));
    assert_eq!(states(&t), [PartState::Joined; 2], "{:?}", t.turns[0].parts);
    assert_eq!((read(&a, &t, "copy.txt"), read(&a, &t, "half.txt")), ("page\n".into(), "half\n".into()));
    assert!(a.events(&t.id).iter().any(|e| e.kind == Kind::Note && e.body.contains("Not signed in") && e.body.contains("lead is taking over")));

    // If nobody can, the lead hears about it, and so does whoever was waiting.
    let list = [("lead", lead(&jobs, "*MAKE-PAGE*) exit 1;;", "printf '%s' \"$1\" > said.txt; echo Done.")), ("broken", broken.into())];
    let list = [list[0].clone(), list[1].clone(), ("tester", "case \"$1\" in *MAKE-TESTS*) touch ran.txt;; *) exit 1;; esac".into())];
    let a = App::new(&list.each_ref().map(|x| (x.0, x.1.as_str())));
    let (_, p) = a.repo(FILES);
    let t = a.settle(&go(&a, &p, &["broken"], json!({ "message": { "text": "Build it", "agent": "lead", "model": "default", "access": "write", "team": [{ "agent": "broken", "model": "default" }, { "agent": "tester", "model": "default" }] } })));
    // The tester had a go at the page too, and by its lights did fine.
    assert_eq!(part(&a, &t, 0).turns.iter().map(|t| t.agent.as_str()).collect::<Vec<_>>(), ["broken", "lead", "tester"]);
    assert_eq!(states(&t), [PartState::Failed; 2]);
    let said = read(&a, &t, "said.txt");
    for s in ["1. Page (tester): NOT FINISHED", "It needed part 1"] { assert!(said.contains(s), "missing {s:?} in:\n{said}"); }
}

#[test]
fn a_lead_can_decide_to_do_it_alone() {
    for (answer, tries, note) in [("echo '{\"parts\": []}'", 1, true), ("echo 'Too small to split.'; echo '{\"parts\": []}'", 1, false), ("echo 'No idea.'", 2, true), (&plan(&[("A", "nobody", "x", &[])]), 2, true), (&plan(&[("A", "lead", "x", &[2]), ("B", "lead", "x", &[1])]), 2, true)] {
        let lead = lead(answer, "*) echo api > api.txt; printf '%s' \"$1\" > said.txt; echo 'Did it myself.';;", "echo never");
        let a = App::new(&[("lead", &lead), ("helper", "echo never")]);
        let (_, p) = a.repo(FILES);
        let t = a.settle(&go(&a, &p, &["helper"], json!({})));
        assert_eq!((t.turns[0].outcome, t.turns[0].parts.len(), a.threads().len()), (Some(Outcome::Done), 0, 1));
        assert!(read(&a, &t, "said.txt").contains("Build it"), "it still knows what to do");
        assert_eq!(t.turns[0].segments.iter().filter(|s| s.phase == Phase::Plan).count(), tries, "{answer}");
        let events = a.events(&t.id);
        assert_eq!(events.iter().any(|e| e.kind == Kind::Note), note, "{answer}");
        assert!(note || events.iter().any(|e| e.kind == Kind::Text && e.body == "Too small to split."), "the user hears why");
    }
}

#[test]
fn stopping_a_team_stops_everyone_and_keeps_the_work_so_far() {
    let lead = lead(&plan(&[("Quick", "quick", "a", &[]), ("Slow", "slow", "b", &[]), ("Later", "quick", "c", &[2])]), "*) echo ok;;", "echo never > never.txt");
    let a = App::new(&[("lead", &lead), ("quick", "echo quick > quick.txt; echo ok"), ("slow", "echo slow > slow.txt; sleep 300 & echo $! > pid.txt; wait")]);
    let (path, p) = a.repo(FILES);
    let id = go(&a, &p, &["quick", "slow"], json!({}));
    a.until("the quick one is in", || a.thread(&id).turns.first().and_then(|t| t.parts.first()).is_some_and(|p| p.state == PartState::Joined));
    let slow = a.thread(&id).turns[0].parts[1].id.clone();
    let pid_file = a.worktree(&slow).join("pid.txt");
    a.until("the slow one starts", || std::fs::read_to_string(&pid_file).is_ok_and(|s| s.ends_with('\n')));
    let pid: i32 = std::fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();
    a.call("stop", json!({ "thread": id })).unwrap();
    let t = a.settle(&id);
    assert_eq!((t.turns[0].outcome, states(&t)), (Some(Outcome::Stopped), vec![PartState::Joined, PartState::Stopped, PartState::Stopped]));
    assert_eq!(paths(&t.files), ["pid.txt", "quick.txt", "slow.txt"]);
    if cfg!(target_os = "macos") { a.until("its background process dies", || !orson::os::alive(pid)); }
    a.until("everyone has stopped", || a.engine.busy() == 0);
    assert_eq!(part(&a, &t, 2).turns.len(), 0, "the one still waiting never starts");

    // The whole message can be undone, and the thread goes on as usual.
    a.call("undo", json!({ "thread": id, "turn": 1 })).unwrap();
    assert!(!a.worktree(&id).join("slow.txt").exists());
    a.send(&id, "quick", "carry on alone");
    assert_eq!(a.settle(&id).turns[1].outcome, Some(Outcome::Done));
    a.call("removeProject", json!({ "id": p })).unwrap();
    assert_eq!((a.threads().len(), sh(&path, "git for-each-ref refs/orson").as_str()), (0, ""));
}

/// A slow part that can go on where it was, and one after it that needs what came of that.
const GOES_ON: &[(&str, &str)] = &[
    ("quick", "case \"$1\" in *'Write the last'*) cat slow.txt > later.txt;; *) echo quick >> quick.txt;; esac; echo ok"),
    ("slow", "case \"$1\" in *'Carry on where'*) cat slow.txt > /dev/null && echo more >> slow.txt;; *) echo slow > slow.txt; touch started; sleep 300;; esac; echo ok"),
];
fn finishes(a: &App, id: &str) {
    let t = a.settle(id);
    assert_eq!((t.turns.len(), t.turns[1].outcome, &t.turns[1].error), (2, Some(Outcome::Done), &None));
    assert_eq!(t.turns[1].parts.iter().map(|p| p.state).collect::<Vec<_>>(), [PartState::Joined; 3], "{:?}", t.turns[1].parts);
    assert_eq!([0, 1, 2].map(|k| part(a, &t, k).turns.len()), [1, 2, 1], "what was finished isn't done again");
    assert_eq!((read(a, &t, "quick.txt").as_str(), read(a, &t, "slow.txt").as_str(), read(a, &t, "later.txt").as_str()), ("quick\n", "slow\nmore\n", "slow\nmore\n"));
    assert_eq!(read(a, &t, "end.txt"), "end\n", "the lead puts it together once");
    let last = part(a, &t, 2);
    assert!(last.turns[0].prompt.contains("Write the last"), "it still has its brief");
}
fn stops_halfway() -> (App, String) {
    let lead = lead(&plan(&[("Quick", "quick", "a", &[]), ("Slow", "slow", "b", &[]), ("Later", "quick", "Write the last one", &[2])]), "*) echo alone > alone.txt;;", "echo end >> end.txt");
    let a = App::new(&[&[("lead", lead.as_str())], GOES_ON].concat());
    let (_, p) = a.repo(FILES);
    let id = go(&a, &p, &["quick", "slow"], json!({}));
    a.until("the quick one is in", || a.thread(&id).turns.first().and_then(|t| t.parts.first()).is_some_and(|p| p.state == PartState::Joined));
    let slow = a.thread(&id).turns[0].parts[1].id.clone();
    a.until("the slow one starts", || a.worktree(&slow).join("started").exists());
    (a, id)
}

#[test]
fn a_stopped_team_goes_on_when_the_user_says_so() {
    let (a, id) = stops_halfway();
    a.call("stop", json!({ "thread": id })).unwrap();
    a.settle(&id);
    a.send(&id, "lead", "continue");
    finishes(&a, &id);
}
#[test]
fn anything_else_the_user_says_is_a_new_message() {
    let (a, id) = stops_halfway();
    a.call("stop", json!({ "thread": id })).unwrap();
    a.settle(&id);
    a.send(&id, "lead", "Continue without the slow one");
    let t = a.settle(&id);
    assert_eq!((t.turns[1].outcome, t.turns[1].parts.len(), read(&a, &t, "alone.txt").as_str()), (Some(Outcome::Done), 0, "alone\n"));
}

#[test]
fn a_failed_check_on_the_whole_goes_back_to_the_lead() {
    // Each part's own check fails, because it needs both files. That's not held against them.
    let lead = lead(&plan(&[("API", "api", "a", &[]), ("Page", "page", "b", &[])]), "*\"doesn't fit\"*) echo fine > api.txt; echo Fixed.;;", "echo 'Looks good.'");
    let a = App::new(&[("lead", &lead), ("api", "echo bug > api.txt; echo ok"), ("page", "echo page > page.txt; echo ok")]);
    let (_, p) = a.repo(FILES);
    let t = a.settle(&go(&a, &p, &["api", "page"], json!({ "check": { "cmd": "sh check.sh", "runIn": "host", "tries": 3 } })));
    assert_eq!((t.turns[0].passed, t.turns[0].attempts, states(&t)), (Some(true), 2, vec![PartState::Joined; 2]));
    let own = part(&a, &t, 1);
    assert_eq!((own.turns[0].passed, own.turns[0].attempts), (Some(false), 2), "nothing changed, so there's no point in a third try");
    let table = a.call("standings", json!({ "project": p })).unwrap();
    assert!(!table.as_array().unwrap().iter().any(|s| s["agent"] == "lead"), "the whole isn't the lead's record alone");
}

#[test]
fn a_team_can_look_without_touching() {
    let lead = lead(&plan(&[("Front", "one", "a", &[]), ("Back", "two", "b", &[])]), "*) echo ok;;", "case \"$1\" in *'The front is fine.'*'The back is not.'*) echo 'Half of it is fine.';; esac");
    let a = App::new(&[("lead", &lead), ("one", "echo x > x.txt 2>/dev/null; echo 'The front is fine.'"), ("two", "echo 'The back is not.'")]);
    let (_, p) = a.repo(FILES);
    let t = a.settle(&go(&a, &p, &["one", "two"], json!({ "message": { "text": "Is it fine?", "agent": "lead", "model": "default", "access": "read", "team": [{ "agent": "one", "model": "default" }, { "agent": "two", "model": "default" }] } })));
    assert_eq!((t.turns[0].outcome, t.files.len(), states(&t)), (Some(Outcome::Done), 0, vec![PartState::Joined; 2]));
    assert_eq!(a.events(&t.id).iter().rfind(|e| e.kind == Kind::Text).unwrap().body, "Half of it is fine.");
}

#[test]
fn a_team_needs_its_own_copy_and_agents_that_exist() {
    let a = App::new(&[("lead", "echo hi")]);
    let (_, p) = a.repo(FILES);
    let new = |place: &str, member: &str| a.call("newThread", json!({ "project": p, "place": place, "check": { "cmd": "", "runIn": "host", "tries": 1 }, "message": { "text": "x", "agent": "lead", "model": "default", "access": "write", "team": [{ "agent": member, "model": "default" }] } }));
    assert!(new("here", "lead").unwrap_err().contains("own folder"));
    assert!(new("worktree", "ghost").unwrap_err().contains("no agent called ghost"));
    assert_eq!(a.threads().len(), 0);
}

#[test]
fn a_team_cut_off_by_a_crash_doesnt_start_again_by_itself() {
    let lead = lead(&plan(&[("Slow", "slow", "a", &[]), ("Later", "slow", "b", &[1])]), "*) echo ok;;", "echo never");
    let a = App::new(&[("lead", &lead), ("slow", "touch started; sleep 300")]);
    let (path, p) = a.repo(FILES);
    let id = go(&a, &p, &["slow"], json!({}));
    a.until("the first part is planned", || a.thread(&id).turns.first().is_some_and(|t| !t.parts.is_empty()));
    let first = a.thread(&id).turns[0].parts[0].id.clone();
    a.until("it's at work", || a.worktree(&first).join("started").exists());

    // What would be on disk if Orson died now.
    let home = a.folder();
    for f in std::fs::read_dir(&a.home).unwrap().map(|f| f.unwrap()).filter(|f| f.file_name().to_string_lossy().starts_with("orson.db")) { std::fs::copy(f.path(), home.join(f.file_name())).unwrap(); }
    a.call("stop", json!({ "thread": id })).unwrap();
    a.settle(&id);

    let again = orson::Engine::start(home, "helper".into(), std::sync::Arc::new(|_| {})).unwrap();
    let call = |method: &str, args: Value| again.call(serde_json::from_value(json!({ "method": method, "args": args })).unwrap()).unwrap();
    let threads: Vec<Thread> = serde_json::from_value(call("state", json!({}))["threads"].clone()).unwrap();
    assert_eq!(threads.len(), 3);
    assert!(threads.iter().all(|t| t.status == Status::Idle && t.queue.is_empty() && t.turns.iter().all(|t| t.ended_at.is_some())), "{threads:?}");
    assert_eq!(states(threads.iter().find(|t| t.id == id).unwrap()), [PartState::Stopped; 2]);
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert_eq!(again.busy(), 0);
    call("delete", json!({ "thread": id }));
    assert_eq!(sh(&path, "git for-each-ref refs/orson"), "");
}

#[test]
fn a_team_works_even_if_only_one_agent_fits_at_a_time() {
    // The tester asks for a fix from someone who can't start until there's room.
    let lead = lead(&plan(&[("API", "lead", "MAKE-API", &[]), ("Page", "helper", "MAKE-PAGE", &[]), ("Tests", "tester", "MAKE-TESTS", &[1])]), "*'is there a bug'*) echo fixed > api.txt; echo 'Yes, fixed.';; *MAKE-API*) echo bug > api.txt; echo Made.;;", "echo Done.");
    let tester = "case \"$1\" in *'Yes, fixed.'*) cp api.txt seen.txt; echo 'It works now.';; *) orson-team ask 1 'is there a bug here?'; echo Asked.;; esac";
    let a = App::new(&[("lead", &lead), ("helper", "echo page > page.txt"), ("tester", tester)]);
    let mut s = a.call("state", json!({})).unwrap()["settings"].clone();
    s["atOnce"] = json!(1);
    a.call("changeSettings", json!({ "settings": s })).unwrap();
    let (_, p) = a.repo(FILES);
    let id = go(&a, &p, &["helper", "tester"], json!({ "check": { "cmd": "sh check.sh", "runIn": "host", "tries": 1 } }));
    let t = a.settle(&id);
    assert_eq!((t.turns[0].outcome, t.turns[0].passed, read(&a, &t, "seen.txt").as_str()), (Some(Outcome::Done), Some(true), "fixed\n"), "{:?}", t.turns[0].error);
    a.until("the user hears", || !a.notices().is_empty());
    assert_eq!(a.notices(), [(id, News::Done, "The team changed 3 files. Tests pass.".into())], "once for the team, not for each part");
    let mut work: Vec<(i64, i64)> = a.threads().iter().flat_map(|t| t.turns.iter().flat_map(|t| t.segments.iter().filter(|s| s.phase == Phase::Work).map(|s| (s.start, s.end.unwrap())))).collect();
    work.sort();
    assert!(work.windows(2).all(|w| w[1].0 >= w[0].1), "one at a time: {work:?}");
}

#[test]
fn what_a_team_learns_shows_up_in_its_own_thread() {
    let lead = lead(&format!("orson-memory suggest 'The plan is in docs/plan.md.' >/dev/null; {}", plan(&[("Look", "helper", "LOOK-IT-UP", &[]), ("Write", "helper", "WRITE-IT", &[1])])), "", "echo Finished.");
    let a = App::new(&[("lead", &lead), ("helper", "case \"$1\" in *WRITE-IT*) orson-memory suggest 'The API wants dates in UTC.' 'I tried both.' >/dev/null; echo b > b.txt;; *) echo a > a.txt;; esac; echo Done.")]);
    let (_, p) = a.repo(FILES);
    a.call("writeNote", json!({ "project": p, "text": "Prices are in cents." })).unwrap();
    let id = go(&a, &p, &["helper"], json!({}));
    let t = a.settle(&id);
    assert_eq!((t.turns[0].outcome, t.turns[0].parts.len()), (Some(Outcome::Done), 2), "{:?}", t.turns[0].error);
    let mut l: Vec<Idea> = serde_json::from_value(a.call("state", json!({})).unwrap()["ideas"].clone()).unwrap();
    l.sort_by_key(|i| i.at);
    assert_eq!(l.iter().map(|i| (i.text.as_str(), i.agent.as_str(), i.thread == id, i.turn)).collect::<Vec<_>>(), [("The plan is in docs/plan.md.", "lead", true, 1), ("The API wants dates in UTC.", "helper", true, 1)]);
    for k in 0..2 { assert_eq!(a.events(&part(&a, &t, k).id).iter().filter(|e| e.kind == Kind::Known).count(), 1, "everyone starts with what's known"); }
}
