//! Agents in the user's other apps. The apps here are made up, and so are the hands that work in them.
//! Everything between the two is real, from the command an agent runs to what the island hears.
#![cfg(unix)]
mod common;
use common::*;
use orson::apps::{Hands, Item, View};
use orson::types::*;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Three apps an agent may use and three it may not.
const APPS: &[(&str, &str, i32)] = &[("com.apple.Safari", "Safari", 11), ("com.apple.TextEdit", "TextEdit", 12), ("com.apple.MobileSMS", "Messages", 13), ("com.apple.Terminal", "Terminal", 14), ("com.apple.systempreferences", "System Settings", 15), ("code.orson.desktop", "Orson Code", 16), ("com.google.Chrome", "Google Chrome", 19)];

struct Fake { did: Mutex<Vec<Value>>, able: Mutex<Able>, long: Mutex<bool> }
impl Hands for Fake {
    fn able(&self, _: Option<&str>) -> Able { *self.able.lock().unwrap() }
    fn ask(&self, what: Value) -> Result<Value, String> {
        let app = |a: &(&str, &str, i32)| json!({ "id": a.0, "name": a.1, "path": "", "pid": a.2 });
        let doing = what["do"].as_str().unwrap().to_string();
        if !["apps", "find", "browser", "look"].contains(&doing.as_str()) { self.did.lock().unwrap().push(what.clone()); }
        Ok(match doing.as_str() {
            "apps" => APPS.iter().map(app).collect(),
            "browser" => app(&APPS[0]),
            "find" => app(APPS.iter().find(|a| a.1.eq_ignore_ascii_case(what["name"].as_str().unwrap())).ok_or("There's no app called that.")?),
            "open" => json!({ "pid": 11 }),
            "look" => {
                let item = |n: u32, role: &str, name: &str| Item { n, role: role.into(), name: name.into(), at: [100.0 * f64::from(n), 50.0, 40.0, 20.0], ..Item::default() };
                let mut items = vec![item(0, "heading", "Storm lantern"), item(1, "button", "Add to cart"), item(2, "text field", "Gift note"), item(3, "button", "Place order"), Item { secret: true, ..item(4, "text field", "Password") }];
                if what["app"] == "com.apple.MobileSMS" { items = vec![Item { value: "See you at 6".into(), focused: true, ..item(1, "text area", "Message") }]; }
                // A long page, where each press adds a line to the top.
                if what["app"] == "com.google.Chrome" && *self.long.lock().unwrap() {
                    let pressed = self.did.lock().unwrap().iter().filter(|d| d["do"] == "press").count() as u32;
                    items = (0..pressed).map(|k| item(0, "text", &format!("Added {k}"))).chain((1..=300).map(|k| item(k + pressed, "button", &format!("Row {k}")))).collect();
                }
                json!(View { title: "Harbor".into(), url: if what["app"] == "com.apple.Safari" { "https://shop.example.com/".into() } else { String::new() }, items, ..View::default() })
            }
            _ => json!({}),
        })
    }
}

/// With Orson allowed to use other apps, and Safari already settled.
fn with(agents: &[(&str, &str)]) -> (App, Arc<Fake>) {
    let (a, h) = (App::new(agents), Arc::new(Fake { did: Mutex::default(), long: Mutex::default(), able: Mutex::new(Able { possible: true, press: true, see: false }) }));
    a.engine.give_hands(h.clone());
    set(&a, |s| { s.apps = true; s.pace = Pace::Fast; s.app_rules.insert("com.apple.Safari".into(), AppRule { name: "Safari".into(), leave: Leave::Allow }); });
    (a, h)
}
fn set(a: &App, f: impl FnOnce(&mut Settings)) {
    let mut s: Settings = serde_json::from_value(a.call("state", json!({})).unwrap()["settings"].clone()).unwrap();
    f(&mut s);
    a.call("changeSettings", json!({ "settings": s })).unwrap();
}
fn go(a: &App, agent: &str) -> String { let (_, p) = a.repo(FILES); a.start(&p, agent, "Try it", json!({ "check": { "cmd": "", "runIn": "host", "tries": 1 } })) }
fn said(a: &App, id: &str) -> String { std::fs::read_to_string(a.worktree(id).join("said.txt")).unwrap_or_default() }
fn desk(a: &App) -> Desk { serde_json::from_value(a.call("desk", json!({})).unwrap()["desk"].clone()).unwrap() }
fn desks(a: &App) -> Vec<Desk> { a.pushed.lock().unwrap().iter().filter_map(|p| if let Push::Desk { desk } = p { Some(desk.clone()) } else { None }).collect() }
/// Wait for a question, and say what it is.
fn asked(a: &App) -> Asking { a.until("Orson asks", || desk(a).ask.is_some()); desk(a).ask.unwrap() }
fn answer(a: &App, q: &Asking, yes: bool, always: bool) { a.call("answerDesk", json!({ "id": q.id, "yes": yes, "always": always })).unwrap(); }
fn did(h: &Fake, what: &str) -> usize { h.did.lock().unwrap().iter().filter(|d| d["do"] == what).count() }

#[test]
fn an_agent_works_in_an_app_and_the_user_can_follow() {
    let (a, h) = with(&[("ann", "printf '%s' \"$1\" > prompt.txt; { orson-apps see safari; orson-apps press 1 'Puts the lantern in the cart'; orson-apps type 2 'For Mia'; orson-apps say 'The cart works'; orson-apps key escape 'Closes the note'; orson-apps scroll down; } > said.txt 2>&1; echo 'The cart works. Nothing to fix.'")]);
    let id = go(&a, "ann");
    let t = a.settle(&id);
    assert_eq!(t.turns[0].outcome, Some(Outcome::Done), "{:?}", t.turns[0].error);
    let out = said(&a, &id);
    for s in ["Safari, window \"Harbor\", at https://shop.example.com/", "[1] button \"Add to cart\"", "[4] text field \"Password\", for the user to fill in", "Shown."] { assert!(out.contains(s), "missing {s:?} in:\n{out}"); }
    assert!(std::fs::read_to_string(a.worktree(&id).join("prompt.txt")).unwrap().contains("orson-apps"), "it's told about it");
    let done: Vec<Value> = h.did.lock().unwrap().clone();
    assert_eq!(done.iter().map(|d| d["do"].as_str().unwrap()).collect::<Vec<_>>(), ["press", "type", "key", "scroll", "free"], "and it leaves the app the way it was");
    assert_eq!((done[0]["n"].clone(), done[0]["name"].clone(), done[1]["text"].clone()), (json!(1), json!("Add to cart"), json!("For Mia")));

    // The cursor goes to the middle of the button first, and only then presses.
    let seen: Vec<Hand> = desks(&a).into_iter().filter_map(|d| d.hands.into_iter().next()).collect();
    let there = seen.iter().position(|x| x.at == Some([120.0, 60.0])).expect("it moved to the button");
    assert_eq!((seen[there].hits, seen[there].says.as_str(), seen[there].app.as_deref()), (0, "Puts the lantern in the cart", Some("Safari")));
    assert!(seen[there..].iter().any(|x| x.hits == 1) && seen.iter().any(|x| x.at == Some([220.0, 60.0])) && seen.iter().any(|x| x.says == "The cart works"));

    // The thread remembers, and the island says how it went instead of a notice.
    let events: Vec<String> = a.events(&id).into_iter().filter(|e| e.kind == Kind::App).filter_map(|e| e.title).collect();
    assert_eq!(events, ["Safari · pressed “Add to cart”", "Safari · typed in “Gift note”", "Safari · pressed escape"]);
    let last = desk(&a);
    assert!(last.hands.is_empty() && matches!(&last.end, Some(Ended::Done { thread, ok: true, .. }) if *thread == id), "{last:?}");
    assert!(a.notices().is_empty());
}

#[test]
fn nothing_happens_until_the_user_turns_it_on() {
    let look = "printf '%s' \"$1\" > prompt.txt; orson-apps see Safari > said.txt 2>&1; echo ok";
    let (a, h) = with(&[("ann", look)]);
    set(&a, |s| s.apps = false);
    let id = go(&a, "ann");
    a.settle(&id);
    assert!(!said(&a, &id).contains("Storm lantern") && h.did.lock().unwrap().is_empty(), "{}", said(&a, &id));
    assert!(!std::fs::read_to_string(a.worktree(&id).join("prompt.txt")).unwrap().contains("orson-apps") && desks(&a).iter().all(|d| d.hands.is_empty()));
    // An agent that hears about it later still does.
    set(&a, |s| s.apps = true);
    *h.able.lock().unwrap() = Able { possible: true, press: false, see: false };
    a.send(&id, "ann", "Again");
    a.settle(&id);
    assert!(said(&a, &id).contains("doesn't let Orson use other apps yet"), "{}", said(&a, &id));
    // Someone who only reads doesn't press buttons either.
    *h.able.lock().unwrap() = Able { possible: true, press: true, see: true };
    let (_, p) = a.repo(FILES);
    let id = a.start(&p, "ann", "", json!({ "message": { "text": "Look", "agent": "ann", "model": "default", "access": "read" }, "check": { "cmd": "", "runIn": "host", "tries": 1 } }));
    a.settle(&id);
    assert!(desks(&a).iter().all(|d| d.hands.is_empty()));
}

#[test]
fn a_new_app_waits_for_the_user() {
    let (a, h) = with(&[("ann", "{ orson-apps see TextEdit; orson-apps press 1 'Tries it'; orson-apps see TextEdit; } > said.txt 2>&1; echo ok")]);
    let id = go(&a, "ann");
    let q = asked(&a);
    assert_eq!((q.title.as_str(), q.yes.as_str(), q.always), ("Let ann use TextEdit?", "Allow", true));
    assert!(q.text.contains("click and type"));
    assert_eq!(desk(&a).hands[0].state, HandState::Asking);
    answer(&a, &q, false, false);
    // It tries again right away, and the user isn't bothered with that.
    a.settle(&id);
    let out = said(&a, &id);
    assert_eq!((out.matches("The user said no to you using TextEdit").count(), did(&h, "press")), (2, 0), "{out}");
    // A new message is a new chance.
    a.send(&id, "ann", "Do use it");
    let again = asked(&a);
    assert_ne!(again.id, q.id);
    answer(&a, &again, true, true);
    a.settle(&id);
    assert!(said(&a, &id).contains("TextEdit, window"));
    assert_eq!(did(&h, "press"), 1);
    // "Always" is remembered, so another thread isn't asked about.
    a.send(&id, "ann", "Again");
    a.settle(&id);
    assert_eq!(did(&h, "press"), 2);
    assert!(desk(&a).ask.is_none());
    // And never means never.
    set(&a, |s| { s.app_rules.get_mut("com.apple.TextEdit").unwrap().leave = Leave::Never; });
    a.send(&id, "ann", "Again");
    a.settle(&id);
    assert!(said(&a, &id).contains("doesn't let agents use TextEdit"));
    assert_eq!(did(&h, "press"), 2);
}

#[test]
fn what_cant_be_undone_needs_a_yes_every_time() {
    let (a, h) = with(&[("ann", "{ orson-apps see Safari; orson-apps press 3 'Orders the lantern'; orson-apps press 3 'Tries again'; orson-apps press 1 'Submits the order'; orson-apps type 4 hunter2; orson-apps type 2 'javascript:alert(1)'; orson-apps press 1; orson-apps press 9 'x'; } > said.txt 2>&1; echo ok")]);
    let id = go(&a, "ann");
    let q = asked(&a);
    assert_eq!((q.title.as_str(), q.text.as_str(), q.always), ("Press “Place order” in Safari?", "Orders the lantern", false));
    assert_eq!(did(&h, "press"), 0, "nothing is pressed while it waits");
    // It can't be settled for good, even if someone says so.
    answer(&a, &q, true, true);
    a.until("it's pressed", || did(&h, "press") == 1);
    let q = asked(&a);
    answer(&a, &q, false, false);
    // Harmless by name, but not by what the agent says it does.
    let q = asked(&a);
    assert_eq!(q.text, "Submits the order");
    answer(&a, &q, false, false);
    a.settle(&id);
    assert_eq!((did(&h, "press"), did(&h, "type")), (1, 0));
    let out = said(&a, &id);
    for s in ["The user said no to this", "for the user to type", "Only web addresses", "Say what it does", "There's no [9]"] { assert!(out.contains(s), "missing {s:?} in:\n{out}"); }
}

#[test]
fn some_places_are_never_open() {
    let (a, h) = with(&[("ann", "{ orson-apps list; for x in Terminal 'System Settings' 'Orson Code'; do orson-apps see \"$x\"; orson-apps open \"$x\"; done; orson-apps open file:///etc/passwd; orson-apps open /bin/sh; orson-apps see Messages; orson-apps key cmd+v; orson-apps menu 'Apple > Shut Down'; orson-apps key return 'Next line'; } > said.txt 2>&1; echo ok")]);
    // Not even if the user's settings say so.
    set(&a, |s| for (id, name, _) in APPS { s.app_rules.insert(id.to_string(), AppRule { name: name.to_string(), leave: Leave::Allow }); });
    let id = go(&a, "ann");
    let q = asked(&a);
    assert_eq!((q.title.as_str(), q.text.as_str()), ("Press return in Messages?", "“See you at 6”"), "the user sees what's about to be sent");
    answer(&a, &q, false, false);
    a.settle(&id);
    let out = said(&a, &id);
    for s in ["Terminal (closed to you)", "Orson Code (closed to you)", "Safari\n", "outside your sandbox", "System Settings is always closed", "That's Orson itself", "Give the name of an app", "The clipboard is the user's", "That menu is closed"] { assert!(out.contains(s), "missing {s:?} in:\n{out}"); }
    assert!(h.did.lock().unwrap().iter().all(|d| d["do"] == "free"), "{:?}", h.did.lock().unwrap());
}

#[test]
fn two_agents_take_turns_in_one_app() {
    let (a, h) = with(&[("ann", "{ orson-apps see Safari; sleep 2; orson-apps press 1 'Ann is first'; orson-apps done; } > said.txt 2>&1; sleep 3; echo ok"), ("bob", "{ orson-apps see Safari; orson-apps press 1 'Bob is second'; } > said.txt 2>&1; echo ok")]);
    let ann = go(&a, "ann");
    a.until("ann is in Safari", || desk(&a).hands.iter().any(|x| x.app.as_deref() == Some("Safari")));
    let bob = go(&a, "bob");
    a.until("bob waits", || desk(&a).hands.iter().any(|x| x.thread == bob && x.state == HandState::Waiting && x.says == "Waiting for ann to finish in Safari"));
    a.settle(&ann); a.settle(&bob);
    let order: Vec<Hand> = desks(&a).into_iter().flat_map(|d| d.hands).filter(|x| x.hits == 1).collect();
    assert!(order.first().is_some_and(|x| x.thread == ann) && order.last().is_some_and(|x| x.thread == bob));
    assert_eq!(did(&h, "press"), 2);
    assert!(said(&a, &bob).contains("Add to cart"));
}

#[test]
fn the_user_can_step_in_and_let_it_carry_on() {
    let (a, h) = with(&[("ann", "{ orson-apps see Safari; sleep 2; orson-apps press 1 'Puts it in the cart'; } > said.txt 2>&1; echo ok")]);
    let id = go(&a, "ann");
    a.until("ann is in Safari", || desk(&a).hands.iter().any(|x| x.app.is_some()));
    a.engine.touched("com.apple.TextEdit");
    assert_eq!(desk(&a).hands[0].state, HandState::Working, "another app is none of its business");
    a.engine.touched("com.apple.Safari");
    let hand = desk(&a).hands[0].clone();
    assert_eq!((hand.state, hand.says.as_str()), (HandState::Held, "You have Safari. I’ll wait."));
    std::thread::sleep(Duration::from_secs(4));
    assert_eq!(did(&h, "press"), 0, "it keeps its hands off");
    a.call("carryOn", json!({})).unwrap();
    a.settle(&id);
    assert_eq!(did(&h, "press"), 1);
}

#[test]
fn stopping_stops_everyone_in_an_app_and_can_be_taken_back() {
    let (a, h) = with(&[("ann", "case \"$1\" in *'Carry on where'*) echo 'Picking it up'; exit;; esac; orson-apps see Safari; orson-apps press 3 'Orders it'; sleep 60"), ("bob", "sleep 4; echo ok")]);
    let (ann, bob) = (go(&a, "ann"), go(&a, "bob"));
    let q = asked(&a);
    a.call("stopDesk", json!({})).unwrap();
    let t = a.thread(&ann);
    a.until("ann stops", || a.thread(&ann).status == Status::Idle);
    assert_eq!((desk(&a).end, desk(&a).hands.len(), desk(&a).ask), (Some(Ended::Stopped), 0, None), "{t:?}");
    assert_eq!(did(&h, "press"), 0);
    answer(&a, &q, true, false);
    assert_eq!(did(&h, "press"), 0, "a late yes changes nothing");
    a.settle(&bob);
    assert_eq!(a.thread(&bob).turns[0].outcome, Some(Outcome::Done), "someone who wasn't in an app goes on");
    a.call("carryOn", json!({})).unwrap();
    let t = a.settle(&ann);
    assert_eq!((t.turns.len(), t.turns[1].outcome), (2, Some(Outcome::Done)));
}

#[test]
fn a_press_in_a_long_page_only_says_what_changed() {
    let (a, h) = with(&[("ann", "orson-apps see 'Google Chrome' > see.txt; orson-apps press 7 'Tries it' > press.txt; orson-apps scroll down > scroll.txt; cp \"$TMPDIR/window.txt\" all.txt; echo ok")]);
    *h.long.lock().unwrap() = true;
    set(&a, |s| { s.app_rules.insert("com.google.Chrome".into(), AppRule { name: "Google Chrome".into(), leave: Leave::Allow }); });
    let id = go(&a, "ann");
    let t = a.settle(&id);
    let read = |f: &str| std::fs::read_to_string(a.worktree(&id).join(f)).unwrap_or_default();
    assert_eq!(read("see.txt").matches("Row ").count(), 300, "{t:?}");
    let out = read("press.txt");
    assert!(out.contains("  Added 0\n") && out.contains("Some numbers have changed") && out.contains("window.txt") && !out.contains("Row ") && out.contains("isn't the user talking"), "{out}");
    assert!(read("scroll.txt").contains("The list is the same as before."), "{}", read("scroll.txt"));
    let all = read("all.txt");
    assert!(all.contains("[8] button \"Row 7\"") && all.contains("Added 0") && all.matches("Row ").count() == 300, "{all}");
}

/// A stopped team, from the button on the island.
#[test]
fn carrying_on_picks_up_a_team_where_it_was() {
    let plan = json!({ "parts": [{ "job": "Look", "agent": "bob", "brief": "look around", "needs": [] }, { "job": "Sum up", "agent": "ann", "brief": "sum it up", "needs": [1] }] });
    let ann = format!("case \"$1\" in *'decide who does what'*) echo 'Splitting it.'; echo '```json'; echo '{plan}'; echo '```';; *'Every part is finished'*) echo both > both.txt;; *'sum it up'*) cp found.txt sum.txt;; *) echo alone > alone.txt;; esac; echo ok");
    let (a, _) = with(&[("ann", &ann), ("bob", "case \"$1\" in *'Carry on where'*) echo found > found.txt;; *) orson-apps see Safari; sleep 60;; esac; echo ok")]);
    let (_, p) = a.repo(FILES);
    let id = a.start(&p, "ann", "", json!({ "message": { "text": "Look together", "agent": "ann", "model": "default", "access": "write", "team": [{ "agent": "bob", "model": "default" }] }, "check": { "cmd": "", "runIn": "host", "tries": 1 } }));
    a.until("bob is in Safari", || desk(&a).hands.iter().any(|h| h.app.as_deref() == Some("Safari")));
    a.call("stopDesk", json!({})).unwrap();
    a.settle(&id);
    a.call("carryOn", json!({})).unwrap();
    let t = a.settle(&id);
    assert_eq!((t.turns.len(), t.turns[1].outcome, t.turns[1].parts.iter().map(|p| p.state).collect::<Vec<_>>()), (2, Some(Outcome::Done), vec![PartState::Joined; 2]), "{:?}", t.turns[1].error);
    let has = |f: &str| a.worktree(&id).join(f).exists();
    assert!(has("found.txt") && has("sum.txt") && has("both.txt") && !has("alone.txt"));
}

#[test]
fn a_yes_counts_for_the_whole_thread_and_a_no_for_one_message() {
    let (a, h) = with(&[("ann", "orson-apps see TextEdit; orson-apps press 1 'Puts it in the cart'; echo ok")]);
    let more = |id: &str, text: &str| { a.call("send", json!({ "thread": id, "message": { "text": text, "agent": "ann", "model": "default", "access": "write" } })).unwrap(); };
    let id = go(&a, "ann");
    let q = asked(&a);
    assert!(q.title.contains("use TextEdit"), "{q:?}");
    answer(&a, &q, false, false);
    a.settle(&id);
    assert_eq!(did(&h, "press"), 0);
    more(&id, "Please do");
    let q = asked(&a);
    answer(&a, &q, true, false);
    a.settle(&id);
    assert_eq!(did(&h, "press"), 1);
    more(&id, "And again");
    a.settle(&id);
    assert_eq!(did(&h, "press"), 2, "it didn't have to ask again");
}

#[test]
fn a_page_in_chrome_moves_by_key() {
    let (a, h) = with(&[("ann", "orson-apps see 'Google Chrome'; orson-apps scroll down; orson-apps scroll up; orson-apps see Safari; orson-apps scroll down; echo ok")]);
    set(&a, |s| { s.app_rules.insert("com.google.Chrome".into(), AppRule { name: "Google Chrome".into(), leave: Leave::Allow }); });
    let id = go(&a, "ann");
    a.settle(&id);
    let done: Vec<String> = h.did.lock().unwrap().iter().filter(|d| d["do"] != "free").map(|d| format!("{} {}", d["do"].as_str().unwrap(), d["key"].as_str().or(d["way"].as_str()).unwrap_or_default())).collect();
    assert_eq!(done, ["key pagedown", "key pageup", "scroll down"]);
}

#[test]
fn turning_it_off_takes_everyone_out() {
    let (a, h) = with(&[("ann", "{ orson-apps see Safari; orson-apps press 3 'Orders it'; orson-apps see Safari; } > said.txt 2>&1; echo ok")]);
    let id = go(&a, "ann");
    asked(&a);
    set(&a, |s| s.apps = false);
    a.settle(&id);
    assert!(said(&a, &id).matches("turned this off").count() == 2, "{}", said(&a, &id));
    assert!(did(&h, "press") == 0 && desk(&a).ask.is_none() && desk(&a).hands.is_empty());
}
