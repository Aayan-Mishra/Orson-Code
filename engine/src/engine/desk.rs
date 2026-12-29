//! Who is in which of the user's apps, and what waits for the user. The rules are in `apps.rs`.
//!
//! A command from an agent runs from start to finish in here. It can wait at three points: for
//! another agent to be done with the app, for the user to be done with it, and for the user's
//! yes. An agent's own tools give up after a while, usually two minutes, so a wait ends before
//! that and tells the agent to run the same command again. The question stays where it is.

use super::*;
use crate::apps::{self, App, Hands, Item as Thing, View};
use crate::os::UnixStream;
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Condvar, MutexGuard, OnceLock};
use std::time::Instant;

const PATIENCE: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 95 });
/// How long an agent keeps an app that another one wants, without doing anything there.
const IDLE: Duration = Duration::from_secs(25);

#[derive(Default)]
pub(super) struct Counter { hands: OnceLock<Arc<dyn Hands>>, inner: Mutex<Inner>, news: Condvar }
#[derive(Default)]
struct Inner {
    seats: Vec<Seat>,
    asks: Vec<Question>,
    end: Option<Ended>,
    /// Apps the user let a thread use, until Orson closes or they turn this off.
    agreed: HashSet<(String, String)>,
    /// What the user said no to, so nobody asks them again and again. With their next message they may.
    refused: HashSet<(String, String)>,
    /// Threads that were in an app at some point since their last message.
    been: HashSet<String>,
    /// What to pick up again if the user changes their mind about stopping.
    stopped: Vec<String>,
    next: u64,
    /// What the interface knows, so it only hears about changes.
    shown: Desk,
}
struct Seat { hand: Hand, app: Option<App>, view: View, last: Instant }
struct Question { thread: String, /** What it's about, to find it again. */ key: String, asking: Asking, answer: Option<bool> }

/// Whose command it is.
struct Who<'a> { thread: &'a str, n: u32, access: Access, tmp: &'a Path, cancel: &'a Cancel }

fn one_line(s: &str, most: usize) -> String { let s = s.split_whitespace().collect::<Vec<_>>().join(" "); if s.chars().count() > most { s.chars().take(most - 1).chain(['…']).collect() } else { s } }
fn called(i: &Thing) -> String { let name = one_line(&i.name, 60); if name.is_empty() { format!("a {} without a name", i.role) } else { format!("“{name}”") } }
fn middle(i: &Thing) -> [f64; 2] { [i.at[0] + i.at[2] / 2.0, i.at[1] + i.at[3] / 2.0] }

impl Engine {
    /// Without this, agents can't use other apps.
    pub fn give_hands(&self, h: Arc<dyn Hands>) { let _ = self.desk.hands.set(h); }
    pub(super) fn able(&self, ask: Option<&str>) -> Able {
        let Some(h) = self.desk.hands.get() else { return Able::default() };
        // Nobody asks the system about something that's off.
        if ask.is_none() && !self.settings.hold().apps { return Able { possible: true, press: false, see: false }; }
        let able = h.able(ask);
        if self.desk.inner.hold().seats.is_empty() { h.rest(); }
        able
    }
    /// Agents hear about it only if it's of use to them.
    pub(super) fn apps_on(&self, access: Access) -> bool { access != Access::Read && self.desk.hands.get().is_some() && self.settings.hold().apps }

    fn show(&self, s: &mut Inner) {
        let ask = s.asks.iter().find(|q| q.answer.is_none()).map(|q| q.asking.clone());
        let now = Desk { hands: s.seats.iter().map(|x| Hand { app_id: x.app.as_ref().map(|a| a.id.clone()), ..x.hand.clone() }).collect(), ask, end: s.end.clone(), pace: self.settings.hold().pace };
        if now != s.shown { s.shown = now.clone(); (self.push)(Push::Desk { desk: now }); }
    }
    fn change_desk<T>(&self, f: impl FnOnce(&mut Inner) -> T) -> T {
        let mut s = self.desk.inner.hold();
        let r = f(&mut s);
        self.show(&mut s);
        self.desk.news.notify_all();
        r
    }
    fn change_hand(&self, thread: &str, f: impl FnOnce(&mut Seat)) { self.change_desk(|s| if let Some(x) = s.seats.iter_mut().find(|x| x.hand.thread == thread) { f(x); x.last = Instant::now(); }) }

    // ---- What the user does

    pub(super) fn desk_now(&self) -> Desk { self.desk.inner.hold().shown.clone() }
    pub(super) fn answer_desk(&self, id: u64, yes: bool, always: bool) -> Res<()> {
        let app = self.change_desk(|s| {
            let q = s.asks.iter_mut().find(|q| q.asking.id == id && q.answer.is_none())?;
            q.answer = Some(yes);
            // The key of a question like this is the app's id.
            let id = (yes && always && q.asking.always).then(|| q.key.clone())?;
            s.seats.iter().filter_map(|x| x.app.clone()).find(|a| a.id == id)
        });
        if let Some(a) = app {
            let mut new = self.settings();
            new.app_rules.insert(a.id, AppRule { name: a.name, leave: Leave::Allow });
            self.change_settings(new)?;
        }
        Ok(())
    }
    /// The user clicked or typed in an app. If an agent is in it, that one lets go.
    pub fn touched(&self, app: &str) {
        let mine = |x: &Seat| x.app.as_ref().is_some_and(|a| a.id == app) && x.hand.state == HandState::Working;
        if !self.desk.inner.hold().seats.iter().any(mine) { return; }
        self.change_desk(|s| for x in s.seats.iter_mut().filter(|x| mine(x)) {
            x.hand.state = HandState::Held;
            x.hand.says = format!("You have {}. I’ll wait.", x.hand.app.as_deref().unwrap_or("it"));
        });
    }
    /// Everyone in an app stops at once.
    pub fn stop_desk(&self) {
        // A part is stopped along with its team.
        let mut threads: Vec<String> = { let s = self.desk.inner.hold(); s.seats.iter().map(|x| x.hand.thread.clone()).collect() };
        if threads.is_empty() { return; }
        threads = threads.iter().map(|t| self.root(t)).collect();
        threads.sort(); threads.dedup();
        self.change_desk(|s| {
            for q in &mut s.asks { q.answer.get_or_insert(false); }
            (s.end, s.stopped) = (Some(Ended::Stopped), threads.clone());
            s.seats.clear();
        });
        for t in &threads { let _ = self.stop(t); }
        self.end_later(Duration::from_secs(20));
    }
    /// The user is done with an app, or didn't mean to stop.
    pub(super) fn carry_on(&self) -> Res<()> {
        let stopped = self.change_desk(|s| {
            for x in s.seats.iter_mut().filter(|x| x.hand.state == HandState::Held) { x.hand.state = HandState::Working; x.hand.says = "Carrying on".into(); }
            if s.end == Some(Ended::Stopped) { s.end = None; }
            std::mem::take(&mut s.stopped)
        });
        for id in stopped {
            self.settle(&id)?;
            let t = self.thread(&id)?;
            self.send(&id, Message { text: team::CARRY_ON.into(), agent: if t.auto { AUTO.into() } else { t.agent }, model: t.model, access: t.access, team: vec![], from: None })?;
        }
        Ok(())
    }
    fn end_later(&self, after: Duration) {
        let (e, end) = (self.arc(), self.desk.inner.hold().end.clone());
        std::thread::spawn(move || { std::thread::sleep(after); e.change_desk(|s| if s.end == end { s.end = None; s.stopped.clear(); }); });
    }
    pub(super) fn quiet_desk(&self) { self.change_desk(|s| { s.end = None; s.stopped.clear(); }); }

    // ---- How it begins and ends

    fn root(&self, thread: &str) -> String { self.thread(thread).ok().and_then(|t| t.part_of).unwrap_or(thread.into()) }
    /// What an agent says to the user is also what it's thinking.
    pub(super) fn thought(&self, thread: &str, text: &str) {
        if self.desk.inner.hold().seats.iter().all(|x| x.hand.thread != thread) { return; }
        let plain = text.lines().map(|l| l.trim_start_matches(['#', '>', '-', '*', ' '])).find(|l| !l.trim().is_empty()).unwrap_or_default().replace(['`', '*'], "");
        if !plain.is_empty() { self.change_hand(thread, |x| if x.hand.state == HandState::Working { x.hand.says = one_line(&plain, 160) }); }
    }
    /// The agent isn't running any more.
    pub(super) fn leave_desk(&self, thread: &str) {
        let gone = self.change_desk(|s| {
            s.asks.retain(|q| q.thread != thread);
            let i = s.seats.iter().position(|x| x.hand.thread == thread)?;
            Some((s.seats.remove(i).app, s.seats.is_empty()))
        });
        let (Some((app, last)), Some(h)) = (gone, self.desk.hands.get()) else { return };
        if let Some(a) = app { let _ = h.ask(json!({ "do": "free", "pid": a.pid, "app": a.id })); }
        if last { h.rest(); }
    }
    /// The user doesn't want this any more. Whoever is in an app gets out of it.
    pub(super) fn clear_desk(&self) {
        let all: Vec<String> = { let s = self.desk.inner.hold(); s.seats.iter().map(|x| x.hand.thread.clone()).collect() };
        for t in all { self.leave_desk(&t); }
        self.desk.inner.hold().agreed.clear();
    }
    /// The thread has finished. Says whether the island tells the user, so nothing else has to.
    pub(super) fn desk_done(&self, thread: &str, text: Option<(&str, bool)>) -> bool {
        // A team's parts are done along with it.
        let all: HashSet<String> = { let s = self.desk.inner.hold(); s.refused.iter().map(|a| a.0.clone()).collect() };
        let over: HashSet<String> = all.into_iter().filter(|t| t == thread || self.root(t) == thread).collect();
        let told = self.change_desk(|s| {
            s.refused.retain(|a| !over.contains(&a.0));
            if !s.been.remove(thread) { return false; }
            let Some((text, ok)) = text else { return false };
            s.end = Some(Ended::Done { thread: thread.into(), text: text.into(), ok });
            true
        });
        if told { self.end_later(Duration::from_secs(9)); }
        told
    }

    // ---- Waiting

    /// Wait until `ready` has something. It gets another look each time anything changes.
    fn wait_for<T>(&self, who: &Who, still: &str, mut ready: impl FnMut(&mut Inner) -> Option<Res<T>>) -> Res<T> {
        let (start, mut s): (_, MutexGuard<Inner>) = (Instant::now(), self.desk.inner.hold());
        loop {
            if who.cancel.cancelled() { return Err("Stopped.".into()); }
            let r = ready(&mut s);
            self.show(&mut s);
            if let Some(r) = r { return r; }
            if start.elapsed() > PATIENCE { return Err(format!("{still} Run the same command again to keep waiting.")); }
            s = self.desk.news.wait_timeout(s, Duration::from_millis(250)).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
    /// Ask the user, and wait for what they say.
    fn ask_user(&self, who: &Who, key: &str, title: String, text: &str, yes: &str, always: bool) -> Res<bool> {
        let about = (who.thread.to_string(), key.to_string());
        if self.desk.inner.hold().refused.contains(&about) { return Ok(false); }
        let r = self.wait_for(who, "The user hasn't answered yet.", |s| {
            if let Some(i) = s.asks.iter().position(|q| q.thread == who.thread && q.key == key) {
                let a = s.asks[i].answer?;
                s.asks.remove(i);
                if !a { s.refused.insert(about.clone()); }
                return Some(Ok(a));
            }
            let Some(seat) = s.seats.iter_mut().find(|x| x.hand.thread == who.thread) else { return Some(Err(OFF.into())) };
            seat.hand.state = HandState::Asking;
            s.next += 1;
            s.asks.push(Question { thread: who.thread.into(), key: key.into(), answer: None, asking: Asking { id: s.next, agent: seat.hand.agent.clone(), agent_name: seat.hand.agent_name.clone(), title: title.clone(), text: one_line(text, 240), yes: yes.into(), always } });
            None
        });
        if r.is_ok() { self.change_hand(who.thread, |x| x.hand.state = HandState::Working); }
        r
    }
    /// Wait for the user to be done with the app this agent is in.
    fn wait_for_user(&self, who: &Who) -> Res<()> {
        self.wait_for(who, "The user is using this app themselves right now.", |s| match s.seats.iter().find(|x| x.hand.thread == who.thread) {
            Some(x) if x.hand.state == HandState::Held => None,
            Some(_) => Some(Ok(())),
            None => Some(Err(OFF.into())),
        })
    }

    // ---- What agents do

    /// The other end of `orson-apps`, for one thread.
    pub(super) fn answer_apps(&self, thread: &str, n: u32, access: Access, tmp: &Path, cancel: &Cancel, conn: UnixStream) -> std::io::Result<()> {
        conn.set_nonblocking(false)?;
        let mut line = String::new();
        BufReader::new(conn.try_clone()?.take(50_000)).read_line(&mut line)?;
        let args: Vec<String> = serde_json::from_str::<Value>(&line).ok().and_then(|v| serde_json::from_value(v["args"].clone()).ok()).unwrap_or_default();
        let r = self.use_apps(&Who { thread, n, access, tmp, cancel }, &args.iter().map(String::as_str).collect::<Vec<_>>());
        writeln!(&conn, "{}", json!({ "ok": r.is_ok(), "out": r.unwrap_or_else(|e| e) }))
    }
    fn hands(&self) -> Res<&Arc<dyn Hands>> {
        if !self.settings.hold().apps { return Err(OFF.into()); }
        let h = self.desk.hands.get().ok_or("Orson can't use other apps on this system.")?;
        if !h.able(None).press { return Err("The system doesn't let Orson use other apps yet. Tell the user to finish turning it on in Orson's settings, under Your apps.".into()); }
        Ok(h)
    }
    fn sit_down(&self, who: &Who) -> Res<()> {
        let t = self.thread(who.thread)?;
        let root = t.part_of.clone().unwrap_or(t.id.clone());
        self.change_desk(|s| {
            s.end = None;
            s.been.insert(root);
            if s.seats.iter().any(|x| x.hand.thread == who.thread) { return; }
            s.seats.push(Seat { hand: Hand { thread: who.thread.into(), agent: t.agent, agent_name: t.agent_name, app: None, app_id: None, says: "Having a look".into(), at: None, hits: 0, state: HandState::Working }, app: None, view: View::default(), last: Instant::now() });
        });
        Ok(())
    }
    /// Get an app to itself, if it may.
    fn take(&self, who: &Who, app: &App) -> Res<()> {
        if let Some(why) = apps::closed(app, who.access) { return Err(why); }
        self.wait_for_user(who)?;
        let old = { let s = self.desk.inner.hold(); s.seats.iter().find(|x| x.hand.thread == who.thread).and_then(|x| x.app.clone()) };
        // One at a time, or two could wait for each other's forever.
        if let Some(o) = old.filter(|o| o.id != app.id) { let _ = self.hands()?.ask(json!({ "do": "free", "pid": o.pid, "app": o.id })); }
        let name = app.name.clone();
        self.wait_for(who, &format!("Another agent is still in {name}."), |s| {
            let busy = s.seats.iter().find(|x| x.hand.thread != who.thread && x.app.as_ref().is_some_and(|a| a.id == app.id) && (x.hand.state != HandState::Working || x.last.elapsed() < IDLE)).map(|x| x.hand.agent_name.clone());
            // Whoever left it alone for this long has to look again anyway.
            if busy.is_none() { for x in s.seats.iter_mut().filter(|x| x.hand.thread != who.thread && x.app.as_ref().is_some_and(|a| a.id == app.id)) { (x.app, x.hand.app, x.hand.at, x.view) = (None, None, None, View::default()); } }
            let Some(me) = s.seats.iter_mut().find(|x| x.hand.thread == who.thread) else { return Some(Err(OFF.into())) };
            if let Some(other) = busy {
                (me.hand.state, me.hand.says, me.app, me.hand.at) = (HandState::Waiting, format!("Waiting for {other} to finish in {name}"), None, None);
                return None;
            }
            if me.app.as_ref().is_none_or(|a| a.id != app.id) { (me.view, me.hand.at) = (View::default(), None); }
            (me.hand.state, me.hand.app, me.app, me.last) = (HandState::Working, Some(name.clone()), Some(app.clone()), Instant::now());
            Some(Ok(()))
        })?;
        let rule = self.settings.hold().app_rules.get(&app.id).map_or(Leave::Ask, |r| r.leave);
        let agreed = (who.thread.to_string(), app.id.clone());
        let no = |why: String| { self.change_hand(who.thread, |x| (x.app, x.hand.app) = (None, None)); Err(why) };
        if rule == Leave::Never { return no(format!("The user doesn't let agents use {name}.")); }
        if rule == Leave::Allow || self.desk.inner.hold().agreed.contains(&agreed) { return Ok(()); }
        let by = self.thread(who.thread)?.agent_name;
        if !self.ask_user(who, &app.id, format!("Let {by} use {name}?"), "It will see what’s in its window, and click and type there.", "Allow", true)? { return no(format!("The user said no to you using {name}. Go on without it.")); }
        self.change_desk(|s| s.agreed.insert(agreed));
        Ok(())
    }
    /// The app this agent is in, and what it last saw there.
    fn in_app(&self, who: &Who) -> Res<(App, View)> {
        self.wait_for_user(who)?;
        let s = self.desk.inner.hold();
        s.seats.iter().find(|x| x.hand.thread == who.thread).and_then(|x| Some((x.app.clone()?, x.view.clone()))).ok_or("You aren't in an app. Run: orson-apps see <app>".into())
    }
    fn thing(&self, v: &View, n: &str) -> Res<Thing> {
        let k: u32 = n.trim_matches(['[', ']', '#']).parse().map_err(|_| format!("Use a number from the list, not {n:?}"))?;
        v.items.iter().find(|i| i.n == k && k > 0).cloned().ok_or(format!("There's no [{k}] in what you last saw. Look again with: orson-apps see <app>"))
    }
    /// With `before`, only what's different from that if it's a lot.
    fn look(&self, who: &Who, app: &App, picture: bool, before: Option<&View>) -> Res<String> {
        let file = who.tmp.join("window.png");
        let _ = std::fs::remove_file(&file);
        let mut ask = json!({ "do": "look", "pid": app.pid, "app": app.id });
        if picture { ask["picture"] = json!(file); }
        let v: View = serde_json::from_value(self.hands()?.ask(ask)?).map_err(|e| e.to_string())?;
        self.change_hand(who.thread, |x| x.view = v.clone());
        let mut out = apps::written(app, &v, file.is_file().then(|| file.to_string_lossy()).as_deref());
        if v.items.len() > apps::LONG {
            let all = who.tmp.join("window.txt");
            // A link left there by the agent could point at anything.
            let _ = std::fs::remove_file(&all);
            let kept = std::fs::OpenOptions::new().write(true).create_new(true).open(&all).and_then(|mut f| std::io::Write::write_all(&mut f, out.as_bytes())).is_ok();
            if kept && let Some(short) = before.and_then(|b| apps::changed(app, b, &v, &all.to_string_lossy())) { out = short; }
        }
        if picture && !file.is_file() { out += "There's no picture, because the user hasn't allowed Orson to take any.\n"; }
        Ok(out)
    }
    /// Move this agent's cursor there, and give the user time to follow it.
    fn point(&self, who: &Who, to: Option<[f64; 2]>, says: &str) {
        self.change_hand(who.thread, |x| { if to.is_some() { x.hand.at = to; } x.hand.says = one_line(says, 160); });
        if to.is_none() { return; }
        std::thread::sleep(Duration::from_millis(match self.settings.hold().pace { Pace::Slow => 1_100, Pace::Even => 560, Pace::Fast => 120 }));
    }
    fn did(&self, who: &Who, app: &App, what: String, why: &str) { self.log(who.thread, who.n, Kind::App, Some(format!("{} · {what}", app.name)), why, Some(true)); }
    /// Do something in the app and see what came of it. The user may have stepped in since the last look at that.
    fn act(&self, who: &Who, app: &App, what: Value) -> Res<String> {
        self.wait_for_user(who)?;
        if who.cancel.cancelled() { return Err("Stopped.".into()); }
        let before = self.desk.inner.hold().seats.iter().find(|x| x.hand.thread == who.thread).map(|x| x.view.clone());
        let note = self.hands()?.ask(what)?;
        std::thread::sleep(Duration::from_millis(if cfg!(test) { 1 } else { 350 }));
        let out = self.look(who, app, false, before.as_ref())?;
        Ok(match note["note"].as_str() { Some(n) => format!("{n}\n\n{out}"), None => out })
    }

    fn use_apps(&self, who: &Who, args: &[&str]) -> Res<String> {
        let hands = self.hands()?;
        let bad = || Err("That's not how it works. Run orson-apps on its own to see how.".to_string());
        let known = |v: Value| serde_json::from_value::<App>(v).map_err(|e| e.to_string());
        let Some((what, rest)) = args.split_first() else { return bad() };
        self.sit_down(who)?;
        match (*what, rest) {
            ("list", _) => {
                let open: Vec<App> = serde_json::from_value(hands.ask(json!({ "do": "apps" }))?).map_err(|e| e.to_string())?;
                let rules = self.settings.hold().app_rules.clone();
                Ok(open.iter().map(|a| format!("{}{}\n", a.name, if apps::closed(a, who.access).is_some() || rules.get(&a.id).is_some_and(|r| r.leave == Leave::Never) { " (closed to you)" } else { "" })).collect())
            }
            ("open", [first, ..]) => {
                let to = rest.join(" ");
                let url = first.starts_with("http://") || first.starts_with("https://");
                // A file would open in whatever runs it.
                if !url && (to.contains("://") || to.starts_with(['/', '~', '.', '-'])) { return Err("Give the name of an app, or a web address that starts with http:// or https://.".into()); }
                if url && (rest.len() > 1 || first.contains(char::is_control)) { return Err("That isn't a web address.".into()); }
                let mut app = known(hands.ask(if url { json!({ "do": "browser" }) } else { json!({ "do": "find", "name": to }) })?)?;
                if [&self.data_dir, who.tmp].iter().any(|d| Path::new(&app.path).starts_with(d)) { return Err("That program was made in a thread, so it only runs in one.".into()); }
                self.take(who, &app)?;
                self.point(who, None, &format!("Opening {}", if url { first } else { app.name.as_str() }));
                let r = hands.ask(json!({ "do": "open", "app": app.id, "path": app.path, "url": url.then_some(first) }))?;
                app.pid = r["pid"].as_i64().unwrap_or(0) as i32;
                self.change_hand(who.thread, |x| x.app = Some(app.clone()));
                self.did(who, &app, if url { format!("opened {first}") } else { "opened it".into() }, "");
                self.look(who, &app, false, None)
            }
            ("see", [_, ..]) => {
                let picture = rest.len() > 1 && rest.last().is_some_and(|x| x.trim_start_matches('-') == "picture");
                let name = rest[..rest.len() - usize::from(picture)].join(" ");
                let app = known(hands.ask(json!({ "do": "find", "name": name }))?)?;
                if app.pid == 0 { return Err(format!("{} isn't open. Run: orson-apps open {}", app.name, app.name)); }
                self.take(who, &app)?;
                self.point(who, None, &format!("Looking at {}", app.name));
                self.look(who, &app, picture, None)
            }
            ("press", [n, why @ ..]) => {
                let ((app, view), why) = (self.in_app(who)?, why.join(" "));
                let i = self.thing(&view, n)?;
                if i.off { return Err(format!("{} is greyed out.", called(&i))); }
                if view.files && !i.name.eq_ignore_ascii_case("cancel") { return Err("The user has to pick the file. Tell them which one, or press Cancel.".into()); }
                if why.trim().is_empty() { return Err(format!("Say what it does, for the user: orson-apps press {n} '<what for>'")); }
                self.point(who, Some(middle(&i)), &why);
                if apps::asks_first(&app, &view, &i, &why) && !self.ask_user(who, &format!("press {} {}", i.role, i.name), format!("Press {} in {}?", called(&i), app.name), &why, "Go ahead", false)? { return Err(NO.into()); }
                self.wait_for_user(who)?;
                self.change_hand(who.thread, |x| x.hand.hits += 1);
                // By now it could be a different button. The name has to be the one that was agreed to.
                let out = self.act(who, &app, json!({ "do": "press", "pid": app.pid, "n": i.n, "role": i.role, "name": i.name }))?;
                self.did(who, &app, format!("pressed {}", called(&i)), &why);
                Ok(out)
            }
            ("type", [n, text @ ..]) if !text.is_empty() => {
                let ((app, view), text) = (self.in_app(who)?, text.join(" "));
                let i = self.thing(&view, n)?;
                if text.len() > 20_000 { return Err("That's too much to type.".into()); }
                if view.files { return Err("The user has to pick the file. Tell them which one, or press Cancel.".into()); }
                if let Some(why) = apps::untypable(&app, &i, &text) {
                    self.point(who, Some(middle(&i)), &format!("{} is for you to fill in", called(&i)));
                    return Err(why);
                }
                self.point(who, Some(middle(&i)), &format!("Typing in {}", called(&i)));
                self.wait_for_user(who)?;
                self.change_hand(who.thread, |x| x.hand.hits += 1);
                let out = self.act(who, &app, json!({ "do": "type", "pid": app.pid, "n": i.n, "role": i.role, "name": i.name, "text": text }))?;
                self.did(who, &app, format!("typed in {}", called(&i)), &text);
                Ok(out)
            }
            ("key", [k, why @ ..]) => {
                let ((app, view), k, why) = (self.in_app(who)?, apps::key(k)?, why.join(" "));
                if view.files && k != "escape" { return Err("The user has to pick the file. Tell them which one, or press escape.".into()); }
                self.point(who, None, if why.is_empty() { "Pressing a key" } else { &why });
                let in_it = view.items.iter().find(|i| i.focused).map(|i| i.value.clone()).filter(|v| !v.trim().is_empty());
                if apps::key_asks_first(&app, &view, &k, &why) && !self.ask_user(who, &format!("key {k} {}", in_it.as_deref().unwrap_or_default()), format!("Press {k} in {}?", app.name), &in_it.map_or(why.clone(), |v| format!("“{}”", one_line(&v, 200))), "Go ahead", false)? { return Err(NO.into()); }
                let out = self.act(who, &app, json!({ "do": "key", "pid": app.pid, "key": k }))?;
                self.did(who, &app, format!("pressed {k}"), &why);
                Ok(out)
            }
            ("scroll", [way @ ("up" | "down"), n @ ..]) => {
                let (app, view) = self.in_app(who)?;
                let i = n.first().map(|n| self.thing(&view, n)).transpose()?;
                self.point(who, i.as_ref().map(middle), &format!("Scrolling {way}"));
                let key = json!({ "do": "key", "pid": app.pid, "key": if *way == "up" { "pageup" } else { "pagedown" } });
                if i.is_none() && apps::pages_by_key(&app) { return self.act(who, &app, key); }
                match self.act(who, &app, json!({ "do": "scroll", "pid": app.pid, "n": i.map_or(0, |i| i.n), "way": way })) {
                    Err(e) if e.starts_with("Nothing in this window scrolls") => self.act(who, &app, key),
                    r => r,
                }
            }
            ("menu", [path, why @ ..]) => {
                let ((app, view), why) = (self.in_app(who)?, why.join(" "));
                if apps::menu_closed(&app, path) { return Err("That menu is closed to agents.".into()); }
                if view.files { return Err("Finish with the file first. The user has to pick it, or press Cancel.".into()); }
                self.point(who, None, if why.is_empty() { path } else { &why });
                let last = Thing { role: "menu item".into(), name: path.rsplit('>').next().unwrap_or_default().trim().into(), ..Thing::default() };
                if apps::asks_first(&app, &view, &last, &why) && !self.ask_user(who, &format!("menu {path}"), format!("Choose {} in {}?", called(&last), app.name), if why.is_empty() { path } else { &why }, "Go ahead", false)? { return Err(NO.into()); }
                let out = self.act(who, &app, json!({ "do": "menu", "pid": app.pid, "path": path.split('>').map(str::trim).collect::<Vec<_>>() }))?;
                self.did(who, &app, format!("chose {path}"), &why);
                Ok(out)
            }
            ("say", [_, ..]) => { self.change_hand(who.thread, |x| x.hand.says = one_line(&rest.join(" "), 160)); Ok("Shown.".into()) }
            ("done", _) => { self.leave_desk(who.thread); Ok("Others can use it now.".into()) }
            _ => bad(),
        }
    }
}
const OFF: &str = "The user has turned this off.";
const NO: &str = "The user said no to this. Don't try it another way. Carry on without it, or finish and say what's left.";
