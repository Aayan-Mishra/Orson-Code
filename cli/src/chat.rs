//! `orson` on its own: a conversation in the terminal.

use crate::base::*;
use crate::host::Res;
use crate::line;
use crate::menu::{Input, Item, Menu, What};
use crate::text::*;
use crate::tty::{self, Key, Screen};
use orson::link::News;
use orson::types::*;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

pub const COMMANDS: &[(&str, &str)] = &[
    ("agent", "Choose who works on it, alone or as a team"), ("access", "Choose what agents may do"), ("test", "What has to pass after every change, like /test npm test"),
    ("diff", "Look at the changes"), ("apply", "Put the changes in your folder"), ("undo", "Take back what the last message changed"),
    ("commit", "Commit the changes to a branch"), ("push", "Push that branch"), ("pr", "Commit, push and open a pull request"),
    ("memory", "What agents know about this project, and what they suggest"), ("threads", "Pick up another thread"), ("new", "Start a new thread"), ("stop", "Stop the agent"), ("help", "Keys and commands"), ("quit", "Leave. Agents finish what they’re doing"),
];
const SPIN: &[char] = &['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];

type Then = Box<dyn FnOnce(&mut Chat) + Send>;
enum Msg { Key(Key), News(News), Then(Then) }
/// What was printed last. Steps go right under each other, anything else gets a line in between.
#[derive(Clone, Copy, PartialEq)]
enum Block { None, Steps, Other }

pub struct Chat {
    b: Base,
    p: Project,
    /// None until the first message.
    id: Option<String>,
    who: Vec<Member>,
    access: Access,
    here: bool,
    /// The check for a new thread. None is the project's own.
    check: Option<String>,
    screen: Screen,
    above: Vec<Line>,
    last: Block,
    input: Input,
    menu: Option<Menu>,
    /// Suggestions for notes that have been on the screen, by the number they had.
    shown: Vec<String>,
    /// What the agent is writing right now.
    live: String,
    /// Events and ends of turns that are on the screen already.
    told: HashSet<i64>,
    ended: HashSet<u32>,
    /// The turn whose agent was named last.
    named: u32,
    /// Something that takes a moment, in words.
    job: Option<(&'static str, Instant)>,
    hint: Option<(String, Instant)>,
    files: Option<Vec<String>>,
    standings: Vec<Standing>,
    explained: bool,
    leaving: Option<Instant>,
    tx: Sender<Msg>,
}

/// Runs until the user leaves. `resume` is the thread to go on with.
pub fn run(wishes: &Wishes, first: Option<String>, resume: Option<Option<String>>) -> Res<i32> {
    let (tx, rx) = channel();
    let mut b = Base::open(listen(&tx), false)?;
    let p = project(&mut b)?;
    let resumed = match resume { Some(Some(id)) => Some(b.find(&id)?.clone()), Some(None) => Some((*b.list(&p.id).first().ok_or("There's no thread here to go on with yet")?).clone()), None => None };
    if !wishes.who.is_empty() && b.machine.is_none() { wait_for_agents(&mut b, &rx); }
    let who = if wishes.who.is_empty() { b.usual(&p.id) } else { wishes.who.iter().map(|w| b.member(w)).collect::<Res<Vec<_>>>()? };
    let access = wishes.access.unwrap_or(b.settings.access);
    let mut c = Chat { b, p, id: None, who, access, here: wishes.here, check: wishes.untested.then(String::new), screen: Screen::new(), above: vec![], last: Block::None, input: Input::default(), menu: None, shown: vec![], live: String::new(),
        told: HashSet::new(), ended: HashSet::new(), named: 0, job: None, hint: None, files: None, standings: vec![], explained: false, leaving: None, tx: tx.clone() };
    tty::tidy_up();
    c.welcome(resumed.is_none());
    if let Some(t) = resumed { let (w, a) = (c.who.clone(), c.access); c.open(&t.id); if !wishes.who.is_empty() { c.who = w; } if wishes.access.is_some() { c.access = a; } }
    c.remember();
    tty::raw(true);
    std::thread::spawn(move || tty::read_keys(|k| tx.send(Msg::Key(k)).is_ok()));
    if let Some(t) = first { c.submit(t); }
    c.work(&rx);
    c.menu = None;
    c.flush();
    c.screen.clear();
    tty::raw(false);
    if let Some(t) = c.thread() {
        if t.status != Status::Idle { println!("\n  {} works on. orson -c brings you back.\n", c.b.name(&t.agent)); }
        else { println!("\n  Go on with this any time: orson -c\n"); }
    }
    Ok(0)
}
fn listen(tx: &Sender<Msg>) -> impl Fn(News) + Send + Clone + 'static { let tx = tx.clone(); move |n| { let _ = tx.send(Msg::News(n)); } }
/// Keeps what else comes in, except for keys, which nobody reads yet.
fn wait_for_agents(b: &mut Base, rx: &Receiver<Msg>) {
    let start = Instant::now();
    while b.machine.is_none() && start.elapsed() < Duration::from_secs(40) { if let Ok(Msg::News(News::Push(p))) = rx.recv_timeout(Duration::from_millis(200)) { b.take(&p); } }
}
/// The project this folder is in. New ones are added, and get Git if the user wants.
fn project(b: &mut Base) -> Res<Project> {
    if let Some(p) = b.here() { return Ok(p); }
    let dir = std::env::current_dir().map_err(|_| "This folder doesn't exist anymore")?;
    if dir == orson::os::home() { return Err("This is your home folder. Go to a project first, then run orson there.".into()); }
    let add = |init: bool| b.call::<Project>("addProject", json!({ "path": dir, "init": init }));
    match add(false) {
        Err(e) if e == "not-git" => {
            println!("\n  {} doesn’t use Git yet, or has no commits. Orson needs it, so that every thread can work in its own copy.", tilde(&dir.to_string_lossy()));
            if !yes("  Set it up, with a first commit of what’s here now?") { return Err("Nothing was changed.".into()); }
            add(true)
        }
        r => r,
    }
}
/// Asks before the terminal is taken over.
pub fn yes(question: &str) -> bool {
    use std::io::Write;
    print!("{question} [y/N] "); let _ = std::io::stdout().flush();
    let mut s = String::new();
    std::io::stdin().read_line(&mut s).is_ok() && matches!(s.trim().to_lowercase().as_str(), "y" | "yes")
}

impl Chat {
    fn thread(&self) -> Option<&Thread> { self.b.threads.get(self.id.as_ref()?) }
    fn busy(&self) -> bool { self.thread().is_some_and(|t| t.status != Status::Idle) }

    // ---- What's printed for good

    fn put(&mut self, kind: Block, lines: Vec<Line>) {
        if self.last != Block::None && (kind != self.last || kind != Block::Steps) { self.above.push(vec![]); }
        self.above.extend(lines);
        self.last = kind;
    }
    fn say(&mut self, l: Line) { let l = wrap(&l, self.most(), 2); self.put(Block::Other, l); }
    fn fail(&mut self, e: &str) { let l = e.lines().enumerate().map(|(i, l)| if i == 0 { line!["  ", RED "✗ ", l] } else { line!["    ", DIM l] }).flat_map(|l| wrap(&l, self.most(), 4)).collect(); self.put(Block::Other, l); }
    fn done(&mut self, what: &str) { self.say(line!["  ", GREEN "✓ ", what]); }
    fn most(&self) -> usize { tty::size().0.min(110) - 1 }

    fn welcome(&mut self, lately: bool) {
        let checkout = self.b.call::<Value>("checkout", json!({ "project": self.p.id })).unwrap_or_default();
        let on = checkout["branch"].as_str().filter(|b| !b.is_empty()).map(|b| format!(" on {b}")).unwrap_or_default();
        let mut l = vec![vec![], line!["  ", BOLD "Orson Code", " ", DIM orson::link::VERSION], line!["  ", DIM format!("{}{on}. {}", self.p.name, if self.here { "Agents work right in this folder." } else { "Agents work in a copy, so your folder isn’t touched." })]];
        if checkout["dirty"] == true && !self.here { l.push(line!["  ", AMBER "Your latest edits aren’t committed. Agents start from your last commit, so they won’t see them."]); }
        if let Some(v) = &self.b.newer { l.push(newer(v)); }
        let l = l.iter().flat_map(|l| wrap(l, self.most(), 2)).collect();
        self.put(Block::Other, l);
        let threads: Vec<Line> = self.b.list(&self.p.id).iter().take(3).map(|t| self.row(t)).collect();
        if !lately || threads.is_empty() { return; }
        self.put(Block::Other, [vec![line!["  ", DIM "Lately"]], threads, vec![line!["  ", DIM "Pick one up again with /threads"]]].concat());
    }
    fn row(&self, t: &Thread) -> Line {
        let room = self.most().saturating_sub(38).clamp(12, 52);
        [line!["  "], mark(t), line![" ", pad(&t.title, room), "  ", DIM pad(&if t.auto && t.agent == AUTO { "Auto".into() } else { t.agent_name.clone() }, 14), DIM if t.status == Status::Idle { ago(now() - t.updated_at) } else { "working".into() }]].concat()
    }

    /// Show a thread and go on with it.
    fn open(&mut self, id: &str) {
        let Some(t) = self.b.threads.get(id).cloned() else { return };
        (self.id, self.who, self.access, self.here) = (Some(id.into()), team_of(&t), t.access, t.place == Place::Here);
        (self.live, self.named, self.told, self.ended) = (String::new(), 0, HashSet::new(), HashSet::new());
        let events: Vec<Event> = match self.b.call("events", json!({ "thread": id })) { Ok(e) => e, Err(e) => return self.fail(&e) };
        // The whole story is in the app. Here it's enough to see where things were.
        let from = t.turns.iter().rev().nth(1).map_or(0, |x| x.n);
        if let n @ 1.. = t.turns.iter().filter(|x| x.n < from).count() { self.put(Block::Other, vec![line!["  ", BOLD &t.title], line!["  ", DIM format!("{} before this", plural(n, "message"))]]); }
        for e in &events {
            if e.turn < from { self.told.insert(e.id); continue; }
            self.end_before(e.turn);
            self.tell(e);
        }
        for x in t.turns.iter().filter(|x| x.n < from) { self.ended.insert(x.n); }
        self.end_before(u32::MAX);
        self.explained = true;
        self.seen();
        self.remember();
    }
    /// Earlier messages can be brought back with the up key.
    fn remember(&mut self) {
        let mut all: Vec<(i64, String)> = self.b.list(&self.p.id).iter().flat_map(|t| &t.turns).filter(|x| x.from.is_none()).map(|x| (x.started_at, x.prompt.clone())).collect();
        all.sort();
        self.input.past = all.into_iter().map(|x| x.1).collect();
        self.input.past.dedup();
    }

    fn name(&mut self, turn: u32) {
        let Some(t) = self.thread() else { return };
        let Some(x) = t.turns.iter().find(|x| x.n == turn) else { return };
        if self.named == turn || x.agent == AUTO { return; }
        let mut l = line!["  ", BOLD &x.agent_name];
        let model = self.b.model(&Member { agent: x.agent.clone(), model: x.model.clone() }, true);
        if !model.is_empty() { l.push(Span(format!(" {model}"), DIM)); }
        if let Some(a) = &x.auto { l.push(Span(format!("{}Auto: {}", if model.is_empty() { " " } else { " · " }, a.why), DIM)); }
        else if !t.team.is_empty() && t.turns.last().is_some_and(|l| l.n == turn) { l.push(Span(format!(" leads, with {}", t.team.iter().map(|m| self.b.name(&m.agent)).collect::<Vec<_>>().join(" and ")), DIM)); }
        self.named = turn;
        self.say(l);
    }
    fn tell(&mut self, e: &Event) {
        if !self.told.insert(e.id) { return; }
        if e.kind == Kind::User {
            let mut l = vec![];
            for (i, t) in e.body.trim().lines().enumerate() { l.extend(wrap(&if i == 0 { line![AMBER "› ", BOLD t] } else { line!["  ", BOLD t] }, self.most(), 2)); }
            return self.put(Block::Other, l);
        }
        self.name(e.turn);
        let title = e.title.clone().unwrap_or_default();
        let step = |l: Line| cut(&l, self.most());
        match e.kind {
            Kind::User => {}
            Kind::Known => { let n = if title == "1" { "1 note".into() } else { format!("{title} notes") }; self.put(Block::Steps, vec![line!["  ", DIM format!("Started with {n} about this project")]]); }
            Kind::Text => { self.live.clear(); let l = markdown(&e.body, self.most()); if !l.is_empty() { self.put(Block::Other, l); } }
            Kind::Tool => { let (verb, rest) = title.split_once(' ').unwrap_or((title.as_str(), "")); let l = step(line!["  ", DIM format!("{verb} "), rest]); self.put(Block::Steps, vec![l]); }
            Kind::Vm => { let l = step([if e.ok == Some(false) { line!["  ", RED "✗ "] } else { line!["  ", GREEN "✓ "] }, line![title, DIM "  in a VM"]].concat()); self.put(Block::Steps, vec![l]); }
            Kind::App => { let l = step([if e.ok == Some(false) { line!["  ", RED "✗ "] } else { line!["  ", GREEN "✓ "] }, line![title]].concat()); self.put(Block::Steps, vec![l]); }
            Kind::Check => {
                let ok = e.ok == Some(true);
                let n = tally(&e.body, ok).unwrap_or(if ok { "passed" } else { "failed" }.into());
                let l = step([if ok { line!["  ", GREEN "✓ "] } else { line!["  ", RED "✗ "] }, line![title, self.place(), DIM format!("  {n}")]].concat());
                self.put(Block::Steps, vec![l]);
            }
            Kind::Retry => {}
            Kind::Error => self.fail(&e.body),
            Kind::Note => { let l = if title.is_empty() { e.body.clone() } else { format!("{title}: {}", e.body) }; let l = l.lines().map(|l| if e.ok == Some(false) { line!["  ", AMBER l] } else { line!["  ", DIM l] }).flat_map(|l| wrap(&l, self.most(), 2)).collect(); self.put(Block::Other, l); }
            Kind::Peer => { let l = [vec![line!["  ", DIM title]], markdown(&e.body, self.most())].concat(); self.put(Block::Other, l); }
            Kind::Join => { let l = step(if e.ok == Some(true) { line!["  ", GREEN "✓ ", title, DIM " is in"] } else { line!["  ", AMBER "! ", title, DIM format!(" clashes with a teammate’s work in {}", e.body.replace('\n', ", "))] }); self.put(Block::Steps, vec![l]); }
        }
    }
    fn place(&self) -> &'static str { if self.thread().is_some_and(|t| t.check.run_in == RunIn::Vm) { if self.b.machine.as_ref().is_some_and(|m| !m.vm.is_vm && m.vm.ready) { " in a container" } else { " in a VM" } } else { "" } }
    /// What came of the turns before `n`, for those that are over.
    fn end_before(&mut self, n: u32) {
        let Some(t) = self.thread().cloned() else { return };
        for x in t.turns.iter().filter(|x| x.n < n && x.ended_at.is_some()) { if self.ended.insert(x.n) { self.end(&t, x); } }
    }
    fn end(&mut self, t: &Thread, x: &Turn) {
        self.live.clear();
        let mut l: Vec<Line> = vec![];
        let took = span(x.ended_at.unwrap_or(x.started_at) - x.started_at);
        if x.passed == Some(false) {
            l.push(line!["  ", RED "✗ ", format!("{} still fails after {}", t.check.cmd, plural(x.attempts as usize, "try").replace("trys", "tries"))]);
        }
        if x.undone { l.push(line!["  ", DIM "Undone"]); }
        else if !x.files.is_empty() { l.push([line!["  ", format!("{} changed ", plural(x.files.len(), "file"))], stat(&x.files), line![DIM format!("  {took}")]].concat()); }
        else { l.push(line!["  ", DIM if x.outcome == Some(Outcome::Stopped) { format!("Stopped after {took}") } else { took }]); }
        if x.outcome == Some(Outcome::Stopped) && let Some(e) = &x.error { l.push(line!["  ", DIM e]); }
        if t.turns.last().is_some_and(|y| y.n == x.n) && !t.flags.is_empty() { l.push(line!["  ", AMBER t.flags.join(", ")]); }
        if !x.files.is_empty() && !x.undone && !self.explained {
            self.explained = true;
            l.push(line!["  ", DIM if t.place == Place::Here { "/diff to look, /undo to take them back" } else { "/diff to look, /apply to put them in your folder, /undo to take them back" }]);
        }
        let l = l.iter().flat_map(|l| wrap(l, self.most(), 2)).collect();
        self.put(Block::Other, l);
    }

    // ---- The part that's drawn over

    fn flush(&mut self) {
        let (cols, rows) = tty::size();
        let mut foot: Vec<Line> = vec![];
        if let Some(t) = self.thread() {
            if let Some(x) = t.turns.last().filter(|x| x.ended_at.is_none() && !x.parts.is_empty()) {
                for p in &x.parts { foot.push(self.part(p)); }
                foot.push(vec![]);
            }
            if t.status != Status::Idle { let l = self.doing(t); foot.push(l); foot.push(vec![]); }
            for m in &t.queue { foot.push(line!["  ", DIM "Next ", m.text.lines().next().unwrap_or_default()]); }
        }
        if let Some((what, since)) = &self.job { foot.push([line!["  "], self.spinner(), line![format!("{what} "), DIM if since.elapsed().as_secs() > 2 { span(since.elapsed().as_millis() as i64) } else { String::new() }]].concat()); foot.push(vec![]); }
        let mut caret = None;
        if let Some(m) = &self.menu { let room = rows.saturating_sub(foot.len() + 12).clamp(4, 10); let (l, c) = m.draw(self.input.sought(), room, cols - 1); caret = c.map(|(r, c)| (foot.len() + r, c)); foot.extend(l); }
        else if let Some((h, at)) = &self.hint && at.elapsed() < Duration::from_secs(4) { foot.push(line!["  ", DIM h]); foot.push(vec![]); }
        let rule = line![DIM "─".repeat(cols - 1)];
        let (typed, (row, col)) = self.input.draw(cols - 1, (rows / 3).max(3), self.placeholder());
        foot.push(rule.clone());
        let at = foot.len() + row;
        foot.extend(typed);
        foot.push(rule);
        foot.push(self.status(cols - 1));
        // What's being written gets the rest. Once it's finished, all of it is printed.
        let mut below: Vec<Line> = vec![];
        if !self.live.trim().is_empty() {
            let l = markdown(&self.live, self.most());
            let room = rows.saturating_sub(foot.len() + 4);
            below.extend(l[l.len().saturating_sub(room)..].iter().cloned());
            below.push(vec![]);
        }
        if self.last != Block::None { below.insert(0, vec![]); }
        let (row, col) = caret.unwrap_or((at, col));
        let at = (below.len() + row, col);
        below.extend(foot);
        let above = std::mem::take(&mut self.above);
        self.screen.draw(above, below, at);
    }
    fn spinner(&self) -> Line { line![AMBER SPIN[(now() / 90) as usize % SPIN.len()], " "] }
    fn doing(&self, t: &Thread) -> Line {
        let Some(x) = t.turns.last().filter(|x| x.ended_at.is_none()) else { return [line!["  "], self.spinner(), line!["Starting"]].concat() };
        let what = match t.status {
            Status::Queued => "Waiting for a free slot".into(), Status::Setup => "Making a copy of the project".into(), Status::Planning => format!("{} is splitting up the work", x.agent_name),
            Status::Team => plural(x.parts.iter().filter(|p| p.state == PartState::Working).count(), "agent") + " working", Status::Checking => format!("Running {}{}", t.check.cmd, self.place()),
            _ if x.agent == AUTO => "Choosing an agent".into(), _ if x.attempts > 1 => "Fixing what failed".into(), _ => "Working".into(),
        };
        [line!["  "], self.spinner(), line![format!("{what}  "), DIM span(now() - x.started_at)]].concat()
    }
    fn part(&self, p: &Part) -> Line {
        let t = self.b.threads.get(&p.id);
        let (m, state) = match p.state {
            PartState::Joined => (line![GREEN "✓ "], "Done".to_string()), PartState::Failed => (line![RED "✗ "], p.error.clone().unwrap_or("Couldn’t finish".into())), PartState::Stopped => (line![DIM "○ "], "Stopped".into()), PartState::Waiting => (line![DIM "○ "], "Waiting".into()),
            PartState::Working => (self.spinner(), if !p.clashing.is_empty() { "Solving a clash".into() } else { match t.map(|t| t.status) { Some(Status::Checking) => "Testing", Some(Status::Queued) => "Waiting for a slot", _ => "Working" }.into() }),
        };
        [line!["  "], m, line![pad(&p.job, (self.most() / 2).clamp(16, 48)), "  ", DIM pad(t.map_or("", |t| &t.agent_name), 13), " ", DIM state]].concat()
    }
    fn placeholder(&self) -> &'static str { if self.busy() { "Queue a follow-up" } else if self.id.is_some() { "Reply" } else { "Describe a change, a bug or a question" } }
    fn status(&self, cols: usize) -> Line {
        let who = self.b.name(&self.who[0].agent) + &match self.b.model(&self.who[0], false) { m if m.is_empty() => m, m => format!(" {m}") } + &if self.who.len() > 1 { format!(" + {}", self.who.len() - 1) } else { String::new() };
        let cmd = self.thread().map(|t| t.check.cmd.clone()).or(self.check.clone()).unwrap_or(self.p.check_cmd.clone());
        let vm = match self.thread() { Some(t) => t.check.run_in == RunIn::Vm, None => self.p.check_in.map_or(self.b.machine.as_ref().is_some_and(|m| m.vm.ready), |r| r == RunIn::Vm) };
        let test = if self.access == Access::Read { String::new() } else if cmd.is_empty() { " · No tests".into() } else { format!(" · {}{}", cut_to(&cmd, 32), if vm { " in a VM" } else { "" }) };
        let full = self.access == Access::Full;
        let mut l = line!["  ", who, DIM " · "];
        l.push(Span(access(self.access).into(), if full { AMBER } else { DIM }));
        l.push(Span(test, DIM));
        let right = if self.leaving.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) { "ctrl-c again to leave" } else if self.busy() { "esc to stop" } else { "/ for commands" };
        let gap = cols.saturating_sub(width_of(&l) + width(right) + 2);
        if gap > 1 { l.push(Span(" ".repeat(gap), PLAIN)); l.push(Span(right.into(), DIM)); }
        l
    }

    // ---- Going around

    fn work(&mut self, rx: &Receiver<Msg>) {
        loop {
            self.flush();
            if tty::END.load(Ordering::SeqCst) { return; }
            let moving = self.busy() || self.job.is_some();
            let mut next = match rx.recv_timeout(Duration::from_millis(if self.screen.changing() { 30 } else if moving { 90 } else { 400 })) { Ok(m) => Some(m), Err(RecvTimeoutError::Timeout) => None, Err(_) => return };
            // Text comes in small bits, so draw once for all that's there, but never wait long.
            let since = Instant::now();
            while let Some(m) = next {
                match m {
                    Msg::Key(k) => if !self.key(k) { return; },
                    Msg::News(News::Push(p)) => self.hear(*p),
                    Msg::News(News::Gone { moving }) => if let Err(e) = self.come_back(moving) { self.fail(&e); self.flush(); return; },
                    Msg::Then(f) => f(self),
                }
                next = if since.elapsed() < Duration::from_millis(50) { rx.try_recv().ok() } else { None };
            }
        }
    }
    fn hear(&mut self, p: Push) {
        self.b.take(&p);
        match &p {
            Push::Event { event } if Some(&event.thread_id) == self.id.as_ref() => { self.end_before(event.turn); self.tell(event); }
            Push::Delta { thread_id, text } if Some(thread_id) == self.id.as_ref() => { if let Some(n) = self.thread().and_then(|t| t.turns.last()).map(|x| x.n) { self.name(n); } self.live += text; }
            Push::Thread { thread } if Some(&thread.id) == self.id.as_ref() => {
                if thread.status == Status::Idle { self.end_before(u32::MAX); self.seen(); }
            }
            Push::ThreadDeleted { id } if Some(id) == self.id.as_ref() => { self.id = None; self.say(line!["  ", DIM "This thread was deleted in the app."]); }
            Push::Idea { idea } if Some(&idea.thread) == self.id.as_ref() && idea.said == Said::Waiting && !self.shown.contains(&idea.id) => {
                self.shown.push(idea.id.clone());
                let n = self.shown.len();
                let mut l = vec![line!["  ", AMBER "Worth remembering? ", idea.text]];
                l.extend(careful(idea));
                l.push(line!["  ", DIM format!("/memory keep {n} so every agent here knows it, or /memory drop {n}")]);
                self.put(Block::Other, l.iter().flat_map(|l| wrap(l, self.most(), 2)).collect());
            }
            Push::Newer { version: Some(v) } => self.hint = Some((format!("Orson {v} is ready. /help says how to get it."), Instant::now() + Duration::from_secs(20))),
            Push::Project { project } if project.id == self.p.id => self.p = project.clone(),
            Push::Machine { machine } if !machine.agents.iter().any(|a| a.ready) && self.id.is_none() => self.hint = Some(("No agent is ready yet. /agent shows what each one needs.".into(), Instant::now() + Duration::from_secs(20))),
            Push::Machine { .. } => if let Some(m) = self.menu.take_if(|m| m.what == What::Agent) { self.agents(); if let Some(n) = &mut self.menu { if !m.find.is_empty() { n.at = 0; } (n.find, n.picked) = (m.find, m.picked); } },
            _ => {}
        }
    }
    /// So the app doesn't show it as news. Saying it is news as well, so only say it once.
    fn seen(&self) { if let Some(t) = self.thread().filter(|t| t.turns.last().and_then(|x| x.ended_at).is_some_and(|e| e > t.seen_at)) { let _ = self.b.call::<Value>("seen", json!({ "thread": t.id })); } }
    /// The engine went away. The app may have taken over, or been closed.
    fn come_back(&mut self, moving: bool) -> Res<()> {
        self.job = Some((if moving { "Orson Code is opening" } else { "Connecting" }, Instant::now()));
        self.flush();
        let b = Base::open(listen(&self.tx), moving);
        self.job = None;
        self.b = b?;
        self.live.clear();
        if let Some(id) = self.id.clone() && self.b.threads.contains_key(&id) {
            let events: Vec<Event> = self.b.call("events", json!({ "thread": id }))?;
            for e in &events { self.end_before(e.turn); self.tell(e); }
            self.end_before(u32::MAX);
        }
        Ok(())
    }
    /// Do something that takes a while without holding up the screen.
    fn job<T: serde::de::DeserializeOwned + Send + 'static>(&mut self, words: &'static str, calls: Vec<(&'static str, Value)>, then: impl FnOnce(&mut Chat, T) + Send + 'static) {
        if self.job.is_some() { self.hint = Some(("One moment, the last thing isn’t done yet.".into(), Instant::now())); return; }
        self.job = Some((words, Instant::now()));
        let (link, tx) = (self.b.link.clone(), self.tx.clone());
        std::thread::spawn(move || {
            let mut out = Ok(Value::Null);
            for (method, args) in calls { out = link.call(method, args); if out.is_err() { break; } }
            let out: Res<T> = out.and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string()));
            let _ = tx.send(Msg::Then(Box::new(move |c| { c.job = None; match out { Ok(v) => then(c, v), Err(e) => c.fail(&e) } })));
        });
    }

    // ---- What the user does

    /// Returns false to leave.
    fn key(&mut self, k: Key) -> bool {
        if k != Key::Ctrl('c') { self.leaving = None; }
        match k {
            Key::Ctrl('c') => {
                if self.menu.as_ref().is_some_and(|m| m.modal()) { self.menu = None; return true; }
                if !self.input.is_empty() { self.input.clear(); self.follow(); return true; }
                if self.leaving.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) { return false; }
                self.leaving = Some(Instant::now());
                return true;
            }
            Key::Ctrl('d') if self.input.is_empty() && self.menu.is_none() => return false,
            Key::Ctrl('z') => { self.screen.clear(); tty::suspend(); return true; }
            Key::Ctrl('l') => { self.screen.wipe(); return true; }
            _ => {}
        }
        if let Some(m) = &mut self.menu {
            match k {
                Key::Esc => { self.menu = None; return true; }
                Key::Up => { m.step(-1, self.input.sought()); return true; }
                Key::Down => { m.step(1, self.input.sought()); return true; }
                Key::Tab | Key::Enter => return self.choose(k == Key::Enter),
                _ if m.modal() => { m.type_(k); return true; }
                _ => {}
            }
        }
        match k {
            Key::Enter => {
                if self.input.ends_with_backslash() { self.input.back(); self.input.put("\n"); return true; }
                let t = self.input.text().trim().to_string();
                if t.is_empty() { return true; }
                self.menu = None;
                if let Some(c) = t.strip_prefix('/') && COMMANDS.iter().any(|x| c.split_whitespace().next() == Some(x.0)) { self.input.clear(); return self.command(c); }
                self.submit(t);
            }
            Key::Esc => if self.busy() { self.stop(); },
            Key::BackTab => { self.access = if self.access == Access::Write { Access::Read } else { Access::Write }; }
            k => { self.input.key(k); self.follow(); }
        }
        true
    }
    /// Open or close the lists that go with what's being typed.
    fn follow(&mut self) {
        let t = self.input.text();
        if t.starts_with('/') && !t.contains([' ', '\n']) {
            if self.menu.as_ref().is_none_or(|m| m.what != What::Command) { self.menu = Some(Menu::new(What::Command, "", COMMANDS.iter().map(|(n, w)| Item::new(n, line![pad(&format!("/{n}"), 12), DIM w], Value::Null)).collect())); }
            if let Some(m) = &mut self.menu { m.at = 0; if !m.any(self.input.sought()) { self.menu = None; } }
        } else if self.input.at_word().is_some() {
            if self.files.is_none() {
                let (link, tx, id) = (self.b.link.clone(), self.tx.clone(), self.p.id.clone());
                self.files = Some(vec![]);
                std::thread::spawn(move || { let l: Vec<String> = ask(&link, "files", json!({ "project": id })).unwrap_or_default(); let _ = tx.send(Msg::Then(Box::new(move |c| { c.files = Some(l); c.menu = None; c.follow(); }))); });
            }
            if self.menu.as_ref().is_none_or(|m| m.what != What::File) { self.menu = Some(Menu::new(What::File, "", self.files.iter().flatten().map(|f| Item::new(f, line![f], Value::Null)).collect())); }
            if let Some(m) = &mut self.menu { m.at = 0; if !m.any(self.input.sought()) { self.menu = None; } }
        } else { self.menu = None; }
    }
    fn choose(&mut self, enter: bool) -> bool {
        let Some(m) = &mut self.menu else { return true };
        let what = m.what;
        if what == What::Agent && !enter { m.pick(); return true; }
        let (chosen, picked) = (m.chosen(self.input.sought()).cloned(), m.team());
        let Some(it) = chosen else { if m.modal() { return true; } self.menu = None; return true; };
        self.menu = None;
        match what {
            What::Command => { if enter && it.key != "test" { self.input.clear(); return self.command(&it.key); } self.input.set(&format!("/{} ", it.key)); }
            What::File => self.input.finish_word(&it.key),
            What::Thread => { if Some(&it.key) != self.id.as_ref() { self.open(&it.key); } }
            What::Access => { self.access = serde_json::from_value(it.value).unwrap_or(self.access); }
            What::Agent => {
                if !picked.is_empty() { self.who = picked.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect(); }
                else if let Ok(m) = serde_json::from_value::<Member>(it.value.clone()) { self.who = vec![m]; }
                else if let Some(cmd) = it.value["command"].as_str() { self.menu = Some(Menu::new(What::Sure, &format!("This runs {cmd}"), vec![Item::new("yes", line!["Go ahead"], json!(cmd)), Item::new("no", line!["Not now"], Value::Null)])); }
                else if let Some(page) = it.value["page"].as_str() { self.say(line!["  ", format!("Orson can’t set that up by itself. This page says how: {page}")]); }
            }
            What::Sure => if let Some(cmd) = it.value.as_str() { self.lend(cmd); },
        }
        true
    }
    /// Run something that needs the terminal for itself, like a sign-in.
    fn lend(&mut self, cmd: &str) {
        self.screen.clear();
        let ok = tty::lend(|| { println!("\n  {cmd}\n"); crate::once::shell(cmd) });
        self.last = Block::Other;
        if !ok { self.fail("That didn’t finish. What it said is above."); }
        self.hint = Some(("Looking at your agents again".into(), Instant::now()));
        let _ = self.b.call::<Value>("refresh", json!({ "installed": true }));
    }
    fn submit(&mut self, text: String) {
        if self.job.is_some() { self.input.set(&text); self.hint = Some(("One moment, the last thing isn’t done yet.".into(), Instant::now())); return; }
        self.input.keep(&text);
        let m = message(&text, &self.who, self.access);
        match &self.id {
            Some(id) => { let a = json!({ "thread": id, "message": m }); if let Err(e) = self.b.call::<Value>("send", a) { self.input.set(&text); self.fail(&e); } }
            None => {
                let mut a = json!({ "project": self.p.id, "message": m, "place": if self.here { Place::Here } else { Place::Worktree } });
                if let Some(cmd) = &self.check { a["check"] = json!(Check { cmd: cmd.clone(), run_in: self.p.check_in.unwrap_or(if self.b.machine.as_ref().is_some_and(|m| m.vm.ready) { RunIn::Vm } else { RunIn::Host }), tries: self.p.tries }); }
                match self.b.call::<Thread>("newThread", a) {
                    // What it did in the meantime is waiting to be heard.
                    Ok(t) => { self.id = Some(t.id.clone()); self.b.threads.insert(t.id.clone(), t); }
                    Err(e) => { self.input.set(&text); self.fail(&e); }
                }
            }
        }
    }
    fn stop(&mut self) {
        let Some(id) = &self.id else { return };
        match self.b.call::<Vec<Message>>("stop", json!({ "thread": id })) {
            // What was waiting goes back to where it can be changed.
            Ok(l) if !l.is_empty() && self.input.is_empty() => self.input.set(&l.iter().map(|m| m.text.as_str()).collect::<Vec<_>>().join("\n\n")),
            Ok(_) => {}
            Err(e) => self.fail(&e),
        }
    }

    fn command(&mut self, c: &str) -> bool {
        let (name, rest) = c.split_once(char::is_whitespace).map_or((c, ""), |(a, b)| (a, b.trim()));
        let typed = if rest.is_empty() { format!("/{name}") } else { format!("/{name} {rest}") };
        if !matches!(name, "agent" | "access" | "threads" | "quit" | "stop") { self.put(Block::Other, vec![line![AMBER "› ", BOLD typed]]); }
        const NONE: &str = "There’s no thread yet. Send a message first.";
        let t = self.thread().cloned();
        match (name, t) {
            ("quit", _) => return false,
            ("agent", _) => { if rest.is_empty() { self.standings = self.b.call("standings", json!({ "project": self.p.id })).unwrap_or_default(); self.agents(); } else { match rest.split([',', ' ']).filter(|x| !x.is_empty()).map(|x| self.b.member(x)).collect::<Res<Vec<_>>>() { Ok(w) => self.who = w, Err(e) => self.fail(&e) } } }
            ("access", _) => self.menu = Some(Menu::new(What::Access, "What may agents do?", [(Access::Write, "Change files in the thread’s own copy, and nothing outside it"), (Access::Read, "Read and answer, without changing anything"), (Access::Full, "Anything you can do, without a sandbox")].map(|(a, w)| Item::new(access(a), line![pad(access(a), 14), DIM w], json!(a))).into())),
            ("threads", _) => {
                let l: Vec<Item> = self.b.list(&self.p.id).into_iter().map(|t| Item::new(&t.id, self.row(t)[1..].to_vec(), Value::Null).also(&t.title)).collect();
                if l.is_empty() { self.say(line!["  ", DIM "There are no threads here yet."]); } else { self.menu = Some(Menu::new(What::Thread, "Which thread?", l)); }
            }
            ("new", _) => { (self.id, self.named, self.explained) = (None, 0, false); self.live.clear(); self.ended.clear(); self.say(line!["  ", DIM "A new thread starts with your next message."]); }
            ("help", _) => self.help(),
            ("memory", _) => if let Err(e) = self.memory(rest) { self.fail(&e); },
            ("test", t) => {
                let cmd = if matches!(rest, "off" | "none") { "" } else { rest };
                let now = t.as_ref().map(|t| t.check.cmd.clone()).or(self.check.clone()).unwrap_or(self.p.check_cmd.clone());
                if rest.is_empty() { self.say(if now.is_empty() { line!["  ", DIM "Nothing has to pass. Set it like this: /test npm test"] } else { line!["  ", now, DIM " has to pass. Turn it off with /test off"] }); }
                else if let Some(t) = t { let check = json!({ "cmd": cmd, "runIn": t.check.run_in, "tries": t.check.tries }); match self.b.call::<Value>("setCheck", json!({ "thread": t.id, "check": check })) { Ok(_) => self.done(if cmd.is_empty() { "No tests in this thread" } else { "That has to pass from now on" }), Err(e) => self.fail(&e) } }
                else { self.check = Some(cmd.into()); self.done(if cmd.is_empty() { "No tests in the next thread" } else { "That has to pass in the next thread" }); }
            }
            (_, None) => self.fail(NONE),
            ("stop", Some(_)) => self.stop(),
            ("diff", Some(t)) => self.job("Comparing", vec![("diff", json!({ "thread": t.id, "turn": null }))], |c, d: String| {
                let l = diff(&d);
                // Longer ones are for the app, or a pager.
                let (all, id) = (l.len(), c.id.clone().unwrap_or_default());
                if all == 0 { return c.say(line!["  ", DIM "No changes yet."]); }
                c.put(Block::Other, l.into_iter().take(400).collect());
                if all > 400 { c.say(line!["  ", DIM format!("{} more lines. All of it: orson diff {} | less", all - 400, &id[..4.min(id.len())])]); }
            }),
            ("apply", Some(t)) => { let (n, path) = (t.files.len(), tilde(&self.p.path)); self.job("Applying", vec![("apply", json!({ "thread": t.id }))], move |c, _: Value| c.done(&applied(n, &path))) }
            ("undo", Some(t)) => match t.turns.iter().rev().find(|x| !x.undone) {
                Some(x) => { let n = x.n; self.job("Undoing", vec![("undo", json!({ "thread": t.id, "turn": n }))], move |c, _: Value| c.done("The files are back to how they were before your last message")) }
                None => self.fail("There’s nothing left to undo."),
            },
            ("commit", Some(t)) => { let b = self.b.branch(&t); let m = if rest.is_empty() { heading(&t) } else { rest.into() }; let here = t.place == Place::Here; self.job("Committing", vec![("commit", json!({ "thread": t.id, "message": m, "branch": b }))], move |c, _: Value| c.done(&if here { "Committed".into() } else { format!("Committed to {b}") })) }
            ("push", Some(t)) => self.job("Pushing the branch", vec![("push", json!({ "thread": t.id }))], move |c, _: Value| c.done(&format!("{} is pushed", t.branch.unwrap_or_default()))),
            ("pr", Some(t)) => {
                let events: Vec<Event> = self.b.call("events", json!({ "thread": t.id })).unwrap_or_default();
                let (title, body) = (if rest.is_empty() { heading(&t) } else { rest.into() }, answer(&events));
                self.job("Opening a pull request", pull(&self.b, &t, &title, &body), |c, v: Value| { let url = v["url"].as_str().unwrap_or_default(); if v["created"] == true { c.done(&format!("The pull request is open: {url}")) } else { c.say(line!["  The branch is pushed. Finish the pull request here:"]); c.above.push(line!["  ", BLUE url]); } })
            }
            _ => {}
        }
        true
    }
    /// The agents and their models. Intelligence is the Epoch Capabilities Index by Epoch AI, CC BY 4.0.
    fn agents(&mut self) {
        // It fills in once they're found. Waiting to open would let the next keys go into a message.
        let Some(m) = &self.b.machine else { self.menu = Some(Menu::new(What::Agent, "Who works on it?", vec![])); return };
        // It only says in a conversation which models it has. They turn up in the list a few seconds later.
        if m.agents.iter().any(|a| a.id == "hermes" && a.ready && a.models.len() < 2) {
            let link = self.b.link.clone();
            std::thread::spawn(move || link.call("models", json!({ "agent": "hermes" })));
        }
        let result = |a: &str, m: &str| self.standings.iter().find(|s| s.agent == a && s.model == m && s.checked > 0).map_or(String::new(), |s| format!("{} of {} passed first try", s.first_try, s.checked));
        let ready = || m.agents.iter().filter(|a| a.ready);
        let name = |a: &AgentInfo, model: &str| a.about.get(model).map_or(model, |x| &x.name).to_string();
        // In a narrow window the names matter most, then the scores.
        let (scores, notes) = (self.most() >= 72, self.most() >= 88);
        let room = ready().flat_map(|a| a.models.iter().map(|x| width(&name(a, x)))).max().unwrap_or(0).clamp(16, 28);
        let mut l = vec![Item::new("auto", line![pad("Auto", 14), DIM "Orson picks one for each message, by who did well at that kind of task"], json!(auto())).alone()];
        // Earlier versions come after everything that's current.
        for older in [false, true] { for a in ready() { for model in a.models.iter().filter(|x| a.about.get(*x).is_some_and(|x| x.older) == older) {
            let x = a.about.get(model).cloned().unwrap_or_default();
            let mut show = line![pad(&a.name, 14), pad(&name(a, model), room), "  "];
            if scores { for (score, wide) in [(x.price, 7), (x.smart, 14), (x.fast, 7)] { show.extend(meter(score, wide)); } }
            if notes { let r = result(&a.id, model); show.push(Span(if r.is_empty() { x.note.clone() } else { r }, DIM)); }
            let item = Item::new(&format!("{}/{model}", a.id), show, json!(Member { agent: a.id.clone(), model: model.clone() })).also(&a.name).also(&x.name);
            l.push(if older { item.under("Earlier versions") } else { item });
        } } }
        for a in m.agents.iter().filter(|a| !a.ready) {
            let why = match a.fix.as_ref().map(|f| f.need) { Some(Need::Install) => "Install it", Some(Need::SignIn) => "Sign in", Some(Need::Update) => "Update it", Some(Need::Start) => "Start it", None => a.reason.as_deref().unwrap_or("Not ready") };
            l.push(Item::new(&a.id, line![DIM pad(&a.name, 14), DIM why], a.fix.as_ref().map_or(Value::Null, |f| json!(f))).also(&a.name).alone().under("Not ready"));
        }
        let mut menu = Menu::new(What::Agent, "Who works on it?", l);
        if scores { menu.heads = line![" ".repeat(4 + 14 + room + 2), DIM "Price  Intelligence  Speed", DIM if notes { "    more is better" } else { "" }]; }
        // Start on the one that's chosen.
        let now = &self.who[0];
        let now = json!(Member { agent: now.agent.clone(), model: m.agents.iter().find(|a| a.id == now.agent).map_or(now.model.as_str(), |a| a.real(&now.model)).into() });
        menu.at = menu.items.iter().position(|i| i.value == now).unwrap_or(0);
        self.menu = Some(menu);
    }
    /// Numbers mean what was on the screen last, even if there's more by now.
    fn memory(&mut self, rest: &str) -> Res<()> {
        let (what, rest) = rest.split_once(char::is_whitespace).map_or((rest, ""), |(a, b)| (a, b.trim()));
        let one = |c: &Chat| -> Res<Idea> { rest.parse::<usize>().ok().and_then(|n| c.shown.get(n.checked_sub(1)?)).and_then(|id| c.b.ideas.iter().find(|i| i.id == *id)).cloned().ok_or("Which one? /memory shows them with a number.".into()) };
        match what {
            "keep" => { let i = one(self)?; self.b.call::<Value>("keepIdea", json!({ "id": i.id }))?; self.done(&format!("Every agent in {} knows this from now on: {}", self.p.name, i.text)); }
            "drop" => { let i = one(self)?; self.b.call::<Value>("dropIdea", json!({ "id": i.id }))?; self.done(&format!("Not kept: {}", i.text)); }
            "add" if !rest.is_empty() => { self.b.call::<Value>("writeNote", json!({ "project": self.p.id, "text": rest }))?; self.done(&format!("Every agent in {} knows this from now on", self.p.name)); }
            "" => {
                let known: Value = self.b.call("notes", json!({ "project": self.p.id }))?;
                let waiting: Vec<Idea> = self.b.waiting(&self.p.id).into_iter().cloned().collect();
                let mut l: Vec<Line> = vec![];
                for n in known["notes"].as_array().into_iter().flatten() {
                    l.push(line!["  • ", n["text"].as_str().unwrap_or_default()]);
                    if let Some(by) = n["by"].as_str() { l.push(line!["    ", DIM by]); }
                }
                if l.is_empty() { l.push(line!["  ", DIM "Agents don’t know anything about this project yet. Tell them something with /memory add"]); }
                self.shown = waiting.iter().map(|i| i.id.clone()).collect();
                if !waiting.is_empty() { l.push(vec![]); l.push(line!["  ", AMBER "Waiting for you", DIM "  /memory keep 1 or /memory drop 1"]); }
                for (n, i) in waiting.iter().enumerate() {
                    l.push(line![format!("  {}. ", n + 1), i.text]);
                    l.extend(careful(i));
                }
                l.push(vec![]);
                l.push(line!["  ", DIM format!("It’s all in {}", tilde(known["file"].as_str().unwrap_or_default()))]);
                self.put(Block::Other, l.iter().flat_map(|l| if l.is_empty() { vec![vec![]] } else { wrap(l, self.most(), 4) }).collect());
            }
            _ => return Err("/memory, /memory keep 1, /memory drop 1 or /memory add <what agents should know>".into()),
        }
        Ok(())
    }
    fn help(&mut self) {
        let mut l: Vec<Line> = COMMANDS.iter().map(|(n, w)| line!["  ", pad(&format!("/{n}"), 14), DIM w]).collect();
        l.push(vec![]);
        for (k, w) in [("@", "Mention a file"), ("enter", "Send, or queue while an agent is working"), ("option-enter", "New line. Ending a line with \\ works too"), ("shift-tab", "Switch between editing and looking only"), ("up, down", "Earlier messages"), ("esc", "Stop the agent"), ("ctrl-c twice", "Leave")] { l.push(line!["  ", pad(k, 14), DIM w]); }
        if let Some(v) = &self.b.newer { l.push(vec![]); l.push(newer(v)); }
        self.put(Block::Other, l);
    }
}

const UPDATE: &str = if cfg!(windows) { "irm https://orson.aayanmishra.com/install.ps1 | iex" } else { "curl -fsSL https://orson.aayanmishra.com/install.sh | bash" };
/// What to know before keeping something an agent suggested.
fn careful(i: &Idea) -> Vec<Line> {
    let mut l = vec![line!["    ", DIM format!("{}{}", i.agent_name, if i.why.is_empty() { String::new() } else { format!(": {}", i.why) })]];
    if let Some(old) = &i.instead { l.push(line!["    ", DIM format!("Instead of: {old}")]); }
    if i.web { l.push(line!["    ", AMBER "It had been outside your project before this, on a website or in a message. Make sure it’s true."]); }
    l
}
fn newer(version: &str) -> Line { line!["  ", format!("Orson {version} is ready. "), DIM "Get it with: ", UPDATE] }
pub fn applied(n: usize, path: &str) -> String { format!("{} in {path}, not committed yet", if n == 1 { "1 file is".into() } else { format!("{n} files are") }) }
/// Everything between a finished thread and a pull request that hasn't happened yet.
pub fn pull(b: &Base, t: &Thread, title: &str, body: &str) -> Vec<(&'static str, Value)> {
    let mut l = vec![];
    let stale = t.branch.is_none() || t.branched != t.commit;
    if stale { l.push(("commit", json!({ "thread": t.id, "message": title, "branch": b.branch(t) }))); }
    if stale || !t.pushed { l.push(("push", json!({ "thread": t.id }))); }
    l.push(("pullRequest", json!({ "thread": t.id, "title": title, "body": body })));
    l
}
