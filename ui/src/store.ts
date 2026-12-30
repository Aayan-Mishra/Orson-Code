import { useSyncExternalStore } from "react";
import { flushSync } from "react-dom";
import { call, hasPages, inApp, inTurn, openUrl, pages, pickFolder, subscribe } from "./api.ts";
import type { AgentInfo, Event, Fix, Idea, Machine, Member, Message, Need, Notes, Project, Push, Room, Settings, Setup, Standing, Thread } from "./types.ts";

export type View = { kind: "new" } | { kind: "thread"; id: string } | { kind: "agents" } | { kind: "project"; id: string } | { kind: "tree"; id: string } | { kind: "memory"; id: string | null } | { kind: "settings" };
/** What's open on top of the view. */
export type Over = { kind: "search" } | { kind: "ship"; id: string } | { kind: "commit"; id: string; push: boolean } | { kind: "setup"; tool: string; need: Need } | { kind: "custom" } | { kind: "newer" } | { kind: "rename"; id: string } | { kind: "note"; project: string; /** What it says now. */ was: string | null; /** The suggestion it’s for. */ idea?: string }
  | { kind: "sure"; title: string; text: string; yes: string; run: () => Promise<unknown> };
export interface Panel { open: boolean; tab: "changes" | "terminal" | "browser" | "tree"; /** Which message's changes, or all of them. */ turn: number | null; /** Which part of a team's work. */ part: string | null; /** A file to go to once its changes are there. */ file: string | null }
/** What Orson's browser shows next to a thread. Without a width it's as wide as there is room. */
export interface Tab { url: string; wide: number | null }
interface State {
  loaded: boolean; broken: string | null; projects: Record<string, Project>; threads: Record<string, Thread>;
  machine: Machine | null; settings: Settings; room: Room; setups: Setup[];
  /** The version that's out, if this one is older. */
  newer: string | null;
  /** Loaded when a thread is opened. */
  events: Record<string, Event[]>;
  /** Text being written right now, by thread. */
  live: Record<string, string>;
  /** How agents do in each project, once something has asked. */
  standings: Record<string, Standing[]>;
  /** What agents suggested, and what they know about each project once something has asked. */
  ideas: Idea[]; notes: Record<string, Notes>;
  view: View; over: Over | null; project: string | null; side: boolean; panel: Panel; welcome: boolean;
  /** By thread. */
  tabs: Record<string, Tab>;
  toast: { text: string; bad: boolean } | null;
}
export const saved = <T,>(k: string, or: T): T => { try { return JSON.parse(localStorage.getItem(`orson.${k}`) ?? "null") ?? or; } catch { return or; } };
export const keep = (k: string, v: unknown) => localStorage.setItem(`orson.${k}`, JSON.stringify(v));

let state: State = {
  loaded: false, broken: null, projects: {}, threads: {}, machine: null, room: { suits: 2, most: 8 }, setups: [], newer: null, events: {}, live: {}, standings: {}, ideas: [], notes: {},
  settings: { theme: saved("theme", "system"), look: saved("look", "graphite"), wrap: true, agent: null, auto: {}, access: "write", atOnce: null, tellDone: true, tellStuck: true, tellNew: true, learn: true, apps: false, appRules: {}, pace: "even" },
  view: { kind: "new" }, over: null, project: saved<string | null>("project", null), side: innerWidth > 780 && saved("side", true), panel: { open: innerWidth > 1080 && saved("panel", true), tab: "changes", turn: null, part: null, file: null }, welcome: false, tabs: {}, toast: null,
};
const listeners = new Set<() => void>();
export function set(next: Partial<State>) { state = { ...state, ...next }; listeners.forEach((l) => l()); }
export const get = () => state;
/** Select something that keeps its identity between updates, or it will re-render every time. */
export const use = <T,>(pick: (s: State) => T): T => useSyncExternalStore((l) => { listeners.add(l); return () => listeners.delete(l); }, () => pick(state));

const without = <T,>(o: Record<string, T>, k: string) => { const { [k]: _, ...rest } = o; return rest; };
export const busy = (t: Thread) => t.status !== "idle";
export const unread = (t: Thread) => !busy(t) && t.turns.length > 0 && t.updatedAt > t.seenAt;
export const lastTurn = (t: Thread) => t.turns.findLast((x) => !x.undone);

const termListeners = new Set<(p: Push) => void>();
export const onTerm = (l: (p: Push) => void) => { termListeners.add(l); };

const quick = inTurn();
const looking = () => state.view.kind === "thread" && document.hasFocus() ? state.view.id : null;
/** The engine only sends a notice about threads that aren't in front of the user. */
function watching() {
  const id = looking(), t = id && state.threads[id];
  void quick("watching", { thread: id });
  if (t && unread(t)) void call("seen", { thread: t.id });
}

function apply(p: Push) {
  switch (p.type) {
    case "project": return set({ projects: { ...state.projects, [p.project.id]: p.project } });
    case "machine": keep("machine", p.machine); return set({ machine: p.machine });
    case "settings": return set({ settings: p.settings });
    case "setups": return set({ setups: p.setups });
    case "newer": return set({ newer: p.version });
    case "idea": return set({ ideas: [...state.ideas.filter((i) => i.id !== p.idea.id), p.idea] });
    case "notes": if (state.notes[p.project]) void loadNotes(p.project); return;
    case "notice": case "desk": return;
    case "thread": {
      const was = state.threads[p.thread.id];
      const live = busy(p.thread) ? state.live : without(state.live, p.thread.id);
      set({ threads: { ...state.threads, [p.thread.id]: p.thread }, live });
      if (was && busy(was) && !busy(p.thread)) {
        if (looking() === p.thread.id) void call("seen", { thread: p.thread.id });
        if (state.standings[p.thread.projectId]) void loadStandings(p.thread.projectId);
      }
      return;
    }
    case "threadDeleted": {
      const v = state.view;
      set({ threads: without(state.threads, p.id), events: without(state.events, p.id), tabs: without(state.tabs, p.id) });
      void pages.close(p.id);
      if (v.kind === "thread" && v.id === p.id) go({ kind: "new" });
      return;
    }
    case "event": {
      const { event: e } = p;
      const list = state.events[e.threadId];
      const live = e.kind === "text" ? without(state.live, e.threadId) : state.live;
      return set({ live, ...(list && !list.some((x) => x.id === e.id) && { events: { ...state.events, [e.threadId]: [...list, e] } }) });
    }
    case "delta": return set({ live: { ...state.live, [p.threadId]: (state.live[p.threadId] ?? "") + p.text } });
    default: termListeners.forEach((l) => l(p));
  }
}

export async function start() {
  try {
    await subscribe(apply);
    const s = await call<{ projects: Project[]; threads: Thread[]; machine: Machine | null; settings: Settings; room: Room; setups: Setup[]; newer: string | null; ideas: Idea[] }>("state");
    const by = <T extends { id: string }>(l: T[]) => Object.fromEntries(l.map((x) => [x.id, x]));
    const projects = by(s.projects);
    set({
      loaded: true, projects, threads: by(s.threads), 
      // Looking for agents takes a few seconds, so start from what was there last time.
      machine: s.machine ?? remembered(), settings: s.settings, room: s.room, setups: s.setups, newer: s.newer, ideas: s.ideas,
      project: state.project && projects[state.project] ? state.project : s.projects[0]?.id ?? null, welcome: !s.projects.length && !saved("welcomed", false),
    });
  } catch (e) { return set({ broken: (e as Error).message }); }
  addEventListener("focus", watching);
  addEventListener("blur", watching);
  void call("refresh");
}

export function go(view: View) {
  const same = view.kind === "thread" && state.view.kind === "thread" && state.view.id === view.id;
  set({ view, over: null, ...(!same && { panel: { ...state.panel, turn: null, part: null } }), ...(slim.matches && { side: false }) });
  watching();
  if ((view.kind === "project" || view.kind === "tree" || view.kind === "memory") && view.id) chooseProject(view.id);
  if (view.kind !== "thread") return;
  const t = state.threads[view.id];
  if (t) chooseProject(t.projectId);
  void loadEvents(view.id);
}
export function loadEvents(id: string) {
  if (state.events[id]) return;
  // Something to add to while they load.
  set({ events: { ...state.events, [id]: [] } });
  return attempt(async () => {
    const list = await call<Event[]>("events", { thread: id });
    const seen = new Set(list.map((e) => e.id));
    set({ events: { ...state.events, [id]: [...list, ...(state.events[id] ?? []).filter((e) => !seen.has(e.id))] } });
  });
}
/** The file can be changed outside Orson, so ask again whenever it matters. */
export const loadNotes = (project: string) => attempt(async () => { const n = await call<Notes>("notes", { project }); set({ notes: { ...state.notes, [project]: n } }); });
export const loadStandings = async (project: string) => { const list = await call<Standing[]>("standings", { project }).catch(() => []); set({ standings: { ...state.standings, [project]: list } }); };
export function chooseProject(id: string) { if (id !== state.project) { keep("project", id); set({ project: id }); } if (!state.standings[id]) void loadStandings(id); }
// Below this the sidebar lies over the page, so it only opens while it's needed.
const slim = matchMedia("(max-width: 780px)");
export function setSide(side: boolean) { if (!slim.matches) keep("side", side); set({ side }); }
export const uncover = () => { if (slim.matches && state.side) set({ side: false }); };
slim.addEventListener("change", () => set({ side: !slim.matches && saved("side", true) }));
const snug = matchMedia("(max-width: 1080px)");
snug.addEventListener("change", () => set({ panel: { ...state.panel, open: !snug.matches && saved("panel", true) } }));
export function setPanel(p: Partial<Panel>) { if (p.open !== undefined && !snug.matches) keep("panel", p.open); set({ panel: { ...state.panel, ...p } }); }
/** How much of the thread's room the panel next to it gets, in percent. */
export function widen(n: number, last = true) { const w = Math.round(Math.min(68, Math.max(28, n)) * 10) / 10; document.documentElement.style.setProperty("--beside", `${w}%`); if (last) keep("beside", w); return w; }
export const setTab = (id: string, t: Partial<Tab>) => set({ tabs: { ...state.tabs, [id]: { ...(state.tabs[id] ?? { url: "", wide: null }), ...t } } });
/** Open a link next to the thread it's in. With the command key, in the user's own browser. */
export function openLink(url: string, e?: { metaKey: boolean; ctrlKey: boolean }) {
  const v = state.view;
  if (v.kind !== "thread" || e?.metaKey || e?.ctrlKey || (inApp && !hasPages)) return void openUrl(url);
  // What a server says it listens on isn't always somewhere to go.
  setTab(v.id, { url: url.replace(/^(https?:\/\/)(0\.0\.0\.0|\[::\])(?=[:/]|$)/, "$1localhost") });
  setPanel({ open: true, tab: "browser" });
}
export const showTab = (tab: Panel["tab"]) => setPanel(state.panel.open && state.panel.tab === tab ? { open: false } : { open: true, tab });
/** Shown right away, so a second change made meanwhile builds on the first. */
const early = (now: Partial<State>, before: Partial<State>, method: string, args: object) => { set(now); return attempt(() => quick(method, args).catch((e) => { set(before); throw e; })); };
/** Changes the colors of everything at once, so one picture fades into the other. */
export function recolor(s: Partial<Settings>) {
  if (!document.startViewTransition || matchMedia("(prefers-reduced-motion: reduce)").matches) return void change(s);
  document.startViewTransition(() => flushSync(() => void change(s)));
}
export function change(s: Partial<Settings>) {
  const before = state.settings, settings = { ...before, ...s };
  return early({ settings }, { settings: before }, "changeSettings", { settings });
}
export function editProject(id: string, x: Partial<Project>) {
  const before = state.projects, project = { ...before[id]!, ...x };
  return early({ projects: { ...before, [id]: project } }, { projects: before }, "editProject", { project });
}

/** Open a folder as a project. Offers to set up Git if it needs that. */
export async function openProject(title = "Open a project"): Promise<Project | undefined> {
  const path = await pickFolder(title);
  if (!path) return;
  const add = async (init: boolean) => {
    const p = await call<Project>("addProject", { path, init });
    set({ projects: { ...state.projects, [p.id]: p } });
    chooseProject(p.id);
    return p;
  };
  try { return await add(false); } catch (e) {
    if ((e as Error).message !== "not-git") { say((e as Error).message, true); return; }
  }
  return new Promise((done) => set({ over: {
    kind: "sure", title: "Set up Git in this folder?", yes: "Set Up Git",
    text: `${path} doesn't use Git yet, or has no commits. Orson needs it so that every thread can work in its own copy. This makes a first commit of what's there now.`,
    run: async () => { const p = await add(true); done(p); },
  } }));
}
export function removeProject(id: string) {
  const projects = without(state.projects, id);
  set({ projects, project: Object.keys(projects)[0] ?? null, ideas: state.ideas.filter((i) => i.projectId !== id), notes: without(state.notes, id) });
  go({ kind: "new" });
}

let timer = 0;
export function say(text: string, bad = false) {
  clearTimeout(timer);
  set({ toast: { text, bad } });
  timer = window.setTimeout(() => set({ toast: null }), bad ? 12_000 : 3_500);
}
export const hush = () => set({ toast: null });
/** The agents from last time, so there's something to show while Orson looks again. An older version may have saved less about them. */
const remembered = () => { const m = saved<Machine | null>("machine", null); return m && { ...m, agents: m.agents.map((a) => ({ ...a, about: a.about ?? {} })) }; };
/** Run something the user asked for. If it fails, tell them why. */
export async function attempt<T>(f: () => Promise<T>): Promise<T | undefined> {
  try { return await f(); } catch (e) { say((e as Error).message, true); return undefined; }
}

/** Leaves the choice to the engine. */
export const AUTO: Member = { agent: "auto", model: "default" };
/** Who gets a new thread: the user's choice, else whoever they last talked to, else the first agent that works. */
export function defaultTeam(agents: AgentInfo[] | undefined, chosen: Member | null): Member[] {
  const works = (m: Member | null) => m && (!agents || agents.some((a) => a.ready && (a.id === m.agent || m.agent === AUTO.agent))) ? m : null;
  const last = saved<Member[]>("team", []);
  if (chosen && works(chosen)) return [chosen];
  if (last.length && last.every(works)) return last;
  const first = agents?.find((a) => a.ready);
  return first ? [{ agent: first.id, model: first.models[0] ?? "default" }] : [];
}
export const drafts = {
  read: (k: string) => saved<string>(`draft.${k}`, ""),
  write: (k: string, v: string) => v ? keep(`draft.${k}`, v) : localStorage.removeItem(`orson.draft.${k}`),
  /** Put something in a message box that's already open. */
  put: (k: string, v: string) => { drafts.write(k, v); window.dispatchEvent(new CustomEvent("orson-draft", { detail: k })); },
};
export async function stop(t: Thread) {
  const waiting = await attempt(() => call<Message[]>("stop", { thread: t.id }));
  // Messages that never got sent go back where they can be edited.
  if (waiting?.length) drafts.put(t.id, [drafts.read(t.id), ...waiting.map((m) => m.text)].filter(Boolean).join("\n\n"));
}
/** Get a tool ready, or show how if that has to be done by hand. */
export async function fixIt(tool: string, fix: Fix) {
  if (fix.command) return set({ over: { kind: "setup", tool, need: fix.need } });
  if (fix.page) (await import("./api.ts")).openUrl(fix.page);
}
