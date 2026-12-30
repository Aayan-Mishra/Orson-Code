//! Threads: conversations with agents about a project, and the work that comes out of them.

mod auto;
mod desk;
pub mod memory;
mod newer;
pub mod team;

use auto::AUTO;
pub use newer::LIST as RELEASES;
use crate::Hold;
use crate::acp;
use crate::agents::{self, Agent, Ask, Item, Result_};
use crate::git::{self, Res, Snap, Snapshots};
use crate::local::MEMORY;
use crate::models::{Offer, describe, without_provider};
use crate::notes::Known;
use crate::proc::{self, Cancel, Run, strip_ansi, tail};
use crate::sandbox::{self, Bounds, Guard, Profile, SANDBOX, confine};
use crate::store::Store;
use crate::sites::Sites;
use crate::term::{End, Open, Terms, What};
use crate::types::*;
use crate::vm::{self, Broker, Slots, id as new_id};
use crate::{hermes, local, os, setup, types};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Add models an agent turned out to have.
fn also(a: &mut AgentInfo, more: &[Offer]) {
    let (ids, about) = describe(more, &a.name, false);
    for id in ids { if !a.models.contains(&id) { a.models.push(id); } }
    for (id, x) in about { a.about.entry(id).or_insert(x); }
}

/// Long jobs are fine as long as something is happening.
const TURN_TIMEOUT: Duration = Duration::from_secs(6 * 60 * 60);
const SILENCE: Duration = Duration::from_secs(30 * 60);
const CHECK_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const MOST_AT_ONCE: usize = 8;

/// What agents hear about the user's other apps.
const APPS: &str = "You can look at and work in the apps on the user's computer, like a browser or a simulator, with orson-apps. Run it on its own to see how. Use it to try out what you made the way a person would, or when the user asks for something in an app. The user watches and can step in.";

fn now() -> i64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64) }

#[derive(Default)]
struct State { projects: BTreeMap<String, Project>, threads: BTreeMap<String, Thread>, ideas: BTreeMap<String, Idea>, machine: Option<Machine> }

pub type PushFn = Arc<dyn Fn(Push) + Send + Sync>;
pub struct Engine {
    me: Weak<Engine>,
    data_dir: PathBuf,
    helper: PathBuf,
    push: PushFn,
    store: Mutex<Store>,
    /// Locked after `running`, never before it.
    state: Mutex<State>,
    running: Mutex<HashMap<String, Cancel>>,
    lanes: Slots,
    /// How many agents at once suits this computer.
    suits: usize,
    settings: Mutex<Settings>,
    /// What's being set up, and what went wrong with that, by tool.
    setups: Mutex<BTreeMap<String, Setup>>,
    /// Agents that said they're signed out and won't say otherwise until they get another message.
    signed_out: Mutex<HashSet<String>>,
    /// The thread in front of the user, if they're looking at Orson at all.
    watching: Mutex<Option<String>>,
    /// Teams at work, by thread. Locked before `running`, never after it.
    teams: Mutex<HashMap<String, team::Mail>>,
    /// One local model at a time. Two won't fit in memory, and would be slower than taking turns.
    local: Slots,
    terms: Terms,
    /// The last request to look around that has been dealt with, and how many there were.
    probing: Mutex<u64>,
    asked: AtomicU64,
    /// Held for as long as this runs, so that two Orsons can't share a data folder.
    _lock: std::fs::File,
    /// Models agents mentioned while working, for those that can't be asked.
    offered: Mutex<HashMap<String, Vec<Offer>>>,
    /// Held while asking one for them.
    asking: Mutex<()>,
    /// When an agent last couldn't go on, so Auto leaves it alone for a while.
    resting: Mutex<HashMap<String, std::time::Instant>>,
    sites: Sites,
    /// Agents in the user's other apps.
    desk: desk::Counter,
    newer: Mutex<newer::Newer>,
    /// Held while changing notes. Locked before `state`, never after it.
    noting: Mutex<()>,
}

/// One message being worked on.
struct Job<'a> { id: &'a str, n: u32, m: &'a Message, p: &'a Project, cancel: &'a Cancel }

/// Everything the interface can ask for.
#[derive(Deserialize)]
#[serde(tag = "method", content = "args", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Call {
    State {},
    /// `installed` says there may be new programs.
    Refresh { #[serde(default)] installed: bool },
    /// Find out which models an agent has, if that takes a conversation with it.
    Models { agent: String },
    ChangeSettings { settings: Settings },
    /// Do what an agent, `local` or `vm` needs, or the given thing. It runs in the terminal `setup:<tool>`.
    SetUp { tool: String, #[serde(default)] need: Option<Need>, cols: u16, rows: u16 },
    /// What the user is looking at, so they aren't told about what they can see.
    Watching { thread: Option<String> },
    SaveAgent { agent: agents::Custom },
    RemoveAgent { id: String },
    AddProject { path: String, #[serde(default)] init: bool },
    EditProject { project: Project },
    RemoveProject { id: String },
    Checkout { project: String },
    /// The latest `most` commits on all of a project's branches.
    Tree { project: String, most: usize },
    /// One of them, with what it changed.
    Show { project: String, commit: String },
    Files { project: String },
    Standings { project: String },
    /// What agents know about a project, and the file that's in.
    Notes { project: String },
    /// Keep what an agent suggested, perhaps in other words.
    KeepIdea { id: String, #[serde(default)] text: Option<String> },
    DropIdea { id: String },
    /// Take back either of those.
    AskAgain { id: String },
    /// A new note, or another text for the one that says `was`.
    WriteNote { project: String, text: String, #[serde(default)] was: Option<String> },
    ForgetNote { project: String, text: String },
    /// Who Auto would give each kind of task.
    Picks { project: String },
    /// Without a check it gets the project's own.
    NewThread { project: String, message: Message, place: Place, #[serde(default)] check: Option<Check> },
    Send { thread: String, message: Message },
    /// The text goes along because the queue may have moved up since the user looked at it.
    Unqueue { thread: String, index: usize, text: String },
    Stop { thread: String },
    Undo { thread: String, turn: u32 },
    Rename { thread: String, title: String },
    SetCheck { thread: String, check: Check },
    Seen { thread: String },
    Archive { thread: String, archived: bool },
    Delete { thread: String },
    Events { thread: String },
    Diff { thread: String, turn: Option<u32> },
    Apply { thread: String },
    Commit { thread: String, message: String, branch: String },
    Push { thread: String },
    PullRequest { thread: String, title: String, body: String },
    PullModel { tag: String },
    /// What can be looked at in a browser, and what starting this thread's project would run.
    Sites { thread: String },
    /// Start the thread's project in the terminal `<thread>:site`.
    Serve { thread: String, cols: u16, rows: u16 },
    /// Who's in the user's apps, and what's possible there. `ask` is something to get the system's permission for: `press` or `see`.
    Desk { #[serde(default)] ask: Option<String> },
    /// What the user says to a question. `always` settles it for that app.
    AnswerDesk { id: u64, yes: bool, #[serde(default)] always: bool },
    StopDesk {},
    /// The user is done with an app an agent was in, or takes back stopping them.
    CarryOn {},
    /// The user has seen how it came out.
    QuietDesk {},
    TermOpen { id: String, thread: Option<String>, project: String, cols: u16, rows: u16 },
    TermWrite { id: String, data: String },
    TermResize { id: String, cols: u16, rows: u16 },
    TermClose { id: String },
}

impl Engine {
    pub fn start(data_dir: PathBuf, helper: PathBuf, push: PushFn) -> Res<Arc<Engine>> {
        let e = |e: std::io::Error| format!("Couldn't set up {}: {e}", data_dir.display());
        for d in ["worktrees", "tmp", "index", "bin", "cache", "setup", "memory"] { std::fs::create_dir_all(data_dir.join(d)).map_err(e)?; }
        let data_dir = os::real(&data_dir).map_err(e)?;
        // Conversations and code are in here, and other people may use this computer.
        os::private(&data_dir).map_err(e)?;
        let lock = std::fs::File::create(data_dir.join("lock")).map_err(e)?;
        // One that is just closing gets a moment.
        if !(0..20).any(|_| lock.try_lock().is_ok() || { std::thread::sleep(Duration::from_millis(50)); false }) { return Err("Orson Code is already open".into()); }
        proc::sweep();
        let _ = std::fs::remove_dir_all(data_dir.join("vm"));
        for tool in ["vm", "team", "apps", "memory"] { os::write_command(&data_dir.join("bin"), &format!("orson-{tool}"), &helper, tool).map_err(e)?; }

        let store = Store::open(&data_dir)?;
        let mut state = State::default();
        for p in store.projects()? { state.projects.insert(p.id.clone(), p); }
        for i in store.ideas()? { state.ideas.insert(i.id.clone(), i); }
        for mut t in store.threads()? {
            // A turn cut off by a crash or a restart can't be picked up halfway.
            // Parts that hadn't started don't start on their own either.
            if t.status != Status::Idle || (t.part_of.is_some() && !t.queue.is_empty()) {
                t.status = Status::Idle;
                if t.part_of.is_some() { t.queue.clear(); }
                if let Some(turn) = t.turns.last_mut().filter(|t| t.ended_at.is_none()) {
                    turn.ended_at = Some(now());
                    turn.outcome = Some(Outcome::Stopped);
                    turn.error = Some("Orson was closed while this was running.".into());
                    for s in turn.segments.iter_mut().filter(|s| s.end.is_none()) { s.end = Some(s.start); s.ok = Some(false); }
                    for p in turn.parts.iter_mut().filter(|p| matches!(p.state, PartState::Waiting | PartState::Working)) { p.state = PartState::Stopped; }
                }
                store.save_thread(&t)?;
            }
            state.threads.insert(t.id.clone(), t);
        }
        let gb = *MEMORY as f64 / 1_073_741_824.0;
        // Agents mostly wait on a model, but their test runs don't.
        let suits = std::thread::available_parallelism().map_or(4, |n| n.get()).min((gb / 2.5) as usize).clamp(2, MOST_AT_ONCE);
        let settings = store.settings();
        Ok(Arc::new_cyclic(|me| Engine {
            me: me.clone(), data_dir, helper, push, store: Mutex::new(store), state: Mutex::new(state), running: Mutex::default(),
            lanes: Slots::new(settings.at_once.unwrap_or(suits).clamp(1, MOST_AT_ONCE)), suits, settings: Mutex::new(settings), setups: Mutex::default(), signed_out: Mutex::default(), watching: Mutex::default(),
            teams: Mutex::default(), local: Slots::new(1), terms: Terms::default(), probing: Mutex::new(0), asked: AtomicU64::new(0), _lock: lock, offered: Mutex::default(), asking: Mutex::default(), resting: Mutex::default(), sites: Sites::default(), desk: desk::Counter::default(), newer: Mutex::default(), noting: Mutex::default(),
        }))
    }
    fn arc(&self) -> Arc<Engine> { self.me.upgrade().expect("the engine is running") }

    /// Stop this engine's threads and terminals.
    pub fn stop_all(&self) {
        for c in self.running.hold().values() { c.cancel(); }
        self.terms.close_under("");
    }
    /// Stop everything in this program that Orson started. Call before quitting.
    pub fn shutdown(&self) {
        self.stop_all();
        vm::shutdown();
        proc::kill_all();
        local::shutdown();
    }
    /// How much would be cut short by quitting now.
    pub fn busy(&self) -> usize { let agents = self.running.hold().len(); agents + self.setups.hold().values().filter(|s| s.running).count() }

    pub fn call(&self, c: Call) -> Res<Value> {
        fn out(v: impl Serialize) -> Res<Value> { serde_json::to_value(v).map_err(|e| e.to_string()) }
        match c {
            Call::State {} => {
                let s = self.state.hold();
                out(json!({
                    "projects": s.projects.values().collect::<Vec<_>>(), "threads": s.threads.values().collect::<Vec<_>>(), "machine": s.machine, "ideas": s.ideas.values().collect::<Vec<_>>(),
                    "settings": *self.settings.hold(), "room": Room { suits: self.suits, most: MOST_AT_ONCE }, "setups": self.setups.hold().values().collect::<Vec<_>>(), "newer": self.newer_version(),
                }))
            }
            // The user may have signed in somewhere else, so give those the benefit of the doubt.
            Call::Models { agent } => { self.ask_models(&agent); out(()) }
            Call::Refresh { installed } => { self.signed_out.hold().clear(); let e = self.arc(); std::thread::spawn(move || { if installed { proc::find_path(); } e.refresh() }); out(()) }
            Call::ChangeSettings { settings } => out(self.change_settings(settings)?),
            Call::SetUp { tool, need, cols, rows } => out(self.set_up(&tool, need, cols, rows)?),
            Call::SaveAgent { agent } => { agents::save_custom(&self.data_dir, agent)?; self.refresh(); out(()) }
            Call::RemoveAgent { id } => { agents::remove_custom(&self.data_dir, &id)?; self.refresh(); out(()) }
            Call::Watching { thread } => { *self.watching.hold() = thread; out(()) }
            Call::AddProject { path, init } => out(self.add_project(Path::new(&path), init)?),
            Call::EditProject { project } => out(self.edit_project(project)?),
            Call::RemoveProject { id } => out(self.remove_project(&id)?),
            Call::Checkout { project } => { let p = self.project(&project)?; let path = Path::new(&p.path); out(types::Checkout { branch: git::branch(path)?, dirty: git::dirty(path)?, remote: git::git(path, &["remote", "get-url", "origin"]).is_ok() }) }
            Call::Tree { project, most } => out(git::tree(Path::new(&self.project(&project)?.path), most.min(5_000))?),
            Call::Show { project, commit } => out(git::show(Path::new(&self.project(&project)?.path), &commit)?),
            Call::Files { project } => out(git::files(Path::new(&self.project(&project)?.path))?),
            Call::Standings { project } => out(self.standings(&project)),
            Call::Notes { project } => self.notes(&project),
            Call::KeepIdea { id, text } => out(self.keep_idea(&id, text)?),
            Call::DropIdea { id } => out(self.drop_idea(&id)?),
            Call::AskAgain { id } => out(self.ask_again(&id)?),
            Call::WriteNote { project, text, was } => out(self.write_note(&project, &text, was)?),
            Call::ForgetNote { project, text } => out(self.forget_note(&project, &text)?),
            Call::Picks { project } => out(self.picks(&project)?),
            Call::NewThread { project, message, place, check } => out(self.new_thread(&project, Message { from: None, ..message }, place, check)?),
            Call::Send { thread, message } => {
                let message = Message { from: None, ..message };
                out(match self.thread(&thread)?.part_of { Some(team) => self.send_to_part(&team, &thread, message)?, None => self.send(&thread, message)? })
            }
            Call::Unqueue { thread, index, text } => {
                let find = |t: &Thread| (0..=index).rev().find(|i| t.queue.get(*i).is_some_and(|m| m.text == text));
                out(self.edit(&thread, |t| find(t).map(|i| t.queue.remove(i)))?.ok_or("That message has already started")?)
            }
            Call::Stop { thread } => out(self.stop(&thread)?),
            Call::Undo { thread, turn } => out(self.undo(&thread, turn)?),
            Call::Rename { thread, title } => { let title = title.trim().to_string(); if title.is_empty() { return Err("Give it a name".into()); } out(self.edit(&thread, |t| t.title = title)?) }
            Call::SetCheck { thread, check } => { let check = self.valid_check(check)?; out(self.edit(&thread, |t| t.check = check)?) }
            Call::Seen { thread } => out(self.edit(&thread, |t| t.seen_at = now())?),
            Call::Archive { thread, archived } => { if archived { self.stop(&thread)?; self.terms.close_under(&thread); } out(self.edit(&thread, |t| t.archived = archived)?) }
            Call::Delete { thread } => { if self.thread(&thread)?.part_of.is_some() { return Err(OF_TEAM.into()); } out(self.delete(&thread)?) }
            Call::Events { thread } => out(self.store.hold().events(&thread)?),
            Call::Diff { thread, turn } => out(self.diff(&thread, turn)?),
            Call::Apply { thread } => out(self.apply(&thread)?),
            Call::Commit { thread, message, branch } => out(self.commit(&thread, &message, branch.trim())?),
            Call::Push { thread } => out(self.push_branch(&thread)?),
            Call::PullRequest { thread, title, body } => out(self.pull_request(&thread, &title, &body)?),
            Call::PullModel { tag } => { let e = self.arc(); out(local::pull(&tag, move || e.refresh_local())?) }
            Call::Sites { thread } => out(self.sites(&thread)?),
            Call::Serve { thread, cols, rows } => out(self.serve(&thread, cols, rows)?),
            Call::Desk { ask } => out(json!({ "able": self.able(ask.as_deref()), "desk": self.desk_now() })),
            Call::AnswerDesk { id, yes, always } => out(self.answer_desk(id, yes, always)?),
            Call::StopDesk {} => { self.stop_desk(); out(()) }
            Call::CarryOn {} => out(self.carry_on()?),
            Call::QuietDesk {} => { self.quiet_desk(); out(()) }
            Call::TermOpen { id, thread, project, cols, rows } => {
                let cwd = match thread { Some(t) => { let t = self.thread(&t)?; self.folder(&t)? } None => PathBuf::from(self.project(&project)?.path) };
                if !cwd.is_dir() { return Err("This thread's folder isn't ready yet. Send a message first.".into()); }
                out(self.terms.open(Open { id: &id, cwd: &cwd, what: What::Shell, cols, rows }, self.push.clone(), |_| {})?)
            }
            Call::TermWrite { id, data } => out(self.terms.write(&id, &data)),
            Call::TermResize { id, cols, rows } => out(self.terms.resize(&id, cols, rows)),
            Call::TermClose { id } => out(self.terms.close(&id)),
        }
    }

    // ---- What's on this computer

    /// Look at everything again. Once this returns, nothing known is older than the call.
    pub fn refresh(&self) {
        let me = self.asked.fetch_add(1, Ordering::SeqCst) + 1;
        let mut done = self.probing.hold();
        // Someone who started after this was asked has seen all there is to see.
        if *done >= me { return; }
        let upto = self.asked.load(Ordering::SeqCst);
        let (local, vm) = std::thread::scope(|s| { let (l, v) = (s.spawn(local::probe), s.spawn(vm::probe)); (l.join().unwrap(), v.join().unwrap()) });
        let mut agents = agents::probe(&local, &self.data_dir);
        for a in &mut agents { self.add_known(a); }
        let machine = Machine { agents, vm, local, sandbox: SANDBOX.clone() };
        {
            let mut s = self.state.hold();
            s.machine = Some(machine.clone());
            (self.push)(Push::Machine { machine });
        }
        *done = upto;
        drop(done);
        // Something that failed here may have been done elsewhere since.
        self.edit_setups(|all| all.retain(|tool, s| s.running || self.needs(tool).is_ok_and(|f| f.is_some_and(|f| f.need == s.need))));
    }
    /// Look at one thing again.
    fn look_at(&self, tool: &str) -> Res<()> {
        let _one = self.probing.hold();
        match tool {
            "vm" => { let vm = vm::probe(); self.edit_machine(|m| m.vm = vm); }
            "local" => self.refresh_local(),
            id => {
                let mut a = agents::probe_one(id, &self.data_dir)?;
                // It was just set up, perhaps with other models.
                if id == "hermes" { self.offered.hold().remove(id); }
                self.add_known(&mut a);
                self.edit_machine(|m| match m.agents.iter_mut().find(|x| x.id == a.id) { Some(x) => *x = a, None => m.agents.push(a) });
            }
        }
        Ok(())
    }
    /// What an agent said while it worked, since it doesn't say when asked.
    fn add_known(&self, a: &mut AgentInfo) {
        if a.ready && a.models == ["default"] && let Some(m) = self.offered.hold().get(&a.id) { also(a, m); }
        if a.ready && self.signed_out.hold().contains(&a.id) { self.sign_out(a); }
    }
    fn sign_out(&self, a: &mut AgentInfo) {
        (a.ready, a.reason) = (false, Some(agents::SIGNED_OUT.into()));
        a.fix = Agent::find(&a.id, &self.data_dir).ok().and_then(|a| setup::fix(&a, Need::SignIn));
    }
    fn refresh_local(&self) {
        let local = local::probe();
        self.edit_machine(|m| {
            if let Some(a) = m.agents.iter_mut().find(|a| a.id == "local") { *a = agents::local_info(&local); }
            m.local = local;
        });
    }
    /// Hermes Agent only says in a conversation. That takes a few seconds, so it's asked when someone wants to choose.
    fn ask_models(&self, agent: &str) {
        let _one = self.asking.hold();
        if agent != "hermes" || self.offered.hold().contains_key(agent) { return; }
        if !self.state.hold().machine.as_ref().is_some_and(|m| m.agents.iter().any(|a| a.id == agent && a.ready)) { return; }
        self.learn_models(agent, &hermes::models(&self.helper));
    }
    fn learn_models(&self, agent: &str, models: &[Offer]) {
        let mut models = models.to_vec();
        if agent == "hermes" { without_provider(&mut models); }
        let models = &models[..];
        if models.is_empty() || self.offered.hold().insert(agent.into(), models.to_vec()).is_some_and(|old| old == models) { return; }
        self.edit_machine(|m| if let Some(a) = m.agents.iter_mut().find(|a| a.id == agent && a.models == ["default"]) { also(a, models); });
    }
    /// Whether an agent turned out to be signed in, now that it had something to do.
    fn learn_signed_in(&self, agent: &Agent, yes: bool) {
        let quiet = agent.keeps_quiet();
        let news = if quiet { let mut out = self.signed_out.hold(); if yes { out.remove(agent.id()) } else { out.insert(agent.id().into()) } } else { !yes };
        if !news { return; }
        // The others can be asked.
        if yes || !quiet { let (e, id) = (self.arc(), agent.id().to_string()); std::thread::spawn(move || e.look_at(&id)); }
        else { self.edit_machine(|m| if let Some(a) = m.agents.iter_mut().find(|a| a.id == agent.id()) { self.sign_out(a); }); }
    }
    /// Change what's known about this computer, if anything is yet.
    fn edit_machine(&self, f: impl FnOnce(&mut Machine)) {
        let mut s = self.state.hold();
        let Some(m) = &mut s.machine else { return };
        f(m);
        (self.push)(Push::Machine { machine: m.clone() });
    }

    // ---- Settings

    pub fn settings(&self) -> Settings { self.settings.hold().clone() }
    fn change_settings(&self, new: Settings) -> Res<Settings> {
        for a in new.agent.iter().filter(|a| a.agent != AUTO).chain(new.auto.values()) { Agent::find(&a.agent, &self.data_dir)?; }
        let new = Settings { at_once: new.at_once.map(|n| n.clamp(1, MOST_AT_ONCE)), ..new };
        let mut s = self.settings.hold();
        self.store.hold().save_settings(&new)?;
        // Agents already at work carry on. The new number counts from the next one.
        self.lanes.resize(new.at_once.unwrap_or(self.suits));
        let told = std::mem::replace(&mut *s, new.clone()).tell_new;
        (self.push)(Push::Settings { settings: new.clone() });
        drop(s);
        if !new.apps { self.clear_desk(); }
        if new.tell_new != told { self.tell_newer(new.tell_new); }
        Ok(new)
    }

    // ---- Setting things up

    /// What a tool needs before it can be used, going by the last look at it.
    fn needs(&self, tool: &str) -> Res<Option<Fix>> {
        if tool != "vm" { Agent::find(tool, &self.data_dir)?; }
        let known = |s: &State| { let m = s.machine.as_ref()?; if tool == "vm" { Some(m.vm.fix.clone()) } else { m.agents.iter().find(|a| a.id == tool).map(|a| a.fix.clone()) } };
        known(&self.state.hold()).ok_or("Orson is still looking at what's on this computer. Try again in a moment.".into())
    }
    fn edit_setups(&self, f: impl FnOnce(&mut BTreeMap<String, Setup>)) {
        let mut s = self.setups.hold();
        let before = s.clone();
        f(&mut s);
        if *s != before { (self.push)(Push::Setups { setups: s.values().cloned().collect() }); }
    }
    fn set_up(&self, tool: &str, need: Option<Need>, cols: u16, rows: u16) -> Res<()> {
        let now = self.needs(tool)?;
        let fix = match (need, now) {
            (None, Some(f)) => f,
            (Some(n), Some(f)) if f.need == n => f,
            // Also when nothing is wrong: to switch accounts, or for a newer version.
            (Some(n @ (Need::SignIn | Need::Update)), f) if tool != "vm" && f.as_ref().is_none_or(|f| f.need != Need::Install) => setup::fix(&Agent::find(tool, &self.data_dir)?, n).ok_or("Orson doesn't know how to do that for this agent")?,
            (None, None) => return Err("That's ready to use already".into()),
            _ => return Err("That isn't what it needs right now".into()),
        };
        let command = fix.command.ok_or_else(|| format!("This has to be done by hand. {} says how.", fix.page.unwrap_or("Its maker".into())))?;
        let term = format!("setup:{tool}");
        let mut started = false;
        self.edit_setups(|all| if all.get(tool).is_none_or(|s| !s.running) {
            started = true;
            all.insert(tool.into(), Setup { tool: tool.into(), need: fix.need, term: term.clone(), running: true, error: None });
        });
        if !started { return Ok(()); }
        let (e, name) = (self.arc(), tool.to_string());
        // Somewhere empty, since some agents ask about the folder they're opened in.
        let r = self.terms.open(Open { id: &term, cwd: &self.data_dir.join("setup"), what: What::Command(&command), cols, rows }, self.push.clone(), move |end| e.set_up_ended(&name, fix.need, end));
        if r.is_err() { self.edit_setups(|all| { all.remove(tool); }); }
        r
    }
    /// The command is over. Whether it worked is for the tool itself to show.
    fn set_up_ended(&self, tool: &str, need: Need, end: End) {
        if need == Need::SignIn { self.signed_out.hold().remove(tool); } else { proc::find_path(); }
        let _ = self.look_at(tool);
        let left = self.needs(tool).ok().flatten().is_some_and(|f| f.need == need);
        let error = if end.closed || !(left || (need == Need::Update && !end.ok)) { None }
            else if !end.ok && !end.words.is_empty() { Some(end.words) }
            else { Some(match need {
                Need::Install => "It finished, but Orson can't find what it installed.",
                Need::SignIn => "It finished, but you're not signed in yet.",
                Need::Update => "It finished, but that didn't solve it.",
                Need::Start => "It finished, but it isn't running.",
            }.into()) };
        self.edit_setups(|all| match error { Some(e) => if let Some(s) = all.get_mut(tool) { (s.running, s.error) = (false, Some(e)); }, None => { all.remove(tool); } });
    }

    // ---- Looking at what a thread makes

    fn sites(&self, id: &str) -> Res<Value> {
        let t = self.thread(id)?;
        let folder = self.folder(&t)?;
        let start = self.project(&t.project_id)?.serve_cmd.unwrap_or_else(|| git::serves(&folder));
        Ok(json!({ "running": self.sites.look(&folder, &self.data_dir), "start": start, "on": self.terms.has(&format!("{id}:site")) }))
    }
    /// Like a check, this runs what an agent wrote, so it gets the same bounds as the thread.
    fn serve(&self, id: &str, cols: u16, rows: u16) -> Res<()> {
        let t = self.thread(id)?;
        let p = self.project(&t.project_id)?;
        let b = self.bounds(&p, id, t.place, true)?;
        if !b.worktree.is_dir() { return Err("This thread's folder isn't ready yet. Send a message first.".into()); }
        let cmd = p.serve_cmd.clone().unwrap_or_else(|| git::serves(&b.worktree));
        if cmd.is_empty() { return Err("Orson doesn't know how to start this project. You can say how in its settings.".into()); }
        let confined = t.access != Access::Full;
        if confined && !SANDBOX.ready { return Err(SANDBOX.reason.clone().unwrap_or("Orson has no way to confine this here.".into())); }
        let (argv, mut env, unset) = self.confined(os::shell(&cmd), &b, confined);
        // A terminal on Windows can't pass on a line for cmd the way it's written.
        #[cfg(windows)]
        let argv = if confined { argv } else { [vec![self.helper.to_string_lossy().into(), "go".into()], argv].concat() };
        // It gets looked at in Orson, so it shouldn't open a browser of its own.
        env.extend([("BROWSER", "none"), ("ORSON_PROJECT", &b.project.to_string_lossy())].map(|(k, v)| (k.to_string(), v.to_string())));
        self.terms.open(Open { id: &format!("{id}:site"), cwd: &b.worktree, what: What::Exactly { argv, env, unset }, cols, rows }, self.push.clone(), |_| {})
    }

    // ---- Telling the user

    /// Let the user know how a thread came out, unless they can see it or don't want to hear it.
    fn announce(&self, t: &Thread) {
        let Some(turn) = t.turns.last().filter(|_| t.part_of.is_none()) else { return };
        let who = if turn.parts.is_empty() { turn.agent_name.clone() } else { "The team".into() };
        let files = match turn.files.len() { 0 => None, 1 => Some("changed 1 file".to_string()), n => Some(format!("changed {n} files")) };
        let (news, body) = match (turn.outcome, turn.passed) {
            (Some(Outcome::Error), _) => (News::Error, format!("{who} couldn't go on: {}", proc::head(turn.error.as_deref().and_then(|e| e.lines().find(|l| !l.trim().is_empty())).unwrap_or("it stopped").trim(), 160))),
            (Some(Outcome::Done), Some(false)) => (News::Failing, format!("Tests still fail after {}.", if turn.attempts == 1 { "one try".into() } else { format!("{} tries", turn.attempts) })),
            (Some(Outcome::Done), Some(true)) => (News::Done, format!("{who} {}. Tests pass.", files.unwrap_or("finished".into()))),
            (Some(Outcome::Done), None) => (News::Done, format!("{who} {}.", files.unwrap_or("answered".into()))),
            // Stopped by the user, who knows.
            _ => { self.desk_done(&t.id, None); return }
        };
        // The island says it if that's where the user was following along.
        if self.desk_done(&t.id, Some((&body, news == News::Done))) && news == News::Done { return; }
        let wanted = { let s = self.settings.hold(); if news == News::Done { s.tell_done } else { s.tell_stuck } };
        if !wanted || self.watching.hold().as_ref() == Some(&t.id) { return; }
        let project = self.project(&t.project_id).map_or(String::new(), |p| p.name);
        (self.push)(Push::Notice { notice: Notice { thread: t.id.clone(), news, project, title: t.title.clone(), body } });
    }

    // ---- Projects

    fn project(&self, id: &str) -> Res<Project> { self.state.hold().projects.get(id).cloned().ok_or("That project is no longer in Orson".into()) }
    fn put_project(&self, p: Project) -> Res<Project> {
        let mut s = self.state.hold();
        self.store.hold().save_project(&p)?;
        s.projects.insert(p.id.clone(), p.clone());
        (self.push)(Push::Project { project: p.clone() });
        Ok(p)
    }
    fn add_project(&self, path: &Path, init: bool) -> Res<Project> {
        if !path.is_dir() { return Err("That folder doesn't exist".into()); }
        git::vet(path)?;
        if git::root(path).is_err() {
            if !init { return Err("not-git".into()); }
            git::start_repo(path)?;
        }
        let path = os::real(&git::root(path)?).map_err(|e| e.to_string())?;
        if git::head(&path).is_err() {
            if !init { return Err("not-git".into()); }
            git::start_repo(&path)?;
        }
        let text = path.to_string_lossy().into_owned();
        if let Some(p) = self.state.hold().projects.values().find(|p| p.path == text) { return Ok(p.clone()); }
        let (check_cmd, setup_cmd, vm_image, vm_setup) = git::detect(&path);
        let (check_in, tries) = (None, 3);
        self.put_project(Project { id: new_id(), name: path.file_name().map_or(text.clone(), |n| n.to_string_lossy().into()), path: text, check_cmd, setup_cmd, vm_image, vm_setup, check_in, tries, serve_cmd: None, reads: vec![], created_at: now() })
    }
    fn edit_project(&self, new: Project) -> Res<Project> {
        let old = self.project(&new.id)?;
        let mut reads = vec![];
        for r in new.reads.iter().map(|r| r.trim()).filter(|r| !r.is_empty()) {
            let full = os::expand(r);
            if !full.is_absolute() || !full.is_dir() { return Err(format!("There's no folder at {r}. Write out the whole path, like ~/Projects/shared.")); }
            reads.push(r.to_string());
        }
        let name = if new.name.trim().is_empty() { old.name } else { new.name.trim().into() };
        // The folder is fixed: existing threads are worktrees of it.
        self.put_project(Project { name, check_cmd: new.check_cmd.trim().into(), setup_cmd: new.setup_cmd.trim().into(), vm_image: new.vm_image.trim().into(), vm_setup: new.vm_setup.trim().into(), check_in: new.check_in, serve_cmd: new.serve_cmd.map(|c| c.trim().to_string()).filter(|c| !c.is_empty()), tries: new.tries.clamp(1, 10), reads, ..old })
    }
    /// Forget a project and its threads. The user's folder is left alone.
    fn remove_project(&self, id: &str) -> Res<()> {
        let p = self.project(id)?;
        let threads: Vec<String> = self.state.hold().threads.values().filter(|t| t.project_id == id && t.part_of.is_none()).map(|t| t.id.clone()).collect();
        for t in threads { self.delete(&t)?; }
        self.store.hold().delete("projects", id)?;
        self.drop_memory(&p);
        let mut s = self.state.hold();
        s.projects.remove(id);
        Ok(())
    }

    // ---- Threads

    fn thread(&self, id: &str) -> Res<Thread> { self.state.hold().threads.get(id).cloned().ok_or("That thread no longer exists".into()) }
    /// Change a thread, save it, and tell the interface. Holding the lock throughout keeps updates in order.
    fn edit<T>(&self, id: &str, f: impl FnOnce(&mut Thread) -> T) -> Res<T> {
        let mut s = self.state.hold();
        let t = s.threads.get_mut(id).ok_or("That thread no longer exists")?;
        let r = f(t);
        self.store.hold().save_thread(t)?;
        (self.push)(Push::Thread { thread: t.clone() });
        Ok(r)
    }
    fn edit_turn<T>(&self, id: &str, n: u32, f: impl FnOnce(&mut Turn) -> T) -> Res<T> {
        self.edit(id, |t| t.turns.iter_mut().find(|t| t.n == n).map(f))?.ok_or("That message no longer exists".into())
    }
    fn log(&self, thread: &str, turn: u32, kind: Kind, title: Option<String>, body: &str, ok: Option<bool>) {
        let mut e = Event { id: 0, thread_id: thread.into(), turn, at: now(), kind, title, body: body.into(), ok };
        // Fails only if the thread was deleted meanwhile, and then nobody is reading.
        if self.store.hold().add_event(&mut e).is_ok() { (self.push)(Push::Event { event: e }); }
    }
    fn folder(&self, t: &Thread) -> Res<PathBuf> {
        Ok(match t.place { Place::Worktree => self.data_dir.join("worktrees").join(&t.id), Place::Here => self.project(&t.project_id)?.path.into() })
    }
    fn bounds(&self, project: &Project, key: &str, place: Place, can_write: bool) -> Res<Bounds> {
        let (path, tmp) = (PathBuf::from(&project.path), self.data_dir.join("tmp").join(key));
        std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
        let common_dir = git::common_dir(&path)?;
        let separate = place == Place::Worktree;
        Ok(Bounds {
            others: self.state.hold().projects.values().filter(|p| p.id != project.id).map(|p| PathBuf::from(&p.path)).collect(),
            reads: project.reads.iter().map(|r| os::expand(r)).collect(),
            git_dir: separate.then(|| common_dir.join("worktrees").join(key)),
            worktree: if separate { self.data_dir.join("worktrees").join(key) } else { path.clone() },
            project: path, common_dir, tmp, data_dir: self.data_dir.clone(), can_write,
            profile: Profile::default(), other_logins: agents::other_logins(""), programs: vec![self.helper.clone()],
        })
    }
    fn snapshots(&self, b: &Bounds, key: &str) -> Snapshots { Snapshots { common_dir: b.common_dir.clone(), worktree: b.worktree.clone(), index: self.data_dir.join("index").join(key) } }
    fn valid_check(&self, c: Check) -> Res<Check> {
        if c.run_in == RunIn::Vm && !c.cmd.trim().is_empty() && !vm::ready() { return Err("Checks can't run in a VM, because no VM tool is running".into()); }
        Ok(Check { cmd: c.cmd.trim().into(), run_in: c.run_in, tries: c.tries.clamp(1, 10) })
    }
    fn valid_message(&self, m: Message) -> Res<Message> {
        let text = m.text.trim().to_string();
        if text.is_empty() { return Err("Write a message first".into()); }
        if m.agent != AUTO { Agent::find(&m.agent, &self.data_dir)?; }
        if m.access != Access::Full && !SANDBOX.ready && std::env::var_os("ORSON_UNCONFINED").is_none() {
            return Err(format!("{} Or choose full access to let the agent run unconfined.", SANDBOX.reason.as_deref().unwrap_or("Agents can't be confined here.")));
        }
        Ok(Message { text, ..m })
    }

    fn make_thread(&self, p: &Project, m: &Message, place: Place, check: Check, base: &str, part: Option<(&str, &str)>) -> Res<Thread> {
        let line = part.map_or(m.text.as_str(), |p| p.1).lines().find(|l| !l.trim().is_empty()).unwrap_or("New thread").trim();
        let title = name_for(line);
        let t = Thread {
            id: new_id(), project_id: p.id.clone(), title, agent: m.agent.clone(), agent_name: self.name_of(&m.agent), model: m.model.clone(), access: m.access,
            place, check, base: base.into(), base_branch: git::branch(Path::new(&p.path))?, ready: place == Place::Here, status: Status::Idle, turns: vec![], sessions: BTreeMap::new(), queue: vec![],
            files: vec![], flags: vec![], commit: None, left: None, applied: None, branch: None, branched: None, pushed: false, pr_url: None,
            team: m.team.clone(), auto: m.agent == AUTO, part_of: part.map(|p| p.0.into()), joins: vec![], created_at: now(), updated_at: now(), seen_at: now(), archived: false,
        };
        let mut s = self.state.hold();
        self.store.hold().save_thread(&t)?;
        s.threads.insert(t.id.clone(), t.clone());
        (self.push)(Push::Thread { thread: t.clone() });
        Ok(t)
    }
    fn new_thread(&self, project: &str, m: Message, place: Place, check: Option<Check>) -> Res<Thread> {
        let (p, m) = (self.project(project)?, self.valid_message(m)?);
        let check = self.valid_check(check.unwrap_or_else(|| Check { cmd: p.check_cmd.clone(), run_in: p.check_in.unwrap_or(if vm::ready() { RunIn::Vm } else { RunIn::Host }), tries: p.tries }))?;
        self.valid_team(&m, place)?;
        let base = git::head(Path::new(&p.path))?;
        let t = self.make_thread(&p, &m, place, check, &base, None)?;
        self.send(&t.id, m)?;
        self.thread(&t.id)
    }

    /// If the agent is gone by now, its id has to do. Working on something will say what's wrong.
    fn name_of(&self, agent: &str) -> String { if agent == AUTO { "Auto".into() } else { Agent::find(agent, &self.data_dir).map_or(agent.into(), |a| a.name().to_string()) } }
    /// Hand a message to the thread's agent, or line it up behind the current one.
    fn send(&self, id: &str, m: Message) -> Res<()> {
        let m = self.valid_message(m)?;
        self.valid_team(&m, self.thread(id)?.place)?;
        let mut running = self.running.hold();
        self.edit(id, |t| { t.queue.push(m); t.archived = false; })?;
        self.wake(id, &mut running);
        Ok(())
    }
    /// Start on the messages waiting in a thread, unless it's at it already.
    fn wake(&self, id: &str, running: &mut HashMap<String, Cancel>) {
        if running.contains_key(id) { return; }
        running.insert(id.into(), Cancel::default());
        let (e, id) = (self.arc(), id.to_string());
        std::thread::spawn(move || e.work_through(&id));
    }
    fn work_through(&self, id: &str) {
        loop {
            let (n, m, cancel) = {
                // Checking for more work and signing off have to be one step, or a message could slip between them.
                let mut running = self.running.hold();
                match self.begin(id) {
                    Ok(Some((n, m))) => { let cancel = Cancel::default(); running.insert(id.into(), cancel.clone()); (n, m, cancel) }
                    r => {
                        // Couldn't be saved, so say so instead of looking busy forever.
                        if let Err(e) = r { self.finish(id, Outcome::Error, Some(e)); }
                        running.remove(id);
                        let last = self.thread(id);
                        drop(running);
                        if let Ok(t) = last { self.announce(&t); }
                        return;
                    }
                }
            };
            self.log(id, n, Kind::User, None, &m.text, None);
            // Whatever goes wrong in here, the thread has to become usable again.
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.turn(id, n, self.assign(id, n, &m, &cancel)?, m.agent == AUTO, &cancel))).unwrap_or(Err("Orson ran into a bug of its own while working on this.".into()));
            let outcome = if cancel.cancelled() { Outcome::Stopped } else if r.is_err() { Outcome::Error } else { Outcome::Done };
            let error = r.err().filter(|_| outcome == Outcome::Error);
            if let Some(e) = &error { self.log(id, n, Kind::Error, None, e, None); }
            self.finish(id, outcome, error);
        }
    }
    fn finish(&self, id: &str, outcome: Outcome, error: Option<String>) {
        let _ = self.edit(id, |t| {
            t.status = Status::Idle;
            t.updated_at = now();
            if let Some(turn) = t.turns.last_mut().filter(|t| t.ended_at.is_none()) {
                (turn.ended_at, turn.outcome, turn.error) = (Some(now()), Some(outcome), error);
                for s in turn.segments.iter_mut().filter(|s| s.end.is_none()) { (s.end, s.ok) = (Some(now()), Some(false)); }
            }
        });
    }
    /// Turn the next waiting message into a turn, in one step so it's never in neither place.
    fn begin(&self, id: &str) -> Res<Option<(u32, Message)>> {
        self.edit(id, |t| {
            if t.queue.is_empty() { return None; }
            let m = t.queue.remove(0);
            let n = t.turns.last().map_or(1, |t| t.n + 1);
            let name = self.name_of(&m.agent);
            t.auto = m.agent == AUTO;
            (t.agent, t.agent_name, t.model, t.access, t.team, t.status, t.updated_at) = (m.agent.clone(), name.clone(), m.model.clone(), m.access, m.team.clone(), Status::Queued, now());
            t.turns.push(Turn {
                n, prompt: m.text.clone(), agent: m.agent.clone(), agent_name: name, model: m.model.clone(), access: m.access, started_at: now(), ended_at: None, outcome: None, error: None,
                attempts: 0, passed: None, before: None, after: None, files: vec![], segments: vec![], undone: false, tokens: 0, cost: 0.0, from: m.from.clone(), parts: vec![], auto: None,
            });
            Some((n, m))
        })
    }
    /// Stop now. Returns messages that were still waiting, so they aren't lost.
    fn stop(&self, id: &str) -> Res<Vec<Message>> {
        let running = self.running.hold();
        let waiting = if self.thread(id)?.queue.is_empty() { vec![] } else { self.edit(id, |t| std::mem::take(&mut t.queue))? };
        if let Some(c) = running.get(id) { c.cancel(); }
        Ok(waiting)
    }
    fn settle(&self, id: &str) -> Res<()> {
        for _ in 0..300 {
            if !self.running.hold().contains_key(id) { return Ok(()); }
            std::thread::sleep(Duration::from_millis(50));
        }
        Err("The agent is still stopping. Try again in a moment.".into())
    }
    fn idle(&self, id: &str) -> Res<Thread> {
        if self.running.hold().contains_key(id) { return Err("Wait for the agent to finish, or stop it first".into()); }
        self.thread(id)
    }
    fn delete(&self, id: &str) -> Res<()> {
        self.stop(id)?;
        self.settle(id)?;
        self.terms.close_under(id);
        let parts: Vec<String> = self.state.hold().threads.values().filter(|t| t.part_of.as_deref() == Some(id)).map(|t| t.id.clone()).collect();
        for p in parts { self.delete(&p)?; }
        let t = self.thread(id)?;
        if let Ok(p) = self.project(&t.project_id) { self.clean(Path::new(&p.path), id); }
        let mut s = self.state.hold();
        self.store.hold().delete("threads", id)?;
        s.threads.remove(id);
        (self.push)(Push::ThreadDeleted { id: id.into() });
        Ok(())
    }
    /// Remove what Orson made for a thread. Only ever touches its own data folder and refs.
    fn clean(&self, project: &Path, key: &str) {
        self.tidy(project, key);
        if let Ok(refs) = git::git(project, &["for-each-ref", "--format=%(refname)", &format!("refs/orson/{key}/")]) {
            for r in refs.lines() { let _ = git::git(project, &["update-ref", "-d", r]); }
        }
    }
    /// Remove a thread's folder but keep its commits, so its changes can still be looked at.
    fn tidy(&self, project: &Path, key: &str) {
        let dir = self.data_dir.join("worktrees").join(key);
        git::remove_worktree(project, &dir);
        let _ = std::fs::remove_dir_all(self.data_dir.join("tmp").join(key));
        let _ = std::fs::remove_file(self.data_dir.join("index").join(key));
    }

    // ---- One turn

    fn timed<T>(&self, id: &str, n: u32, phase: Phase, status: Status, attempt: u32, f: impl FnOnce() -> T, ok: impl FnOnce(&T) -> bool) -> Res<T> {
        self.edit(id, |t| { t.status = status; if let Some(t) = t.turns.last_mut() { t.segments.push(Segment { phase, attempt, start: now(), end: None, ok: None }); } })?;
        let r = f();
        let ok = ok(&r);
        self.edit_turn(id, n, |t| if let Some(s) = t.segments.last_mut() { s.end = Some(now()); s.ok = Some(ok); })?;
        Ok(r)
    }
    fn shell(&self, cmd: &str, b: &Bounds, confined: bool, cancel: &Cancel) -> proc::Output {
        let (argv, mut env, unset) = self.confined(os::shell(cmd), b, confined && SANDBOX.ready);
        // So a setup command can fetch what git leaves out, like cp "$ORSON_PROJECT/.env" .
        env.extend([("CI", "1"), ("FORCE_COLOR", "0"), ("ORSON_PROJECT", &b.project.to_string_lossy())].map(|(k, v)| (k.to_string(), v.to_string())));
        proc::run(Run { env, unset, cancel: Some(cancel), ..Run::new(&argv, &b.worktree, CHECK_TIMEOUT) })
    }
    /// The command, and what to add to and drop from its environment.
    fn confined(&self, argv: Vec<String>, b: &Bounds, yes: bool) -> (Vec<String>, Vec<(String, String)>, Vec<String>) {
        let tmp: Vec<_> = if cfg!(windows) { &["TEMP", "TMP"][..] } else { &["TMPDIR"] }.iter().map(|k| (k.to_string(), b.tmp.to_string_lossy().into_owned())).collect();
        if !yes { return (argv, tmp, vec![]); }
        let names = std::env::vars_os().filter_map(|(k, _)| k.into_string().ok());
        (confine(argv, b), [sandbox::cache_env(&self.data_dir), sandbox::npm_settings(&self.data_dir).into_iter().collect(), tmp].concat(), sandbox::hidden_env(&b.profile, names))
    }
    fn prepare(&self, p: &Project, b: &Bounds, base: &str, cancel: &Cancel) -> Res<()> {
        // A first try that was stopped halfway leaves a folder behind.
        git::remove_worktree(&b.project, &b.worktree);
        git::add_worktree(&b.project, &b.worktree, base)?;
        if p.setup_cmd.is_empty() { return Ok(()); }
        let r = self.shell(&p.setup_cmd, b, true, cancel);
        if r.ok() || cancel.cancelled() { return Ok(()); }
        Err(format!("Setup failed: {}\n{}", p.setup_cmd, tail(strip_ansi(&r.text).trim(), 3_000)))
    }
    fn check(&self, p: &Project, c: &Check, b: &Bounds, commit: &str, confined: bool, cancel: &Cancel) -> Res<(proc::Output, String)> {
        let r = match c.run_in {
            RunIn::Vm => vm::check(&self.data_dir, &b.project, commit, &p.vm_image, &p.vm_setup, &c.cmd, cancel)?,
            RunIn::Host => self.shell(&c.cmd, b, confined, cancel),
        };
        let text = format!("{}{}", strip_ansi(r.text.trim()), if r.timed_out { "\n[Stopped: the check took too long]" } else { "" });
        Ok((r, text))
    }

    /// Room to run an agent. None if cancelled while waiting for it.
    fn room(&self, agent: &str, cancel: &Cancel) -> Option<(Option<vm::Slot<'_>>, vm::Slot<'_>)> {
        let local = if agent == "local" { Some(self.local.take(cancel)?) } else { None };
        Some((local, self.lanes.take(cancel)?))
    }
    /// With `auto`, someone else takes over if the agent can't go on.
    fn turn(&self, id: &str, n: u32, mut m: Message, auto: bool, cancel: &Cancel) -> Res<()> {
        let Some(mut _room) = self.room(&m.agent, cancel) else { return Ok(()) };
        let mut t = self.thread(id)?;
        let p = self.project(&t.project_id)?;
        let mut b = self.bounds(&p, id, t.place, true)?;
        if !t.ready {
            self.timed(id, n, Phase::Setup, Status::Setup, 0, || self.prepare(&p, &b, &t.base, cancel), |r| r.is_ok())??;
            if cancel.cancelled() { return Ok(()); }
            // A stopped part's folder is gone by now, but not what it did there.
            if let Some(c) = &t.commit && git::tree_of(&b.project, c)? != git::tree_of(&b.project, &t.base)? { let s = self.snapshots(&b, id); s.restore(&t.base, &s.now(&t.base)?, c)?; }
            self.edit(id, |t| t.ready = true)?;
        }
        let snaps = self.snapshots(&b, id);
        let mut ask = m.from.as_ref().map_or(m.text.clone(), |f| team::framed(f, &m.text));
        if t.part_of.is_some() && n > 1 && self.catch_up(&t, &b, &snaps)? {
            t = self.thread(id)?;
            ask = format!("[Orson: your copy now has the team's latest work in it too, so git shows changes that aren't yours.]\n\n{ask}");
        }
        let before = snaps.take(&t.base, &format!("refs/orson/{id}/{n}-before"), &m.text)?;
        // In the user's own folder, the thread starts from whatever was there, committed or not.
        let base = if t.place == Place::Here && t.commit.is_none() { before.commit.clone() } else { t.base.clone() };
        self.edit(id, |t| { t.base = base.clone(); t.left = Some(before.tree.clone()); if let Some(t) = t.turns.last_mut() { t.before = Some(before.commit.clone()); } })?;

        let left = self.left_over(&t, n, &m);
        if !left.is_empty() { m.team = self.members_of(&left, &m.agent); }
        let begun = !m.team.is_empty() || !left.is_empty();
        if begun {
            let j = &Job { id, n, m: &m, p: &p, cancel };
            let plan = if left.is_empty() { self.plan(j, &mut b)?.map(team::Plan::New) } else { Some(team::Plan::Left(left)) };
            ask = match plan {
                // The parts need the room this would otherwise hold on to.
                Some(plan) if !cancel.cancelled() => {
                    drop(_room);
                    let ask = self.timed(id, n, Phase::Team, Status::Team, 0, || self.teamwork(j, &b, &snaps, &base, plan), |r| r.is_ok())??;
                    let Some(room) = self.room(&m.agent, cancel) else { return Ok(()) };
                    _room = room;
                    ask
                }
                _ => "You're doing this one yourself, then. Go ahead.".into(),
            };
            if cancel.cancelled() { return Ok(()); }
        }

        let confined = m.access != Access::Full;
        let check = t.check.clone();
        let checks = !check.cmd.is_empty() && m.access != Access::Read;
        let (mut tried, mut attempt, mut told, mut gone) = (None, 1, begun, vec![]);
        loop {
            let j = &Job { id, n, m: &m, p: &p, cancel };
            self.edit_turn(id, n, |t| t.attempts = attempt)?;
            b.can_write = m.access != Access::Read;
            let r = self.timed(id, n, Phase::Work, Status::Working, attempt, || self.consult(j, &b, &ask, told, false), |r| r.as_ref().is_ok_and(|r| r.error.is_none()))??;
            b.can_write = true;

            // Save the files whatever happened, so there is always something to look at and undo to.
            let after = snaps.take(&base, &format!("refs/orson/{id}/{n}-after"), &m.text)?;
            let changed = self.keep(id, &b.project, &base, &after)?;
            if cancel.cancelled() { return Ok(()); }
            if let Some(e) = r.error {
                let Some(next) = (if auto { self.next_after(id, n, &m, &mut gone, &e)? } else { None }) else { return Err(e) };
                let so_far = if attempt > 1 { format!("{}\n\n{ask}", m.text) } else { ask };
                ask = format!("{so_far}\n\n[Orson: {} started on this but couldn't go on. What it changed so far, if anything, is in this folder.]", self.name_of(&m.agent));
                // A local model waits for a different kind of room.
                drop(_room);
                let Some(room) = self.room(&next.agent, cancel) else { return Ok(()) };
                (_room, m, told) = (room, next, false);
                continue;
            }
            if !checks || !changed { return Ok(()); }
            // Part of a team's work can fail because of what isn't in yet. Then it's right to change nothing.
            if t.part_of.is_some() && tried.replace(after.tree.clone()) == Some(after.tree.clone()) { return Ok(()); }
            let (out, text) = self.timed(id, n, Phase::Check, Status::Checking, attempt, || self.check(&p, &check, &b, &after.commit, confined, cancel), |r| r.as_ref().is_ok_and(|r| r.0.ok()))??;
            let left = snaps.now(&base)?;
            self.edit(id, |t| t.left = Some(left))?;
            if cancel.cancelled() { return Ok(()); }
            self.log(id, n, Kind::Check, Some(check.cmd.clone()), tail(&text, 20_000), Some(out.ok()));
            self.edit_turn(id, n, |t| t.passed = Some(out.ok()))?;
            if out.ok() || attempt >= check.tries { return Ok(()); }
            self.log(id, n, Kind::Retry, None, &format!("Sent the failure back to {}. Try {} of {}.", Agent::find(&m.agent, &self.data_dir)?.name(), attempt + 1, check.tries), None);
            (attempt, told) = (attempt + 1, true);
            ask = format!("`{}` failed{} when Orson ran it {}. The end of its output:\n\n{}\n\nFix the cause. Don't weaken, skip or delete tests to get a pass.{}",
                check.cmd, out.code.map_or(String::new(), |c| format!(" with exit code {c}")), place_words(check.run_in), tail(&text, 6_000),
                if t.part_of.is_some() { " If it only fails because another part of the team's work isn't in yet, say so and change nothing." } else { "" });
        }
    }
    /// Ask the agent, and note what it cost and how to carry on with it.
    fn consult(&self, j: &Job, b: &Bounds, ask: &str, retry: bool, aside: bool) -> Res<Result_> {
        let known = self.known(j.p);
        let told = std::cell::Cell::new(false);
        let go = || {
            let (prompt, tell) = self.compose(j.id, j.n, j.p, ask, retry, &known)?;
            if tell && known.count > 0 && !retry && !told.get() { self.log(j.id, j.n, Kind::Known, Some(known.count.to_string()), known.list.trim_end(), None); }
            told.set(told.get() || tell);
            self.ask(j, b, &prompt, aside)
        };
        // Someone who wasn't told this time still goes by what they heard before.
        let heard = |t: &Thread| if told.get() { known.mark.clone() } else { t.sessions.get(&j.m.agent).map(|s| s.notes.clone()).unwrap_or_default() };
        let mut r = go()?;
        if r.lost && !j.cancel.cancelled() {
            // Its memory of this thread is gone. The thread itself isn't, so start it over with that.
            self.edit(j.id, |t| t.sessions.remove(&j.m.agent))?;
            r = go()?;
        }
        if r.ran_out && !j.cancel.cancelled() {
            // That can happen in the middle of a long job. It gets renewed before it starts again, and then goes on.
            let first = r;
            r = match &first.session {
                Some(s) if !first.quiet => {
                    let apps = self.apps_on(j.m.access);
                    self.edit(j.id, |t| { let notes = heard(t); t.sessions.insert(j.m.agent.clone(), Session { id: s.clone(), turn: j.n, spent: 0.0, apps, notes }) })?;
                    self.ask(j, b, "Your sign-in ran out while you were working. It's been renewed. Carry on where you stopped.", aside)?
                }
                _ => go()?,
            };
            (r.tokens, r.cost, r.said) = (r.tokens + first.tokens, r.cost + first.cost, [first.said, r.said].concat());
            if r.ran_out { r.error = Some(format!("{} couldn't renew its sign-in. Open a terminal, run `claude` once, then try again.", self.name_of(&j.m.agent))); }
        }
        self.learn_models(&j.m.agent, &r.models);
        let apps = self.apps_on(j.m.access);
        self.edit(j.id, |t| {
            // Once it knows, it knows.
            let notes = heard(t);
            let apps = apps || t.sessions.get(&j.m.agent).is_some_and(|s| s.apps);
            let old = t.sessions.get(&j.m.agent).filter(|s| Some(&s.id) == r.session.as_ref()).map_or(0.0, |s| s.spent);
            let spent = r.spent.unwrap_or(old);
            if let Some(s) = &r.session { t.sessions.insert(j.m.agent.clone(), Session { id: s.clone(), turn: j.n, spent, apps, notes }); }
            if let Some(t) = t.turns.last_mut() { t.tokens += r.tokens; t.cost += r.cost + if spent >= old { spent - old } else { spent }; }
        })?;
        Ok(r)
    }
    /// Take a snapshot as where the thread stands now. Says whether this turn has changed anything.
    fn keep(&self, id: &str, project: &Path, base: &str, now: &Snap) -> Res<bool> {
        let t = self.thread(id)?;
        let before = t.turns.last().and_then(|t| t.before.clone()).unwrap_or(base.into());
        let mine = git::stats(project, &before, &now.commit)?;
        let mut all = git::stats(project, base, &now.commit)?;
        // A part's base moves along with the team, so what it already handed in has to be added.
        for f in t.joins.iter().map(|(a, b)| git::stats(project, a, b)).collect::<Res<Vec<_>>>()?.into_iter().flatten() {
            match all.iter_mut().find(|x| x.path == f.path) { Some(x) => { x.added += f.added; x.removed += f.removed; } None => all.push(f) }
        }
        let (flags, changed) = (git::flags(project, base, &now.commit, &all), !mine.is_empty());
        self.edit(id, |t| {
            (t.commit, t.left, t.files, t.flags) = (Some(now.commit.clone()), Some(now.tree.clone()), all, flags);
            if let Some(t) = t.turns.last_mut() { t.after = Some(now.commit.clone()); t.files = mine; }
        })?;
        Ok(changed)
    }

    /// What the agent needs to know, given what it already remembers. Also says whether the notes about the project are part of it.
    fn compose(&self, id: &str, n: u32, p: &Project, ask: &str, retry: bool, known: &Known) -> Res<(String, bool)> {
        let t = self.thread(id)?;
        let turn = t.turns.last().ok_or("No message to answer")?;
        let session = t.sessions.get(&turn.agent).filter(|_| Agent::find(&turn.agent, &self.data_dir).is_ok_and(|a| a.remembers()));
        if retry && session.is_some_and(|s| s.turn == n) { return Ok((ask.into(), false)); }
        let missed = self.history(&t, session.map_or(0, |s| s.turn), n)?;
        let access = |a| if a == Access::Read { "You can look at anything here, but you can't change files. Answer or propose, and leave the changing for later." } else { "You can change files here." };
        if let Some(s) = session {
            let mut out = String::new();
            if !missed.is_empty() { out += &format!("[Orson: since your last reply, this conversation carried on with another agent.]\n\n{missed}\n---\n\n"); }
            let last = t.turns.iter().find(|x| x.n == s.turn).map(|x| x.access);
            if last.is_some_and(|a| (a == Access::Read) != (turn.access == Access::Read)) { out += &format!("[Orson: {}]\n\n", access(turn.access)); }
            // It was turned on after this began.
            if self.apps_on(turn.access) && !s.apps { out += &format!("[Orson: {APPS}]\n\n"); }
            let news = s.notes != known.mark;
            if news && known.count == 0 { out += "[Orson: the user deleted the notes about this project, so don't go by them any more.]\n\n"; }
            else if news { out += &format!("[Orson: the notes about this project have changed. This is all of them now. {}]\n\n", Engine::tell_known(known)); }
            return Ok((out + ask, news));
        }
        let mut notes = vec![
            if t.place == Place::Worktree { "You are in your own copy of the project." } else { "You are in the user's own project folder." }.to_string(),
            access(turn.access).into(),
        ];
        if turn.access == Access::Write { notes.push("Writing outside this folder is blocked.".into()); }
        if turn.access != Access::Read {
            notes.push("Leave your changes uncommitted.".into());
            if !t.check.cmd.is_empty() { notes.push(format!("If you change files, Orson then runs `{}` {}. If it fails, you get the output and another try.", t.check.cmd, place_words(t.check.run_in))); }
            if t.part_of.is_some() && !t.check.cmd.is_empty() { notes.push("If that only fails because another part isn't in yet, say so and leave it.".into()); }
            if vm::ready() { notes.push(format!("For anything risky or destructive, or that needs software installed, use a throwaway Linux machine: orson-vm '<command>'. It gets a copy of this folder at /work (image: {}) and is deleted afterwards, so chain steps with &&.", p.vm_image)); }
        }
        if self.apps_on(turn.access) { notes.push(APPS.into()); }
        notes.extend(self.suggesting());
        if let Some(team) = &t.part_of { notes.extend(self.team_notes(team, id)?); }
        let mut out = String::new();
        if !missed.is_empty() { out += &format!("This conversation is already under way. So far:\n\n{missed}\n---\n\n"); }
        if retry { out += &format!("{}\n\nYou already started on that. {ask}", turn.prompt); } else { out += ask; }
        if known.count > 0 { out += &format!("\n\n---\n{}", Engine::tell_known(known)); }
        Ok((format!("{out}\n\n---\nNotes from Orson, the app you are running in:\n- {}", notes.join("\n- ")), true))
    }
    /// The conversation between two turns, in brief.
    fn history(&self, t: &Thread, after: u32, before: u32) -> Res<String> {
        let turns: Vec<&Turn> = t.turns.iter().filter(|x| x.n > after && x.n < before && !x.undone).collect();
        if turns.is_empty() { return Ok(String::new()); }
        let clip = |s: &str| team::clip_to(s, 3_000);
        let mut out = turns.iter().map(|x| {
            let reply = clip(&self.reply(&t.id, x.n)?);
            let files = if x.files.is_empty() { String::new() } else { format!("(changed {})\n", x.files.iter().take(20).map(|f| f.path.as_str()).collect::<Vec<_>>().join(", ")) };
            Ok(format!("{}: {}\n\n{}: {reply}\n{files}", x.from.as_ref().map_or("User", |f| &f.name), clip(&x.prompt), x.agent_name))
        }).collect::<Res<Vec<String>>>()?;
        // The newest turns matter most if it won't all fit.
        while out.len() > 1 && out.iter().map(String::len).sum::<usize>() > 24_000 { out.remove(0); }
        Ok(out.join("\n"))
    }

    /// The last thing an agent said in a turn. Some hand it over line by line.
    fn reply(&self, thread: &str, n: u32) -> Res<String> {
        let events = self.store.hold().events(thread)?;
        let mut lines: Vec<&str> = events.iter().rev().filter(|e| e.turn == n).skip_while(|e| e.kind != Kind::Text).take_while(|e| e.kind == Kind::Text).map(|e| e.body.as_str()).collect();
        lines.reverse();
        Ok(if lines.is_empty() { "(no reply)".into() } else { lines.join("\n") })
    }

    /// `aside` keeps what it says from the user and returns it instead.
    fn ask(&self, j: &Job, b: &Bounds, prompt: &str, aside: bool) -> Res<Result_> {
        let Job { id, n, m, p, cancel } = *j;
        let agent = Agent::find(&m.agent, &self.data_dir)?;
        let thread = self.thread(id)?;
        let session = thread.sessions.get(&m.agent).map(|s| s.id.clone());
        let confined = m.access != Access::Full && SANDBOX.ready;
        let ask = Ask { model: &m.model, prompt, session: session.as_deref(), tmp: &b.tmp, free: confined || m.access == Access::Full, helper: &self.helper };
        if confined { agent.renew(); }
        let launch = agent.command(&ask);
        let launch = if cfg!(windows) && confined { agent.with_powershell(launch) } else { launch };
        let program = launch.argv[0].clone();
        let b = &Bounds { profile: agent.profile(), other_logins: agents::other_logins(&m.agent), programs: [&b.programs[..], &agent.programs()].concat(), ..b.clone() };
        let (argv, mut env, unset) = self.confined(launch.argv, b, confined);
        env.extend(launch.env);
        let mut brokers = vec![];
        let mut open = |name: &str, broker: Res<Broker>, socket: PathBuf| match broker {
            Ok(b) => { brokers.push(b); env.push((name.into(), socket.to_string_lossy().into())); }
            // The rest of the work doesn't depend on it.
            Err(e) => self.log(id, n, Kind::Note, None, &e, None),
        };
        if vm::ready() && m.access != Access::Read {
            let (e, thread, socket) = (self.arc(), id.to_string(), b.tmp.join("vm.sock"));
            open("ORSON_VM_SOCKET", Broker::start(self.data_dir.clone(), socket.clone(), b.worktree.clone(), p.vm_image.clone(), cancel.clone(), Arc::new(move |cmd, out, took| {
                e.log(&thread, n, Kind::Vm, Some(format!("{cmd} · {:.1}s", took.as_secs_f32())), tail(&strip_ansi(&out.text), 8_000), Some(out.ok()));
            })), socket);
        }
        if thread.part_of.is_some() {
            let (e, thread, socket) = (self.arc(), id.to_string(), b.tmp.join("team.sock"));
            open("ORSON_TEAM_SOCKET", Broker::listen(socket.clone(), move |conn| { let _ = e.answer(&thread, conn); }).map_err(|e| format!("This agent can't write to the others: {e}")), socket);
        }
        {
            let (e, thread, who, socket) = (self.arc(), id.to_string(), m.agent.clone(), b.tmp.join("memory.sock"));
            open("ORSON_MEMORY_SOCKET", Broker::listen(socket.clone(), move |conn| { let _ = e.answer_memory(&thread, n, &who, conn); }).map_err(|e| format!("This agent can't suggest notes: {e}")), socket);
        }
        if self.apps_on(m.access) && !aside {
            let (e, thread, socket, tmp, access, cancel) = (self.arc(), id.to_string(), b.tmp.join("apps.sock"), b.tmp.clone(), m.access, cancel.clone());
            open("ORSON_APPS_SOCKET", Broker::listen(socket.clone(), move |conn| { let _ = e.answer_apps(&thread, n, access, &tmp, &cancel, conn); }).map_err(|e| format!("This agent can't use other apps: {e}")), socket);
        }
        if !brokers.is_empty() { env.push(("PATH".into(), std::env::join_paths([self.data_dir.join("bin")].into_iter().chain(std::env::split_paths(&proc::path()))).unwrap_or_default().to_string_lossy().into())); }
        let guard = (confined && !cfg!(target_os = "macos")).then(|| Guard::new(b));
        let mut out = Result_::default();
        let (mut quiet, mut words) = (true, vec![]);
        let mut sink = |i: Item| match i {
            Item::Delta(_) if aside => {}
            Item::Delta(text) => (self.push)(Push::Delta { thread_id: id.into(), text }),
            Item::Event { kind: Kind::Text, body, .. } if aside => { quiet = false; words.push(body); }
            Item::Event { kind, title, body, ok } => { quiet = false; if kind == Kind::Text { self.thought(id, &body); } self.log(id, n, kind, title, &body, ok) }
        };
        let run = Run { env, unset, idle: Some(SILENCE), cancel: Some(cancel), ..Run::new(&argv, &b.worktree, TURN_TIMEOUT) };
        let (acp, sign_in) = (agent.speaks_acp(), agent.sign_in());
        let r = if acp {
            let brief = acp::Brief { name: agent.name(), prompt, model: &m.model, lists_some: m.agent == "hermes", session: session.as_deref(), cwd: &b.worktree, free: ask.free, sign_in: &sign_in };
            proc::run(Run { talk: Some(&mut acp::Client::new(brief, &mut sink, &mut out)), ..run })
        } else {
            proc::run(Run { stdin: launch.stdin, on_line: Some(&mut |l: &str| agent.read(l, &mut sink, &mut out)), ..run })
        };
        let reply = std::mem::take(&mut out.reply);
        if !reply.trim().is_empty() { sink(Item::text(reply.trim_matches('\n'))); }
        drop(brokers);
        self.leave_desk(id);
        out.said = words;
        for p in guard.map(|g| g.finish(b)).unwrap_or_default() {
            self.log(id, n, Kind::Note, None, &format!("{} added {p}, which would run outside the sandbox later. Orson moved it to {}.", agent.name(), self.data_dir.join("quarantine").display()), Some(false));
        }
        let said = || { let s = strip_ansi(if r.stderr.trim().is_empty() { &r.text } else { &r.stderr }); tail(s.trim(), 2_000).to_string() };
        if cancel.cancelled() { (out.error, out.lost) = (None, false); }
        // An agent that isn't installed fails to start on its own, but inside the sandbox only the sandbox knows.
        else if r.missing || (!r.finished && proc::which(&program).is_none()) { out.error = Some(format!("{} isn't installed", agent.name())); }
        else if r.timed_out { out.error = Some("Stopped after six hours.".into()); }
        else if r.stalled { out.error = Some(format!("Stopped: {} said nothing for half an hour.", agent.name())); }
        else if out.error.is_none() && !(if acp { r.finished } else { r.ok() }) {
            let said = said();
            out.error = Some(if !said.is_empty() { said } else if let Some(c) = r.code.filter(|c| *c != 0) { format!("{} stopped with exit code {c}", agent.name()) } else { format!("{} stopped before it was done", agent.name()) });
        }
        if let Some(e) = &mut out.error && acp::signed_out(e) && !e.starts_with(agents::SIGNED_OUT) { *e = format!("{}. {sign_in}", agents::SIGNED_OUT); }
        if !cancel.cancelled() {
            match &out.error { None => self.learn_signed_in(&agent, true), Some(e) if e.starts_with(agents::SIGNED_OUT) => self.learn_signed_in(&agent, false), _ => {} }
        }
        if session.is_some() && quiet && !cancel.cancelled() && out.error.as_ref().is_some_and(|e| agent.forgot(e) || agent.forgot(&said())) { out.lost = true; }
        (out.ran_out, out.quiet) = (confined && !cancel.cancelled() && out.error.as_ref().is_some_and(|e| agent.ran_out(e)), quiet);
        Ok(out)
    }

    /// Put the files back to before a message, and forget it and everything after.
    fn undo(&self, id: &str, n: u32) -> Res<()> {
        let t = self.idle(id)?;
        if t.part_of.is_some() { return Err(OF_TEAM.into()); }
        let turn = t.turns.iter().find(|x| x.n == n && !x.undone).ok_or("That message was already undone")?;
        if let Some(target) = &turn.before {
            let p = self.project(&t.project_id)?;
            let b = self.bounds(&p, id, t.place, true)?;
            self.snapshots(&b, id).restore(&t.base, t.left.as_deref().unwrap_or_default(), target)?;
            let files = git::stats(&b.project, &t.base, target)?;
            let (flags, tree) = (git::flags(&b.project, &t.base, target, &files), git::tree_of(&b.project, target)?);
            self.edit(id, |t| (t.commit, t.left, t.files, t.flags) = (Some(target.clone()), Some(tree), files, flags))?;
        }
        // Agents remember what they did, so they start over from the history instead.
        let _ = std::fs::remove_file(self.data_dir.join("tmp").join(id).join("session.json"));
        self.edit(id, |t| { for x in t.turns.iter_mut().filter(|x| x.n >= n) { x.undone = true; } t.sessions.clear(); })
    }

    // ---- Getting work out

    fn finished(&self, id: &str) -> Res<(Thread, Project, String)> {
        let t = self.idle(id)?;
        if t.part_of.is_some() { return Err(OF_TEAM.into()); }
        let commit = t.commit.clone().filter(|_| !t.files.is_empty()).ok_or("This thread hasn't changed any files")?;
        let p = self.project(&t.project_id)?;
        Ok((t, p, commit))
    }
    fn diff(&self, id: &str, turn: Option<u32>) -> Res<String> {
        let t = self.thread(id)?;
        let p = self.project(&t.project_id)?;
        let ranges = match turn {
            Some(n) => { let x = t.turns.iter().find(|x| x.n == n).ok_or("That message no longer exists")?; vec![(x.before.clone(), x.after.clone())] }
            None => t.joins.iter().map(|(a, b)| (Some(a.clone()), Some(b.clone()))).chain([(Some(t.base.clone()), t.commit.clone())]).collect(),
        };
        ranges.iter().map(|r| match r { (Some(a), Some(b)) => git::diff(Path::new(&p.path), a, b), _ => Ok(String::new()) }).collect()
    }
    /// Copy the thread's changes into the user's checkout, staged.
    fn apply(&self, id: &str) -> Res<()> {
        let (t, p, commit) = self.finished(id)?;
        if t.place == Place::Here { return Err("This thread already works in your folder".into()); }
        let from = t.applied.clone().unwrap_or(t.base);
        if git::tree_of(Path::new(&p.path), &from)? == git::tree_of(Path::new(&p.path), &commit)? { return Err("Your folder already has these changes".into()); }
        git::apply(Path::new(&p.path), &from, &commit).map_err(|e| format!("Nothing was changed. Your folder has edits or commits that clash with this thread. Commit it to a branch and merge that instead.\n{e}"))?;
        self.edit(id, |t| t.applied = Some(commit))
    }
    fn commit(&self, id: &str, message: &str, branch: &str) -> Res<()> {
        let (t, p, commit) = self.finished(id)?;
        let path = Path::new(&p.path);
        if message.trim().is_empty() { return Err("Write a commit message".into()); }
        if t.place == Place::Here {
            // The user's folder and branch. Only the files this thread changed.
            git::commit_files(path, &t.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), message.trim())?;
            let name = git::branch(path)?;
            return self.edit(id, |t| { t.branch = Some(name); t.branched = Some(commit); t.pushed = false; });
        }
        let tree = git::tree_of(path, &commit)?;
        let (name, parent) = match &t.branch {
            None => {
                git::git(path, &["check-ref-format", "--branch", branch]).map_err(|_| "That isn't a valid branch name")?;
                if git::git(path, &["show-ref", "--verify", &format!("refs/heads/{branch}")]).is_ok() { return Err(format!("There is already a branch called {branch}")); }
                (branch.to_string(), t.base.clone())
            }
            Some(b) => {
                let tip = git::git(path, &["rev-parse", "--verify", &format!("refs/heads/{b}")]).map_err(|_| format!("The branch {b} is gone"))?.trim().to_string();
                let last = git::tree_of(path, t.branched.as_deref().unwrap_or_default())?;
                if git::tree_of(path, &tip)? != last { return Err(format!("{b} has commits that didn't come from this thread. Merge it yourself, so nothing is lost.")); }
                if last == tree { return Err("There is nothing new to commit".into()); }
                (b.clone(), tip)
            }
        };
        let made = git::commit_tree(path, &tree, &parent, message.trim())?;
        git::git(path, &["update-ref", &format!("refs/heads/{name}"), &made])?;
        self.edit(id, |t| { t.branch = Some(name); t.branched = Some(commit); t.pushed = false; })
    }
    fn push_branch(&self, id: &str) -> Res<()> {
        let t = self.idle(id)?;
        let p = self.project(&t.project_id)?;
        let b = t.branch.ok_or("Commit first")?;
        git::push(Path::new(&p.path), &b).map_err(|e| format!("Couldn't push {b}.\n{e}"))?;
        self.edit(id, |t| t.pushed = true)
    }
    /// Opens a pull request if the GitHub tool can, otherwise gives the page to finish it on.
    fn pull_request(&self, id: &str, title: &str, body: &str) -> Res<Value> {
        let t = self.idle(id)?;
        let p = self.project(&t.project_id)?;
        let path = Path::new(&p.path);
        let b = t.branch.as_ref().filter(|_| t.pushed).ok_or("Push the branch first")?;
        let r = git::gh(path, &self.data_dir.join("setup"), &["pr", "create", "--head", b, "--base", &t.base_branch, "--title", title, "--body", body]);
        match r {
            Ok(out) => {
                let url = out.lines().rev().find(|l| l.starts_with("https://")).unwrap_or_default().to_string();
                self.edit(id, |t| t.pr_url = Some(url.clone()))?;
                Ok(json!({ "url": url, "created": true }))
            }
            Err(e) => match git::github_page(path) {
                Some(page) => Ok(json!({ "url": format!("{page}/compare/{}...{b}?expand=1", t.base_branch), "created": false })),
                None => Err(format!("Couldn't open a pull request.\n{e}")),
            },
        }
    }

    /// How each model has done on this project's own checks.
    fn standings(&self, project: &str) -> Vec<Standing> {
        let mut rows: BTreeMap<(String, String), (Standing, Vec<i64>)> = BTreeMap::new();
        for t in self.state.hold().threads.values().filter(|t| t.project_id == project) {
            for x in &t.turns {
                // A team's result isn't the lead's alone.
                let Some(passed) = x.passed.filter(|_| x.parts.is_empty()) else { continue };
                let (s, times) = rows.entry((x.agent.clone(), x.model.clone())).or_insert_with(|| (Standing { agent: x.agent.clone(), agent_name: x.agent_name.clone(), model: x.model.clone(), checked: 0, passed: 0, first_try: 0, median_ms: None }, vec![]));
                s.checked += 1;
                if !passed { continue; }
                s.passed += 1;
                s.first_try += (x.attempts == 1) as u32;
                times.push(x.segments.iter().filter(|s| s.phase != Phase::Setup).filter_map(|s| s.end.map(|e| e - s.start)).sum());
            }
        }
        let mut out: Vec<Standing> = rows.into_values().map(|(mut s, mut times)| { times.sort(); s.median_ms = times.get(times.len() / 2).copied(); s }).collect();
        out.sort_by(|a, b| (b.passed * a.checked).cmp(&(a.passed * b.checked)).then(b.checked.cmp(&a.checked)));
        out
    }
}

/// What to call a thread: the first sentence of what was asked, as far as it fits.
fn name_for(line: &str) -> String {
    let first = [". ", "? ", "! "].iter().filter_map(|e| line.find(e)).min().map_or(line, |i| &line[..=i]);
    // A few words like "Hi." say too little.
    let first = if first.chars().count() < 12 { line } else { first };
    let first = first.strip_suffix('.').unwrap_or(first);
    if first.chars().count() <= 64 { return first.into(); }
    let cut: String = first.chars().take(64).collect();
    format!("{}…", cut.rsplit_once(' ').map_or(cut.as_str(), |c| c.0))
}
const OF_TEAM: &str = "This is part of a team's work. Do that in the team's thread.";
fn place_words(r: RunIn) -> &'static str { match r { RunIn::Vm => "on a clean Linux machine", RunIn::Host => "here" } }

#[cfg(test)]
mod tests {
    #[test]
    fn threads_get_short_names() {
        let n = super::name_for;
        assert_eq!(n("Fix the login page. It breaks on Safari."), "Fix the login page");
        assert_eq!(n("Hi. Why is the build slow?"), "Hi. Why is the build slow?");
        assert_eq!(n("Update app.ts to v1.2"), "Update app.ts to v1.2");
        assert_eq!(n("é"), "é");
        assert!(n(&"many words ".repeat(20)).ends_with('…') && n(&"many words ".repeat(20)).chars().count() <= 65);
    }
}
