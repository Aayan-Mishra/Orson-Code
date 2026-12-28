//! Commands that do one thing and exit.

use crate::base::*;
use crate::chat;
use crate::host::{self, Res};
use crate::line;
use crate::text::*;
use crate::tty;
use orson::link::News;
use orson::types::*;
use serde_json::{Value, json};
use std::io::{IsTerminal, Read, Write};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// Printing into a pipe that was closed, like that of `head`, is no reason to crash.
fn show(l: &[Line]) { let plain = tty::plain(); let mut o = std::io::stdout().lock(); for l in l { if writeln!(o, "{}", paint(l, plain)).is_err() { return; } } }
fn open() -> Res<(Base, Sender<News>, Receiver<News>)> { let (tx, rx) = channel(); let to = tx.clone(); Ok((Base::open(move |n| { let _ = to.send(n); }, false)?, tx, rx)) }

/// Takes in what the engine says until `done`, or it takes too long.
fn until(b: &mut Base, rx: &Receiver<News>, secs: u64, done: impl Fn(&Base) -> bool) -> bool {
    let start = Instant::now();
    while !done(b) && start.elapsed() < Duration::from_secs(secs) { if let Ok(News::Push(p)) = rx.recv_timeout(Duration::from_millis(100)) { b.take(&p); } }
    done(b)
}
/// Look at everything again, since it may have changed since the app was opened.
fn look(b: &mut Base, rx: &Receiver<News>) -> Res<Machine> {
    b.machine = None;
    b.call::<Value>("refresh", json!({ "installed": true }))?;
    if !until(b, rx, 60, |b| b.machine.is_some()) { return Err("Looking for agents took too long. Try again.".into()); }
    b.machine.clone().ok_or_else(|| "Looking for agents failed".into())
}

/// The version alone. Some programs say their name with it, before or after.
fn number(said: &str) -> &str {
    let mut words = said.split_whitespace().map(|w| w.trim_start_matches('v'));
    words.find(|w| w.starts_with(|c: char| c.is_ascii_digit())).unwrap_or(said)
}

pub fn agents() -> Res<i32> {
    let (mut b, _tx, rx) = open()?;
    let m = look(&mut b, &rx)?;
    let row = |name: &str, state: Span, rest: Line| [line![pad(name, 14)], vec![Span(pad(&state.0, 10), state.1)], rest].concat();
    let mut l: Vec<Line> = m.agents.iter().map(|a| {
        let does = a.fix.as_ref().map(|f| line![format!("orson setup {}", a.id), DIM if f.command.is_none() { "  by hand" } else { "" }]);
        match a.fix.as_ref().map(|f| f.need) {
            _ if a.ready => row(&a.name, Span("ready".into(), PLAIN), line![if a.id == "local" { a.models.iter().filter(|m| *m != "default").cloned().collect::<Vec<_>>().join(", ") } else { a.version.as_deref().map(number).unwrap_or_default().to_string() }]),
            Some(Need::Install) => row(&a.name, Span("missing".into(), DIM), does.unwrap_or_default()),
            Some(n) => row(&a.name, Span(match n { Need::SignIn => "sign in", Need::Update => "update", _ => "start" }.into(), AMBER), does.unwrap_or_default()),
            None => row(&a.name, Span("not ready".into(), AMBER), line![DIM a.reason.clone().unwrap_or_default()]),
        }
    }).collect();
    let what = if m.vm.is_vm { "Test VMs" } else { "Containers" };
    l.push(if m.vm.ready { row(what, Span("ready".into(), PLAIN), line![m.vm.name.unwrap_or_default()]) } else if m.vm.fix.is_some() { row("Test VMs", Span("missing".into(), DIM), line!["orson setup vm"]) } else { row("Test VMs", Span("none".into(), DIM), line![DIM m.vm.reason.unwrap_or_default()]) });
    show(&l);
    Ok(0)
}

pub fn setup(what: Option<&str>, yes: bool) -> Res<i32> {
    let what = what.ok_or("Which one? For example: orson setup claude")?;
    let (mut b, _tx, rx) = open()?;
    let m = look(&mut b, &rx)?;
    let vm = what.eq_ignore_ascii_case("vm") || what.eq_ignore_ascii_case("vms");
    let state = |b: &Base, id: &str, m: &Machine| if vm { (m.vm.name.clone().unwrap_or("Test VMs".into()), m.vm.ready, m.vm.fix.clone(), m.vm.reason.clone()) } else { let a = m.agents.iter().find(|a| a.id == id); (b.name(id), a.is_some_and(|a| a.ready), a.and_then(|a| a.fix.clone()), a.and_then(|a| a.reason.clone())) };
    let id = if vm { "vm".into() } else { b.member(what)?.agent };
    let (name, ready, fix, reason) = state(&b, &id, &m);
    if id == AUTO { return Err("Auto uses the agents you have. Set up one of those.".into()); }
    if ready { show(&[line![GREEN "✓ ", format!("{name} is ready")]]); return Ok(0); }
    let Some(fix) = fix else { return Err(reason.unwrap_or(format!("Orson doesn’t know how to set up {name}"))) };
    let Some(cmd) = fix.command else { return Err(format!("{name} has to be set up by hand. This page says how: {}", fix.page.unwrap_or_default())) };
    show(&[line![match fix.need { Need::Install => format!("{name} isn’t installed. This is its maker’s command:"), Need::SignIn => format!("{name} needs you to sign in, with its own command:"), Need::Update => format!("{name} needs an update, with its own command:"), Need::Start => format!("{name} isn’t running. This starts it:") }], line![], line!["  ", BOLD &cmd], line![]]);
    if !yes && !(std::io::stdin().is_terminal() && chat::yes("Run it?")) { return Err("Nothing was changed.".into()); }
    let ran = shell(&cmd);
    let m = look(&mut b, &rx)?;
    let (_, ready, left, reason) = state(&b, &id, &m);
    match left {
        _ if ready => { show(&[line![], line![GREEN "✓ ", format!("{name} is ready")]]); Ok(0) }
        Some(f) if f.need != fix.need => { show(&[line![], line![GREEN "✓ ", "That worked. One more step: ", BOLD format!("orson setup {id}")]]); Ok(0) }
        _ => Err(if ran { reason.unwrap_or(format!("It finished, but {name} still isn’t ready")) } else { "That didn’t finish. What it said is above.".into() }),
    }
}
/// In an empty folder, since some agents ask about the folder they're opened in.
pub fn shell(cmd: &str) -> bool {
    let dir = host::data().map(|d| d.join("setup")).ok().filter(|d| std::fs::create_dir_all(d).is_ok()).unwrap_or("/".into());
    orson::os::command(&if cfg!(windows) { orson::os::makers_shell(cmd) } else { orson::os::shell(cmd) }).current_dir(dir).status().is_ok_and(|s| s.success())
}

fn latest(b: &Base, id: Option<&str>) -> Res<Thread> {
    if let Some(id) = id { return b.find(id).cloned(); }
    let p = b.here().ok_or("This folder isn’t one of Orson’s projects yet")?;
    b.list(&p.id).first().map(|t| (*t).clone()).ok_or_else(|| "There are no threads here yet".into())
}
/// Enough of an id to tell it from the others.
fn brief<'a>(b: &Base, id: &'a str) -> &'a str { (4..id.len()).find(|n| b.threads.keys().filter(|k| k.starts_with(&id[..*n])).count() == 1).map_or(id, |n| &id[..n]) }

pub fn threads() -> Res<i32> {
    let (b, ..) = open()?;
    let here = b.here();
    let l: Vec<&Thread> = match &here { Some(p) => b.list(&p.id), None => { let mut l: Vec<&Thread> = b.projects.iter().flat_map(|p| b.list(&p.id)).collect(); l.sort_by_key(|t| std::cmp::Reverse(t.updated_at)); l } };
    if l.is_empty() { eprintln!("There are no threads here yet."); return Ok(0); }
    let room = tty::size().0.saturating_sub(36).clamp(16, 56).min(l.iter().map(|t| width(&t.title)).max().unwrap_or(16).max(16));
    let who = |t: &Thread| if t.agent == AUTO { "Auto".into() } else { t.agent_name.clone() };
    show(&l.iter().map(|t| {
        let mut l = [mark(t), line![format!(" {}  {}  ", brief(&b, &t.id), pad(&t.title, room)), DIM pad(&who(t), 13), DIM " ", DIM if t.status == Status::Idle { ago(now() - t.updated_at) } else { "working".into() }]].concat();
        if here.is_none() { l.push(Span(format!("  {}", b.projects.iter().find(|p| p.id == t.project_id).map_or("", |p| &p.name)), DIM)); }
        l
    }).collect::<Vec<_>>());
    Ok(0)
}
pub fn diff(id: Option<&str>) -> Res<i32> {
    let (b, ..) = open()?;
    let t = latest(&b, id)?;
    let d: String = b.call("diff", json!({ "thread": t.id, "turn": null }))?;
    if d.trim().is_empty() { eprintln!("{} hasn’t changed anything.", t.title); return Ok(0); }
    // Piped somewhere, it stays something Git understands.
    if std::io::stdout().is_terminal() { show(&crate::text::diff(&d)); } else { let _ = std::io::stdout().write_all(d.as_bytes()); }
    Ok(0)
}
pub fn apply(id: Option<&str>) -> Res<i32> {
    let (b, ..) = open()?;
    let t = latest(&b, id)?;
    b.call::<Value>("apply", json!({ "thread": t.id }))?;
    let path = b.projects.iter().find(|p| p.id == t.project_id).map(|p| tilde(&p.path)).unwrap_or_default();
    show(&[line![GREEN "✓ ", chat::applied(t.files.len(), &path)]]);
    Ok(0)
}
pub fn undo(id: Option<&str>) -> Res<i32> {
    let (b, ..) = open()?;
    let t = latest(&b, id)?;
    let x = t.turns.iter().rev().find(|x| !x.undone).ok_or("There’s nothing left to undo")?;
    b.call::<Value>("undo", json!({ "thread": t.id, "turn": x.n }))?;
    show(&[line![GREEN "✓ ", format!("“{}” is undone", cut_to(x.prompt.lines().next().unwrap_or_default(), 60))]]);
    Ok(0)
}
pub fn stop(id: Option<&str>) -> Res<i32> {
    let (b, ..) = open()?;
    let t = latest(&b, id)?;
    if t.status == Status::Idle { eprintln!("{} isn’t running.", t.title); return Ok(0); }
    b.call::<Value>("stop", json!({ "thread": t.id }))?;
    show(&[line![GREEN "✓ ", format!("{} is stopped", t.title)]]);
    Ok(0)
}

/// `orson -p`: the answer goes to stdout and everything else to stderr, for scripts.
pub fn print(w: &Wishes, text: Option<String>, resume: Option<Option<String>>) -> Res<i32> {
    let mut piped = String::new();
    if !std::io::stdin().is_terminal() { let _ = std::io::stdin().read_to_string(&mut piped); }
    let text = match (text, piped.trim()) { (Some(t), "") => t, (Some(t), p) => format!("{t}\n\n{p}"), (None, "") => return Err("What’s the question? orson -p \"why does this fail?\"".into()), (None, p) => p.into() };
    let (mut b, tx, rx) = open()?;
    let p = match b.here() { Some(p) => p, None => b.call::<Project>("addProject", json!({ "path": std::env::current_dir().map_err(|e| e.to_string())?, "init": false })).map_err(|e| if e == "not-git" { "This folder doesn’t use Git yet, or has no commits. Run orson here once to set it up.".into() } else { e })? };
    if !w.who.is_empty() && b.machine.is_none() { until(&mut b, &rx, 40, |b| b.machine.is_some()); }
    let on = match &resume { Some(id) => Some(match id { Some(id) => b.find(id)?.clone(), None => latest(&b, None)? }), None => None };
    let who = if !w.who.is_empty() { w.who.iter().map(|x| b.member(x)).collect::<Res<Vec<_>>>()? } else { on.as_ref().map_or_else(|| b.usual(&p.id), team_of) };
    let m = message(&text, &who, w.access.or(on.as_ref().map(|t| t.access)).unwrap_or(b.settings.access));
    // Whoever stops this wants the agent to stop too.
    tty::end_on_ctrl_c();
    let (id, before) = match on {
        Some(t) => { b.call::<Value>("send", json!({ "thread": t.id, "message": m }))?; (t.id, t.turns.last().map_or(0, |x| x.n)) }
        None => {
            let mut a = json!({ "project": p.id, "message": m, "place": if w.here { Place::Here } else { Place::Worktree } });
            if w.untested { a["check"] = json!(Check { cmd: String::new(), run_in: RunIn::Host, tries: 0 }); }
            let t: Thread = b.call("newThread", a)?;
            let id = t.id.clone();
            b.threads.insert(id.clone(), t);
            (id, 0)
        }
    };
    let over = |b: &Base| b.threads.get(&id).is_none_or(|t| t.status == Status::Idle && t.queue.is_empty() && t.turns.last().is_some_and(|x| x.n > before && x.ended_at.is_some()));
    while !over(&b) {
        if tty::END.load(Ordering::SeqCst) { let _ = b.call::<Value>("stop", json!({ "thread": id })); return Ok(130); }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(News::Push(p)) => b.take(&p),
            Ok(News::Gone { moving }) => { let to = tx.clone(); b = Base::open(move |n| { let _ = to.send(n); }, moving)?; }
            Err(_) => {}
        }
    }
    let t = b.threads.get(&id).ok_or("The thread was deleted")?.clone();
    let events: Vec<Event> = b.call("events", json!({ "thread": id }))?;
    // It's been read here, so it isn't news in the app.
    let _ = b.call::<Value>("seen", json!({ "thread": id }));
    let mine: Vec<Event> = events.into_iter().filter(|e| e.turn > before).collect();
    let said = answer(&mine);
    if !said.is_empty() { let said: String = said.chars().filter(|c| matches!(c, '\n' | '\t') || !c.is_control()).collect(); let _ = writeln!(std::io::stdout(), "{said}"); }
    let new: Vec<&Turn> = t.turns.iter().filter(|x| x.n > before).collect();
    for e in mine.iter().filter(|e| e.kind == Kind::Error) { eprintln!("{}", e.body); }
    let last = new.last().ok_or("Nothing came back")?;
    if last.outcome == Some(Outcome::Error) && !mine.iter().any(|e| e.kind == Kind::Error) { eprintln!("{}", last.error.as_deref().unwrap_or("The agent stopped with an error")); }
    if last.passed == Some(false) { eprintln!("{} still fails", t.check.cmd); }
    let files = new.iter().map(|x| x.files.len()).max().unwrap_or(0);
    if files > 0 && t.place != Place::Here { eprintln!("{} changed in a copy. To put them in your folder: orson apply {}", plural(files, "file"), brief(&b, &id)); }
    Ok(if last.outcome == Some(Outcome::Done) && last.passed != Some(false) { 0 } else { 1 })
}

#[cfg(test)]
mod tests {
    #[test]
    fn versions_come_without_the_name() {
        for (said, version) in [("2.1.358 (Claude Code)", "2.1.358"), ("codex-cli 0.180.0", "0.180.0"), ("v1.6.4", "1.6.4"), ("nightly", "nightly")] { assert_eq!(super::number(said), version); }
    }
}
