// Mirrors engine/src/types.rs.
export interface Project { id: string; name: string; path: string; checkCmd: string; setupCmd: string; vmImage: string; vmSetup: string; checkIn: "host" | "vm" | null; tries: number; /** Null if Orson guesses. */ serveCmd: string | null; /** Folders its agents may read besides the project. */ reads: string[]; createdAt: number }
export type Access = "read" | "write" | "full";
export type Place = "worktree" | "here";
export type Status = "idle" | "queued" | "setup" | "planning" | "team" | "working" | "checking";
export interface Check { cmd: string; runIn: "host" | "vm"; tries: number }
export interface Segment { phase: "setup" | "plan" | "team" | "work" | "check"; attempt: number; start: number; end: number | null; ok: boolean | null }
export interface FileStat { path: string; status: string; added: number; removed: number }
export interface Turn {
  n: number; prompt: string; agent: string; agentName: string; model: string; access: Access; startedAt: number; endedAt: number | null;
  outcome: "done" | "stopped" | "error" | null; error: string | null; attempts: number; passed: boolean | null; before: string | null; after: string | null;
  files: FileStat[]; segments: Segment[]; undone: boolean; tokens: number; cost: number;
  from: Sender | null; parts: Part[]; /** Set if Orson chose the agent. */ auto: { task: Task; why: string } | null;
}
export interface Part { id: string; job: string; needs: number[]; state: "waiting" | "working" | "joined" | "stopped" | "failed"; error: string | null; handled: number; clashes: number; clashing: string[] }
export type Task = "question" | "docs" | "fix" | "interface" | "tests" | "refactor" | "feature";
/** Who Auto would give a kind of task to. `rule` means the user said so. */
export interface Picked { task: Task; agent: string; agentName: string; model: string; why: string; rule: boolean }
export interface Member { agent: string; model: string }
export interface Sender { name: string; thread: string | null; wantsAnswer: boolean }
export interface Message { text: string; agent: string; model: string; access: Access; team?: Member[]; from?: Sender | null }
export interface Thread {
  id: string; projectId: string; title: string; agent: string; agentName: string; model: string; access: Access; place: Place; check: Check; base: string; baseBranch: string;
  ready: boolean; status: Status; turns: Turn[]; queue: Message[]; files: FileStat[]; flags: string[]; commit: string | null; applied: string | null;
  branch: string | null; branched: string | null; pushed: boolean; prUrl: string | null; team: Member[]; /** Whether the last message left the choice of agent to Orson. */ auto: boolean; partOf: string | null; joins: [string, string][];
  createdAt: number; updatedAt: number; seenAt: number; archived: boolean;
}
export interface Event { id: number; threadId: string; turn: number; at: number; kind: "user" | "text" | "tool" | "vm" | "app" | "check" | "retry" | "error" | "note" | "peer" | "join" | "known"; title: string | null; body: string; ok: boolean | null }
export type Need = "install" | "signIn" | "update" | "start";
/** Without a command, the page says what to do. */
export interface Fix { need: Need; command: string | null; page: string | null }
/** Being set up in the terminal `term`, or what went wrong with it. */
export interface Setup { tool: string; need: Need; term: string; running: boolean; error: string | null }
export interface AgentInfo { id: string; name: string; ready: boolean; reason: string | null; version: string | null; models: string[]; about: Record<string, About>; fix: Fix | null }
/** Scores are out of 5, more is better, and there's none without a figure to go by. `cost` is in dollars for a million tokens in and out. */
export interface About { name: string; note: string; price: number | null; smart: number | null; fast: number | null; cost: [number, number] | null; older: boolean; /** How hard it thinks, for agents that list a model once for each. */ effort: string | null; /** For a short name like `opus`: which of the listed models it is now. */ is: string | null }
export type Look = "graphite" | "midnight" | "pine" | "ember" | "dusk" | "contrast";
export interface Settings { theme: "system" | "dark" | "light"; look: Look; wrap: boolean; agent: Member | null; auto: Partial<Record<Task, Member>>; access: Access; atOnce: number | null; tellDone: boolean; tellStuck: boolean; tellNew: boolean; /** Agents may suggest notes about a project. */ learn: boolean; /** Agents may work in the user's apps. */ apps: boolean; appRules: Record<string, { name: string; leave: Leave }>; pace: Desk["pace"] }
export type Leave = "allow" | "ask" | "never"
export interface Room { suits: number; most: number }
export interface Notice { thread: string; news: "done" | "failing" | "error"; project: string; title: string; body: string }
export interface LocalInfo {
  ollama: "running" | "stopped" | "missing"; memory: number; models: { id: string; server: string; bytes: number; fits: boolean }[];
  catalog: { tag: string; note: string; bytes: number; fits: boolean; pull: { done: number; total: number; error: string | null } | null }[];
}
export interface Machine { agents: AgentInfo[]; vm: { ready: boolean; isVm: boolean; name: string | null; reason: string | null; fix: Fix | null }; local: LocalInfo; sandbox: { ready: boolean; reason: string | null; limits: string | null } }
export interface Standing { agent: string; agentName: string; model: string; checked: number; passed: number; firstTry: number; medianMs: number | null }
export interface Site { port: number; program: string; folder: string; own: boolean }
/** What's running, what would start this thread's project, and whether that's on. */
export interface Sites { running: Site[]; start: string; on: boolean }
/** One agent in one of the user's apps. `at` is counted from the top left of the main screen, and `hits` goes up with each press. */
export interface Hand { thread: string; agent: string; agentName: string; app: string | null; appId: string | null; says: string; at: [number, number] | null; hits: number; state: "working" | "waiting" | "asking" | "held" }
export interface Asking { id: number; agent: string; agentName: string; title: string; text: string; yes: string; always: boolean }
export interface Desk { hands: Hand[]; ask: Asking | null; end: { how: "done"; thread: string; text: string; ok: boolean } | { how: "stopped" } | null; pace: "slow" | "even" | "fast" }
/** What Orson can do with other apps on this system. */
export interface Able { possible: boolean; press: boolean; see: boolean }
export interface Checkout { branch: string; dirty: boolean; remote: boolean }
/** Without a name, `head` means the user's folder isn't on a branch. */
export interface Ref { kind: "head" | "branch" | "remote" | "tag"; name: string }
export interface Commit { id: string; parents: string[]; at: number; author: string; subject: string; refs: Ref[] }
/** Newest first. `head` is where the user's folder is. */
export interface GitTree { commits: Commit[]; head: string | null; more: boolean }
export interface Shown { message: string; diff: string; big: boolean }
export type Push =
  | { type: "project"; project: Project } | { type: "thread"; thread: Thread } | { type: "threadDeleted"; id: string }
  | { type: "event"; event: Event } | { type: "delta"; threadId: string; text: string } | { type: "machine"; machine: Machine }
  | { type: "term"; id: string; data: string } | { type: "termClosed"; id: string }
  | { type: "settings"; settings: Settings } | { type: "setups"; setups: Setup[] } | { type: "notice"; notice: Notice } | { type: "desk"; desk: Desk } | { type: "newer"; version: string | null } | { type: "idea"; idea: Idea } | { type: "notes"; project: string };
/** Something an agent thinks every agent in its project should know. */
export interface Idea { id: string; projectId: string; thread: string; turn: number; title: string; agent: string; agentName: string; text: string; why: string; at: number; /** It had been where anyone can leave it a message. */ web: boolean; /** The note this would take the place of. */ instead: string | null; said: "waiting" | "kept" | "dropped" }
export interface Note { text: string; by: string | null; /** The suggestion it came from. */ idea: string | null }
export interface Notes { file: string; notes: Note[]; /** How many an agent doesn’t get to read before it starts. */ left: number }
/** What it takes to run an agent Orson doesn't know. `{prompt}` and `{model}` in the command are filled in. */
export interface Custom { id: string; name: string; command: string[]; models?: string[]; acp?: boolean; folders?: string[]; install?: string; login?: string }
