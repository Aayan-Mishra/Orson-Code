//! What the engine stores and what it tells the interface. `ui/src/types.ts` mirrors this file.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    pub path: String,
    pub check_cmd: String,
    pub setup_cmd: String,
    pub vm_image: String,
    pub vm_setup: String,
    /// Where the check runs. None means in a VM if there can be one.
    #[serde(default)]
    pub check_in: Option<RunIn>,
    /// How often an agent may try to get the check to pass.
    #[serde(default = "three")]
    pub tries: u32,
    /// What starts it, for a project that can be looked at in a browser. None if nobody has said, so Orson guesses from what's in the thread's folder.
    #[serde(default)]
    pub serve_cmd: Option<String>,
    /// Folders its agents may read besides the project itself.
    #[serde(default)]
    pub reads: Vec<String>,
    pub created_at: i64,
}
fn three() -> u32 { 3 }

/// What an agent may do. `Read` and `Write` are enforced by the sandbox, not by asking nicely.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Access { Read, Write, Full }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Place { Worktree, Here }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Status { Idle, Queued, Setup, Planning, Team, Working, Checking }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome { Done, Stopped, Error }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RunIn { Host, Vm }

/// A command that has to pass after the agent changes something. Empty means none.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Check { pub cmd: String, pub run_in: RunIn, pub tries: u32 }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase { Setup, Plan, Team, Work, Check }

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Segment { pub phase: Phase, pub attempt: u32, pub start: i64, pub end: Option<i64>, pub ok: Option<bool> }

/// One message from the user and everything that came of it.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Turn {
    pub n: u32,
    pub prompt: String,
    pub agent: String,
    pub agent_name: String,
    pub model: String,
    pub access: Access,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub outcome: Option<Outcome>,
    pub error: Option<String>,
    pub attempts: u32,
    /// Whether the check passed. None if it didn't run.
    pub passed: Option<bool>,
    /// Commits holding the files before and after, for diffs and undo.
    pub before: Option<String>,
    pub after: Option<String>,
    pub files: Vec<FileStat>,
    pub segments: Vec<Segment>,
    pub undone: bool,
    pub tokens: u64,
    pub cost: f64,
    /// Who sent this, if it wasn't the user.
    #[serde(default)]
    pub from: Option<Sender>,
    /// How a team split the work. Empty if one agent did it all.
    #[serde(default)]
    pub parts: Vec<Part>,
    /// Set if Orson chose the agent.
    #[serde(default)]
    pub auto: Option<Auto>,
}

/// One agent's share of a team's work. The work itself is in a thread of its own.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Part {
    /// Its thread.
    pub id: String,
    pub job: String,
    /// What the lead asked for, in case it's stopped before it starts.
    #[serde(default)]
    pub brief: String,
    /// Numbers of the parts that have to be in first, counting from 1.
    pub needs: Vec<u32>,
    pub state: PartState,
    /// Why it wasn't finished.
    pub error: Option<String>,
    /// The last turn of its thread that has been dealt with.
    pub handled: u32,
    /// How often its work clashed with what was already in, and where it last did.
    pub clashes: u32,
    pub clashing: Vec<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PartState { Waiting, Working, Joined, Stopped, Failed }

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Member { pub agent: String, pub model: String }

/// What a message is about, for Auto. If it could be several, the first one counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Task { Question, Docs, Fix, Interface, Tests, Refactor, Feature }
impl Task {
    pub const ALL: [Task; 7] = [Task::Question, Task::Fix, Task::Feature, Task::Interface, Task::Tests, Task::Refactor, Task::Docs];
    pub fn plural(self) -> &'static str {
        match self { Task::Question => "questions", Task::Docs => "docs", Task::Fix => "bug fixes", Task::Interface => "interface work", Task::Tests => "tests", Task::Refactor => "refactoring", Task::Feature => "new features" }
    }
}
/// Why Auto gave a message to whoever worked on it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Auto { pub task: Task, pub why: String }
/// Who Auto would give a kind of task to. `rule` means the user said so.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Picked { pub task: Task, pub agent: String, pub agent_name: String, pub model: String, pub why: String, pub rule: bool }

/// `thread` is the part the sender is working on. The lead and Orson itself have none.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sender { pub name: String, pub thread: Option<String>, pub wants_answer: bool }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileStat { pub path: String, pub status: String, pub added: u32, pub removed: u32 }

/// An agent's own memory of a thread, and the last turn it saw.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session { pub id: String, pub turn: u32, #[serde(default)] pub spent: f64, /** It has been told it can use the user's apps. */ #[serde(default)] pub apps: bool, /** Which notes about the project it has heard. */ #[serde(default)] pub notes: String }

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub text: String,
    pub agent: String,
    pub model: String,
    pub access: Access,
    /// Who works on it together with `agent`, who leads. Empty for one agent on its own.
    #[serde(default)]
    pub team: Vec<Member>,
    #[serde(default)]
    pub from: Option<Sender>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Thread {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub agent: String,
    pub agent_name: String,
    pub model: String,
    pub access: Access,
    pub place: Place,
    pub check: Check,
    pub base: String,
    pub base_branch: String,
    pub ready: bool,
    pub status: Status,
    pub turns: Vec<Turn>,
    pub sessions: BTreeMap<String, Session>,
    pub queue: Vec<Message>,
    /// All changes since the thread began.
    pub files: Vec<FileStat>,
    pub flags: Vec<String>,
    pub commit: Option<String>,
    /// The files as the last turn left them. If they differ now, someone else changed them.
    pub left: Option<String>,
    /// The commit last copied into the user's checkout.
    pub applied: Option<String>,
    pub branch: Option<String>,
    /// The thread commit the branch was last brought up to.
    pub branched: Option<String>,
    pub pushed: bool,
    pub pr_url: Option<String>,
    /// Who the last message went to besides `agent`.
    #[serde(default)]
    pub team: Vec<Member>,
    /// Whether the last message left the choice of agent to Orson.
    #[serde(default)]
    pub auto: bool,
    /// The team's thread, if this is one part of its work.
    #[serde(default)]
    pub part_of: Option<String>,
    /// What this part added to the team's work: the commits before and after each time.
    #[serde(default)]
    pub joins: Vec<(String, String)>,
    pub created_at: i64,
    pub updated_at: i64,
    pub seen_at: i64,
    pub archived: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind { User, /** The notes an agent got before it started. */ Known, Text, Tool, Vm, /** In one of the user's apps. */ App, Check, Retry, Error, Note, /** One agent to another. */ Peer, /** A part's work going into the team's. */ Join }

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    #[serde(default)]
    pub id: i64,
    pub thread_id: String,
    pub turn: u32,
    pub at: i64,
    pub kind: Kind,
    pub title: Option<String>,
    pub body: String,
    pub ok: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentInfo { pub id: String, pub name: String, pub ready: bool, pub reason: Option<String>, pub version: Option<String>, pub models: Vec<String>, /** What to say about each of them. */ #[serde(default)] pub about: BTreeMap<String, About>, /** What would make it work. */ pub fix: Option<Fix> }
/// A model, for someone choosing one. The scores are out of 5 and more is better. Without a figure to go by there's none.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct About { pub name: String, pub note: String, /** Cheaper scores higher. */ pub price: Option<u8>, pub smart: Option<u8>, pub fast: Option<u8>, /** In dollars for a million tokens in and out. */ pub cost: Option<[f64; 2]>, /** There's a newer version of it. */ pub older: bool, /** How hard it thinks, for agents that list a model once for each. */ pub effort: Option<String>, /** For a short name like `opus`: which of the listed models it is now. */ pub is: Option<String> }
impl AgentInfo {
    /// The listed model behind a name.
    pub fn real<'a>(&'a self, model: &'a str) -> &'a str { self.about.get(model).and_then(|a| a.is.as_deref()).unwrap_or(model) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Need { Install, SignIn, Update, Start }
/// How to get something ready. Without a command, the page says what to do.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fix { pub need: Need, pub command: Option<String>, pub page: Option<String> }
/// Something being set up in the terminal `term`, or what went wrong with it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Setup { pub tool: String, pub need: Need, pub term: String, pub running: bool, pub error: Option<String> }

/// Docker on Linux shares the host's kernel, so it isn't a VM and shouldn't be called one.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VmInfo { pub ready: bool, pub is_vm: bool, pub name: Option<String>, pub reason: Option<String>, pub fix: Option<Fix> }

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalModel { pub id: String, pub server: String, pub bytes: u64, pub fits: bool }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pull { pub done: u64, pub total: u64, pub error: Option<String> }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogModel { pub tag: String, pub note: String, pub bytes: u64, pub fits: bool, pub pull: Option<Pull> }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Ollama { Running, Stopped, Missing }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalInfo { pub ollama: Ollama, pub memory: u64, pub models: Vec<LocalModel>, pub catalog: Vec<CatalogModel> }

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SandboxInfo { pub ready: bool, pub reason: Option<String>, /** What it can't do on this system. */ #[serde(default)] pub limits: Option<String> }

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Machine { pub agents: Vec<AgentInfo>, pub vm: VmInfo, pub local: LocalInfo, pub sandbox: SandboxInfo }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Theme { #[default] System, Dark, Light }
/// The colors, each in a dark and a light version. The interface has the values.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Look { #[default] Graphite, Midnight, Pine, Ember, Dusk, Contrast }
/// Whether agents may use an app.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Leave { Allow, Ask, Never }
/// What the user decided about an app.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppRule { pub name: String, pub leave: Leave }
/// How fast agents' cursors move.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Pace { Slow, #[default] Even, Fast }
/// The user's choices. New ones need a default, for settings saved before they existed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub theme: Theme,
    pub look: Look,
    /// Wrap long lines in changes.
    pub wrap: bool,
    /// Who gets new threads.
    pub agent: Option<Member>,
    /// Who Auto gives certain kinds of tasks, because the user said so.
    pub auto: BTreeMap<Task, Member>,
    pub access: Access,
    /// How many agents work at the same time. None means what suits this computer.
    pub at_once: Option<usize>,
    pub tell_done: bool,
    pub tell_stuck: bool,
    /// Whether there's a newer Orson. Finding out takes a look at its releases once a day.
    pub tell_new: bool,
    /// Agents may suggest notes about a project.
    pub learn: bool,
    /// Agents may work in the user's apps at all.
    pub apps: bool,
    /// What was decided about each app, by its id. Orson asks about the others.
    pub app_rules: BTreeMap<String, AppRule>,
    pub pace: Pace,
}
impl Default for Settings {
    fn default() -> Self { Settings { theme: Theme::System, look: Look::Graphite, wrap: true, agent: None, auto: BTreeMap::new(), access: Access::Write, at_once: None, tell_done: true, tell_stuck: true, tell_new: true, learn: true, apps: false, app_rules: BTreeMap::new(), pace: Pace::Even } }
}
/// Something an agent thinks every agent in its project should know. None of them hears it unless the user keeps it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Idea {
    pub id: String,
    pub project_id: String,
    /// Where it came up, and what that was called.
    pub thread: String,
    pub turn: u32,
    pub title: String,
    pub agent: String,
    pub agent_name: String,
    pub text: String,
    pub why: String,
    pub at: i64,
    /// The agent had been on the web or in someone's messages, where anyone can leave it a note like this.
    pub web: bool,
    /// The note this would take the place of, and who that was by.
    pub instead: Option<String>,
    pub was_by: Option<String>,
    pub said: Said,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Said { Waiting, Kept, Dropped }

/// What `at_once` can be.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Room { pub suits: usize, pub most: usize }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum News { Done, /** The check still fails after the last try. */ Failing, Error }
/// Worth interrupting the user for. The app shows it the way the system does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice { pub thread: String, pub news: News, pub project: String, pub title: String, pub body: String }

/// Agents in the user's apps, for the island and the cursors.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Desk { pub hands: Vec<Hand>, /** What waits for the user's word. */ pub ask: Option<Asking>, pub end: Option<Ended>, pub pace: Pace }
/// One agent's.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hand {
    pub thread: String,
    pub agent: String,
    pub agent_name: String,
    /// The name of the app it's in.
    pub app: Option<String>,
    /// And what the system calls that app.
    #[serde(default)]
    pub app_id: Option<String>,
    /// What it's thinking or doing.
    pub says: String,
    /// Where its cursor is, from the top left of the main screen.
    pub at: Option<[f64; 2]>,
    /// Goes up each time it presses something.
    pub hits: u32,
    pub state: HandState,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HandState { Working, /** For another agent to be done with the app. */ Waiting, Asking, /** The user is in the app themselves. */ Held }
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Asking { pub id: u64, pub agent: String, pub agent_name: String, pub title: String, pub text: String, /** The word for yes. */ pub yes: String, /** It can be settled for good. */ pub always: bool }
/// How it came out, shown for a moment.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "how")]
pub enum Ended { Done { thread: String, text: String, ok: bool }, Stopped }
/// What Orson can do with other apps here. `possible` is false where it doesn't work at all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Able { pub possible: bool, /** Click and type. */ pub press: bool, /** Take pictures of windows. */ pub see: bool }

/// Where the user's own checkout stands.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Checkout { pub branch: String, pub dirty: bool, pub remote: bool }

/// A project's commits, newest first and never before one that came after it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tree {
    pub commits: Vec<Commit>,
    /// Where the user's folder is.
    pub head: Option<String>,
    /// Older ones were left out.
    pub more: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Commit { pub id: String, pub parents: Vec<String>, pub at: i64, pub author: String, pub subject: String, pub refs: Vec<Ref> }
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RefKind {
    /// The branch the user's folder is on. Without a name it isn't on one.
    Head,
    Branch, Remote, Tag,
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ref { pub kind: RefKind, pub name: String }
/// One commit in full. `diff` is empty if it's too much to show.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Shown { pub message: String, pub diff: String, pub big: bool }

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Standing { pub agent: String, pub agent_name: String, pub model: String, pub checked: u32, pub passed: u32, pub first_try: u32, pub median_ms: Option<i64> }

/// Everything the engine pushes to the interface.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "type")]
pub enum Push {
    Project { project: Project },
    Thread { thread: Thread },
    ThreadDeleted { id: String },
    Event { event: Event },
    /// Text as it's written. The finished message follows as an event.
    Delta { thread_id: String, text: String },
    Machine { machine: Machine },
    Term { id: String, data: String },
    TermClosed { id: String },
    Settings { settings: Settings },
    /// All of them, each time one changes.
    Setups { setups: Vec<Setup> },
    Notice { notice: Notice },
    Desk { desk: Desk },
    Idea { idea: Idea },
    /// The notes about a project have changed.
    Notes { project: String },
    /// There's a newer Orson, or this one is the latest after all.
    Newer { version: Option<String> },
}
