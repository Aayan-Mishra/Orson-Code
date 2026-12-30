import { useEffect, useState, type ReactNode } from "react";
import { call, mac, openLicenses } from "./api.ts";
import { Button, Face, Field, Icon, Logo, Menu, NEED, Option, Row, Segs, Setting, Switch, Tap, bytes, modelName, plural, shortModel, span, tilde, useLight } from "./bits.tsx";
import { Arrow, NameTag } from "./cursors.tsx";
import { ACCESS, Box, Chip, Picker, ProjectMenu, TASKS, usePicks } from "./Box.tsx";
import { attempt, change, defaultTeam, editProject, fixIt, get, go, keep, loadNotes, loadStandings, openProject, recolor, removeProject, saved, set, use } from "./store.ts";
import type { Able, Access, AgentInfo, Check, Checkout, Fix, Leave, Look, Machine, Member, Place, Project, Task, Thread } from "./types.ts";

import "./cursors.css";

export const Bar = () => <header className="bar" data-tauri-drag-region />;
export const Page = ({ children }: { children: ReactNode }) => <main className="main"><Bar /><div className="scroll pages"><div>{children}</div></div></main>;
export const Block = ({ title, note, children, end }: { title: string; note?: string; children: ReactNode; end?: ReactNode }) => <section className="block"><header><h2>{title}</h2><span className="cut grow t3">{note}</span>{end}</header><div className="card">{children}</div></section>;
export const computer = mac ? "Mac" : "computer";

// ---- New thread

const checkOf = (p: Project | undefined, vm: boolean): Check => ({ cmd: p?.checkCmd ?? "", runIn: p?.checkIn ?? (vm ? "vm" : "host"), tries: p?.tries ?? 3 });
export function NewThread() {
  const id = use((s) => s.project), project = use((s) => id ? s.projects[id] : undefined), agents = use((s) => s.machine?.agents), vm = use((s) => s.machine?.vm.ready) ?? false, settings = use((s) => s.settings);
  const [team, setTeam] = useState<Member[]>(() => defaultTeam(agents, settings.agent)), [touched, setTouched] = useState(false);
  const [access, setAccess] = useState<Access>(settings.access), [place, setPlace] = useState<Place>(() => saved<Place>("place", "worktree")), [check, setCheck] = useState<Check | null>(null);
  const [git, setGit] = useState<Checkout | null>(null);
  // Agents are found a moment after the window opens.
  useEffect(() => { if (agents && !touched) setTeam(defaultTeam(agents, settings.agent)); }, [agents, settings.agent, touched]);
  useEffect(() => { setCheck(null); setGit(null); if (id) { void loadStandings(id); call<Checkout>("checkout", { project: id }).then(setGit, () => {}); } }, [id]);
  if (!project) return <main className="main"><Bar /><div className="scroll pages"><div className="fresh" style={{ textAlign: "center" }}><h1 className="big">Open a project to start</h1><p className="lede" style={{ marginBottom: 20 }}>Pick a folder with code in it. Every thread works in its own copy, so your folder only changes when you say so.</p><Button kind="inv" className="tall" onClick={() => void openProject()}>Open a project</Button></div></div></main>;
  const together = team.length > 1, where = together ? "worktree" : place;
  const send = async (text: string) => {
    const [lead, ...rest] = team;
    const t = await attempt(() => call<Thread>("newThread", { project: project.id, place: where, check: check ?? undefined, message: { text, agent: lead!.agent, model: lead!.model, access, team: rest } }));
    if (!t) return false;
    keep("team", team);
    // The engine says so too, but maybe a moment later.
    set({ threads: { [t.id]: t, ...get().threads } });
    go({ kind: "thread", id: t.id });
    return true;
  };
  const lead = agents?.find((a) => a.id === team[0]?.agent)?.name ?? "The lead";
  const none = agents && !agents.some((a) => a.ready);
  return <main className="main"><Bar /><div className="scroll pages"><div className="fresh">
    <Logo agent="auto" size={30} className="mark" />
    <h1 className="big"><span className="t2">What should we do in</span><ProjectMenu id={project.id} onOpen={() => void openProject()} /></h1>
    {none && <p className="line t2" style={{ justifyContent: "center", marginBottom: 18 }}>No agent is ready yet.<Button kind="solid" onClick={() => go({ kind: "agents" })}>Set one up</Button></p>}
    <div className="tray"><Box below id={`new:${project.id}`} project={project.id} rows={3} placeholder="Describe a change, a bug or a question" team={team} onTeam={(t) => { setTouched(true); setTeam(t); }} access={access} onAccess={setAccess} check={check ?? checkOf(project, vm)} onCheck={setCheck} onSend={send} />
    <div className="under"><Icon name={where === "here" ? "folder" : "git-branch"} size={13} />{together ? <span className="cut grow">{lead} splits the work and brings it together</span> : <><Menu label="Where it works" button={<>{where === "here" ? "In your folder" : "In its own copy"}<Icon name="chevron-down" size={12} /></>}>{(close) => <div role="radiogroup" aria-label="Where it works" style={{ width: 300 }}>
      <Option on={place === "worktree"} title="In its own copy" onClick={() => { setPlace("worktree"); keep("place", "worktree"); close(); }}>Your folder isn’t touched until you say so, and threads never get in each other’s way.</Option>
      <Option on={place === "here"} title="In your folder" onClick={() => { setPlace("here"); keep("place", "here"); close(); }}>Edits the files you have open, including work you haven’t committed.</Option></div>}</Menu><span className="cut grow">{git && (where === "here" ? `On ${git.branch}` : `From ${git.branch}${git.dirty ? ", without your uncommitted changes" : ""}`)}</span></>}</div></div>
  </div></div></main>;
}

// ---- Agents

const BUILT_IN = new Set(["claude", "codex", "antigravity", "grok", "muse", "devin", "opencode", "hermes", "local"]);
/** The button that gets a tool ready, or shows how that's going. */
export function Fixer({ tool, fix, quiet }: { tool: string; fix: Fix; quiet?: boolean }) {
  const setup = use((s) => s.setups.find((x) => x.tool === tool));
  if (setup?.running) return <button type="button" className="b right" onClick={() => set({ over: { kind: "setup", tool, need: setup.need } })}><span className="wave">{NEED[setup.need][1]}</span></button>;
  return <Button kind={quiet ? "" : "solid"} icon={fix.command ? undefined : "external-link"} onClick={() => void fixIt(tool, fix)}>{fix.command ? NEED[fix.need][0] : "See how"}</Button>;
}
export const Ready = ({ children = "Ready" }: { children?: ReactNode }) => <span className="line t3" style={{ gap: 6 }}>{children}<Icon name="check" size={14} weight={2} className="ok" /></span>;
const versionOf = (a: AgentInfo) => a.version?.match(/\d[\w.+-]*/)?.[0] ?? a.version;
export function AgentItem({ a, plain }: { a: AgentInfo; plain?: boolean }) {
  const error = use((s) => s.setups.find((x) => x.tool === a.id && !x.running)?.error);
  const own = !BUILT_IN.has(a.id), short = a.ready ? versionOf(a) : a.fix ? { install: "Not installed", signIn: "Signed out", update: versionOf(a) ? `${versionOf(a)} needs an update` : "Needs an update", start: "Not running" }[a.fix.need] : null;
  const long = !a.ready && (!a.fix || a.fix.need === "update") ? a.reason : null;
  return <><li className="item"><Face big agent={a.id} dim={!a.ready} /><span className="who-is"><b className="cut">{a.name}</b>{short && <em className="cut">{short}</em>}</span>
    {a.ready ? plain ? <Ready /> : <span className="t3">Ready</span> : a.fix && <Fixer tool={a.id} fix={a.fix} />}
    {!plain && (a.ready || own) && <Menu right className="b i right" label={`More for ${a.name}`} button={<Icon name="ellipsis" />}>{(close) => <>
      {!own && <Row icon="users" onClick={() => { close(); set({ over: { kind: "setup", tool: a.id, need: "signIn" } }); }}>Switch account</Row>}
      {!own && a.id !== "muse" && <Row icon="download" onClick={() => { close(); set({ over: { kind: "setup", tool: a.id, need: "update" } }); }}>Update</Row>}
      {own && <Row icon="trash-2" onClick={() => { close(); set({ over: { kind: "sure", title: `Remove ${a.name}?`, yes: "Remove", text: "Orson forgets its command. The program itself stays, and so do its threads.", run: () => call("removeAgent", { id: a.id }) } }); }}>Remove</Row>}
    </>}</Menu>}</li>
    {(error || long) && <li className={`why sel ${error ? "no" : ""}`}>{error ?? long}</li>}</>;
}
const bigger = (need: number) => `Needs about ${[8, 12, 16, 24, 32, 48, 64, 96, 128].find((g) => g * 0.62e9 >= need) ?? 192} GB of memory`;
export function Models({ m, max = 99 }: { m: Machine; max?: number }) {
  const l = m.local, have = new Set(l.models.map((x) => shortModel(x.id)));
  return <>{l.models.slice(0, max).map((x) => <li className="item" key={x.id}><Face big agent="local" /><span className="who-is"><b className="cut">{shortModel(x.id)}</b><em className="cut">{x.bytes ? bytes(x.bytes) : ""}{x.server.toLowerCase() !== "ollama" ? ` in ${x.server}` : ""}</em></span>{max < 99 ? <Ready /> : <span className="t3">{x.fits ? "Ready" : "Slow here, too big for memory"}</span>}</li>)}
    {l.catalog.filter((x) => !have.has(x.tag)).slice(0, max - Math.min(max, l.models.length)).map((x) => <li className="item" key={x.tag} style={{ flexWrap: "wrap" }}><Face big agent="local" dim /><span className="who-is"><b className="cut">{x.tag}</b><em className="cut">{x.note.replace(/\.$/, "")}</em></span>
      {x.pull && !x.pull.error ? <span className="line n t3" role="status">{x.pull.total ? `${bytes(x.pull.done)} of ${bytes(x.pull.total)}` : "Starting"}<span className="meter"><span style={{ width: `${x.pull.total ? x.pull.done / x.pull.total * 100 : 0}%` }} /></span></span>
        : !x.fits ? <span className="t3">{bigger(x.bytes)}</span> : l.ollama === "missing" ? <span className="n t3">{bytes(x.bytes)}</span> : <Button kind="solid" onClick={() => void attempt(() => call("pullModel", { tag: x.tag }))}>{x.pull?.error ? "Try again" : `Download ${bytes(x.bytes)}`}</Button>}
      {x.pull?.error && <span className="why no" style={{ flexBasis: "100%", margin: 0 }}>{x.pull.error}</span>}</li>)}</>;
}
export function Agents() {
  const m = use((s) => s.machine);
  useEffect(() => { void call("refresh"); }, []);
  const local = m?.agents.find((a) => a.id === "local");
  return <Page><h1 className="big">Agents</h1>
    {!m ? <p className="lede wave">Looking for agents</p> : <>
      <section className="block"><header><h2>On this {computer}</h2><span className="cut grow t3">using your own accounts</span><Button icon="plus" className="right" onClick={() => set({ over: { kind: "custom" } })}>Custom agent</Button></header><ul className="card">{m.agents.filter((a) => a.id !== "local").map((a) => <AgentItem key={a.id} a={a} />)}</ul></section>
      <section className="block"><header><h2>Local models</h2><span className="cut grow t3">free, and nothing leaves this {computer}</span>{m.local.ollama === "missing" && local?.fix && <Fixer tool="local" fix={local.fix} />}</header><ul className="card">
        {m.local.ollama === "missing" && !m.local.models.length && <li className="item t2">Orson runs them with Ollama, which isn’t installed yet.</li>}<Models m={m} /></ul></section>
      <section className="block"><header><h2>Protection</h2></header><ul className="card">
        <li className="item"><Face big icon="shield" dim={!m.sandbox.ready} /><span className="who-is"><b>Sandbox</b><em className="cut">Agents write only to their own copy</em></span><span className={m.sandbox.ready ? "t3" : "live"}>{m.sandbox.ready ? "On" : "Off"}</span></li>
        {(!m.sandbox.ready || m.sandbox.limits) && <li className="why sel">{m.sandbox.ready ? m.sandbox.limits : m.sandbox.reason}</li>}
        <li className="item"><Face big icon="box" dim={!m.vm.ready} /><span className="who-is"><b>{m.vm.ready && !m.vm.isVm ? "Containers" : "Linux VMs"}</b><em className="cut">For tests and risky commands</em></span>{m.vm.ready ? <span className="t3">Ready</span> : m.vm.fix ? <Fixer tool="vm" fix={m.vm.fix} /> : null}</li>
        {!m.vm.ready && <li className="why sel">{m.vm.reason}</li>}</ul></section></>}
  </Page>;
}

// ---- A project

export function ProjectPage({ p }: { p: Project }) {
  const limits = use((s) => s.machine?.sandbox.limits);
  const known = use((s) => s.notes[p.id]?.notes.length ?? 0);
  useEffect(() => void loadNotes(p.id), [p.id]);
  const rows = use((s) => s.standings[p.id]), vm = use((s) => s.machine?.vm), threads = use((s) => s.threads), agents = use((s) => s.machine?.agents);
  const [git, setGit] = useState<Checkout | null>(null);
  useEffect(() => { void loadStandings(p.id); setGit(null); call<Checkout>("checkout", { project: p.id }).then(setGit, () => {}); }, [p.id]);
  const edit = (x: Partial<Project>) => void editProject(p.id, x);
  const n = Object.values(threads).filter((t) => t.projectId === p.id && !t.partOf).length, place = vm?.ready && !vm.isVm ? "container" : "VM";
  const best = [...rows ?? []].sort((a, b) => b.firstTry / b.checked - a.firstTry / a.checked || b.checked - a.checked);
  return <Page><div className="line" style={{ gap: 12 }}><h1 className="big cut grow">{p.name}</h1><Button kind="solid" icon="git-merge" onClick={() => go({ kind: "tree", id: p.id })}>Git tree</Button></div><p className="t3 sel">{tilde(p.path)}{git && `, on ${git.branch}`}</p>
    <section className="block"><header><h2>How agents do here</h2></header>
      {best.length ? <><div className="table card" role="table" aria-label="How agents do in this project"><div role="row"><span role="columnheader" className="grow">Agent and model</span><span role="columnheader" className="num">First try</span><span role="columnheader" className="num wide">In the end</span><span role="columnheader" className="num wide">Usual time</span></div>
        {best.map((r) => <div role="row" key={`${r.agent} ${r.model}`}><span role="cell" className="line grow" style={{ gap: 10 }}><Logo agent={r.agent} size={16} /><span style={{ whiteSpace: "nowrap" }}>{r.agentName}</span><span className="cut t3">{modelName(agents, r.agent, r.model)}</span></span><span role="cell" className="num">{r.firstTry} <span className="t3">of {r.checked}</span></span><span role="cell" className="num wide">{r.passed} <span className="t3">of {r.checked}</span></span><span role="cell" className="num wide t3">{r.medianMs === null ? "" : span(r.medianMs)}</span></div>)}</div>
        <p className="small t3" style={{ margin: "10px 2px 0" }}>Counts messages where an agent worked alone and your tests ran.</p></> : <p className="t3" style={{ margin: "4px 2px 0" }}>{p.checkCmd ? "Shows up once an agent has changed something and your tests ran." : "Add a test command below to see which agents get it right."}</p>}</section>
    <Block title="Tests"><Setting title="Command" hint="Runs after every change. Failures go back to the agent."><Field label="Test command" placeholder="None" value={p.checkCmd} onSave={(checkCmd) => edit({ checkCmd })} /></Setting>
      <Setting title="Where" hint={`A ${place} is a clean Linux machine that’s deleted afterwards.${vm && !vm.ready ? ` ${vm.reason}.` : ""}`}><Segs label="Where tests run" value={p.checkIn ?? (vm?.ready ? "vm" : "host")} options={[["vm", `Linux ${place}`, !vm?.ready], ["host", `This ${computer}`]]} onPick={(checkIn) => edit({ checkIn })} /></Setting>
      <Setting title="Tries" hint="How often an agent may try before it asks you."><Segs label="Tries" value={p.tries} options={[1, 2, 3, 5].map((x) => [x, String(x)])} onPick={(tries) => edit({ tries })} /></Setting></Block>
    <Block title="Browser"><Setting title="Start command" hint="Starts your project so you can look at it next to a thread. Empty means Orson works it out."><Field label="Start command" placeholder="Automatic" value={p.serveCmd ?? ""} onSave={(serveCmd) => edit({ serveCmd })} /></Setting></Block>
    {limits ? <Block title="Privacy"><p className="t3" style={{ margin: "4px 2px 0" }}>{limits}</p></Block> :
    <Block title="Privacy"><Setting title="Folders agents may also read" hint="Agents can’t see your other projects or documents. If this one needs something from another folder, add it here, with commas in between."><Field label="Folders agents may also read" placeholder="None" value={p.reads.join(", ")} onSave={(v) => edit({ reads: v.split(",").map((x) => x.trim()).filter(Boolean) })} /></Setting></Block>}
    <Block title="New copies"><Setting title="Setup" hint="Runs once in each thread’s copy."><Field label="Setup command" placeholder="None" value={p.setupCmd} onSave={(setupCmd) => edit({ setupCmd })} /></Setting>
      <Setting title={`${place === "VM" ? "VM" : "Container"} image`} hint="Has to include what your tests need."><Field label="VM image" value={p.vmImage} onSave={(vmImage) => edit({ vmImage })} /></Setting>
      <Setting title={`${place === "VM" ? "VM" : "Container"} setup`} hint={`Runs before the tests in each new ${place}.`}><Field label="VM setup" placeholder="None" value={p.vmSetup} onSave={(vmSetup) => edit({ vmSetup })} /></Setting></Block>
    <section className="block"><div className="card"><div className="set"><div>Remove from Orson<p>{n ? `Deletes its ${n === 1 ? "thread and that thread’s copy" : `${n} threads and their copies`}. ` : ""}{known > 0 && `Its ${known === 1 ? "note goes" : `${known} notes go`} too. `}Your folder stays as it is.</p></div>
      <Button kind="solid" className="bad" onClick={() => set({ over: { kind: "sure", title: `Remove ${p.name}?`, yes: "Remove", text: `${n ? `This deletes ${n === 1 ? "its thread" : `its ${n} threads`} for good, with any changes you haven’t applied or committed. ` : ""}${known ? `What agents know about it goes too: ${plural(known, "note")}. ` : ""}Your folder and its branches stay as they are.`, run: async () => { await call("removeProject", { id: p.id }); removeProject(p.id); } } })}>Remove</Button></div></div></section>
  </Page>;
}

// ---- Settings

const LOOKS: Record<Look, string> = { graphite: "Graphite", midnight: "Midnight", pine: "Pine", ember: "Ember", dusk: "Dusk", contrast: "High contrast" };
/** Each one is drawn in its own colors. The ring around the chosen one is in the current ones. */
export function Looks() {
  const { look, theme } = use((s) => s.settings), light = useLight(theme);
  const move = (e: React.KeyboardEvent) => {
    const by = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key], all = Object.keys(LOOKS) as Look[];
    if (!by) return;
    e.preventDefault();
    const n = (all.indexOf(look) + by + all.length) % all.length;
    recolor({ look: all[n]! });
    (e.currentTarget.children[n] as HTMLElement).focus();
  };
  return <div className="looks" role="radiogroup" aria-label="Theme" onKeyDown={move}>{(Object.keys(LOOKS) as Look[]).map((l) => <button type="button" key={l} className="look" role="radio" aria-checked={l === look} tabIndex={l === look ? 0 : -1} style={{ "--ring": "var(--t1)" } as React.CSSProperties} onClick={() => recolor({ look: l })}>
    <span data-look={l} data-theme={light ? "light" : "dark"} aria-hidden="true"><i><s style={{ width: "80%" }} /><u /><u style={{ width: "70%" }} /></i><b><s style={{ width: "62%" }} /><u className="kw" style={{ width: "34%" }} /><u className="fn" style={{ width: "52%" }} /><u className="st" style={{ width: "42%" }} /><em /></b></span>{LOOKS[l]}</button>)}</div>;
}
/** What Auto would do, and the user's own rules for it. */
function AutoRules({ project }: { project: string | null }) {
  const rules = use((s) => s.settings.auto), name = use((s) => project ? s.projects[project]?.name : undefined), picks = usePicks(project), [at, setAt] = useState<Task | null>(null);
  const rule = (task: Task, m?: Member) => { const { [task]: _, ...rest } = rules; void change({ auto: m ? { ...rest, [task]: m } : rest }); };
  return <Block title="Auto">
    <Setting title="Who gets what" hint={`Auto gives each message to one agent, depending on the task. It goes by whose work passed the tests${name ? `, first of all in ${name}` : ""}. Choose someone yourself to make that the rule.`}>{null}</Setting>
    {!picks ? <p className="wave" style={{ padding: "10px 0" }}>Looking for agents</p> : !picks.length ? <div className="set"><span className="grow t2">No agent is ready yet.</span><Button kind="solid" onClick={() => go({ kind: "agents" })}>Set one up</Button></div>
      : picks.map((p) => <div key={p.task} className="set rule"><div>{TASKS[p.task]}<p>{rules[p.task] && !p.rule ? "Your choice isn’t ready, so Orson chooses" : p.why[0]!.toUpperCase() + p.why.slice(1)}</p></div>
        <span className="line" style={{ marginRight: -8, gap: 0 }}><Chip m={p} on={at === p.task} onClick={() => setAt(at === p.task ? null : p.task)} />{rules[p.task] && <Tap icon="x" size={14} label={`Let Orson choose for ${TASKS[p.task].toLowerCase()}`} onClick={() => rule(p.task)} />}</span>
        {at === p.task && <Picker auto={false} className="pick below in" team={[p]} at={0} project={project} onTeam={([m]) => rule(p.task, m && { agent: m.agent, model: m.model })} onClose={() => setAt(null)} />}</div>)}
  </Block>;
}
/** What the system has to allow before agents can use other apps. It says so by itself once the user has. */
function useAble(on: boolean) {
  const [able, setAble] = useState<Able | null>(null), settled = able && (!able.possible || (able.press && able.see));
  useEffect(() => {
    if (settled && !on) return;
    let gone = false;
    const see = () => void call<{ able: Able }>("desk").then((r) => { if (!gone) setAble(r.able); }, () => {});
    see();
    const id = on && !settled ? setInterval(see, 1500) : undefined;
    return () => { gone = true; clearInterval(id); };
  }, [on, !!settled]);
  return able;
}
const LEAVE: [Leave, string][] = [["allow", "Allow"], ["ask", "Ask"], ["never", "Never"]];
const NEVER = ["Read or type your passwords", "Open System Settings, a password manager or Orson itself", "Look at your apps when no agent is working in one"];
/** Agents in the user's other apps. */
function AppsBlock() {
  const s = use((x) => x.settings), machine = use((x) => x.machine), able = useAble(s.apps);
  const allow = (what: "press" | "see") => void attempt(() => call("desk", { ask: what }));
  const need = (what: "press" | "see", title: string, hint: string) => <Setting title={title} hint={hint}>{able?.[what] ? <span className="line small t2" style={{ gap: 6 }}><Icon name="check" size={14} weight={2.2} className="ok" />Allowed</span> : <Button kind="solid" onClick={() => allow(what)}>Allow on this Mac</Button>}</Setting>;
  const rules = Object.entries(s.appRules).sort(([, a], [, b]) => a.name.localeCompare(b.name));
  const rule = (id: string, leave: Leave) => void change({ appRules: { ...s.appRules, [id]: { ...s.appRules[id]!, leave } } });
  if (able && !able.possible) return <Block title="Your apps"><Setting title="Let agents use your apps" hint="They’d try things out in your browser and other apps, the way you would."><span className="small t3">Only on a Mac so far</span></Setting></Block>;
  const known = (machine?.agents ?? []).filter((a) => a.ready);
  return <><Block title="Your apps">
    <Setting title="Let agents use your apps" hint="They click and type the way you would, each with a cursor of its own. An island at the top of your screen says what they’re thinking. Click in an app yourself and the agent lets go."><Switch label="Let agents use your apps" on={s.apps} onFlip={(apps) => void change({ apps })} /></Setting>
    {s.apps && <>
      {able && need("press", "Accessibility", "So agents can read windows, click and type. Your Mac lists it as Orson Hands.")}
      {able && need("see", "Screen Recording", "So agents can take a picture of the window they’re in. They can work without it.")}
      <Setting title="Cursor speed" hint={{ slow: "Slow enough to watch every click.", even: "Quick, and you can still see what happens.", fast: "As fast as the apps can keep up." }[s.pace]}><Segs label="Cursor speed" value={s.pace} options={[["slow", "Easy to follow"], ["even", "Balanced"], ["fast", "Fastest"]]} onPick={(pace) => void change({ pace })} /></Setting>
    </>}
  </Block>
  {s.apps && <Block title="Apps agents can use">
    {rules.map(([id, r]) => <Setting key={id} title={r.name}><Segs label={r.name} value={r.leave} options={LEAVE} onPick={(leave) => rule(id, leave)} /></Setting>)}
    <Setting title={rules.length ? "Every other app" : "Every app"} hint="Orson asks the first time an agent wants to use one in a thread."><span className="small t3">Asks you</span></Setting>
    <Setting title="Sending, buying, posting, deleting, signing in" hint="Orson goes by the words on a button and by what the agent says it does. That catches most of it, not everything, so keep an eye on what matters."><span className="small t3">Always asks you</span></Setting>
    <div className="set"><div>What agents never do<ul className="nevers">{NEVER.map((n) => <li key={n}><Icon name="x" size={13} />{n}</li>)}</ul></div></div>
    {known.length > 0 && <div className="set"><div>Their cursors<p>One color for each agent, from its maker’s own branding.</p></div><span className="points">{known.map((a) => <span key={a.id}><Arrow agent={a.id} size={20} /><NameTag agent={a.id} name={a.name} /></span>)}</span></div>}
  </Block>}</>;
}
const Keys = ({ label, keys }: { label: string; keys: string[] }) => <div className="line keys"><span className="grow">{label}</span><span className="line" style={{ gap: 3 }}>{keys.map((k, i) => <kbd key={i}>{k}</kbd>)}</span></div>;
export function SettingsPage() {
  const s = use((x) => x.settings), newer = use((x) => x.newer), room = use((x) => x.room), project = use((x) => x.project), [at, setAt] = useState(false);
  const mod = mac ? "⌘" : "Ctrl";
  return <Page><h1 className="big">Settings</h1>
    <Block title="Look"><Looks /><Setting title="Appearance"><Segs label="Appearance" value={s.theme} options={[["system", "System"], ["dark", "Dark"], ["light", "Light"]]} onPick={(theme) => recolor({ theme })} /></Setting><Setting title="Wrap long lines in changes"><Switch label="Wrap long lines" on={s.wrap} onFlip={(wrap) => void change({ wrap })} /></Setting></Block>
    <Block title="New threads"><Setting title="Agent and model" hint="You can switch at any point in a thread."><span className="line" style={{ marginRight: -8, gap: 0 }}>{s.agent ? <><Chip m={s.agent} on={at} onClick={() => setAt(!at)} /><Tap icon="x" size={14} label="Use the last one again" onClick={() => void change({ agent: null })} /></> : <button type="button" data-chip className="b strong" aria-expanded={at} onClick={() => setAt(!at)}>Whoever you used last<Icon name="chevron-down" size={13} className="ico" /></button>}</span></Setting>
      {at && <div className="line" style={{ justifyContent: "flex-end", marginBottom: 12 }}><Picker className="pick below in" team={s.agent ? [s.agent] : []} at={0} project={project} onTeam={([agent]) => void change({ agent: agent ?? null })} onClose={() => setAt(false)} /></div>}
      <Setting title="Agents may" hint={ACCESS[s.access][1]}><Segs label="What agents may do" value={s.access} options={(Object.keys(ACCESS) as Access[]).map((a) => [a, ACCESS[a][0]])} onPick={(access) => void change({ access })} /></Setting>
      <Setting title="Agents at the same time" hint={`Automatic is ${room.suits}, which suits this ${computer}’s memory. Local models always run one at a time.`}><Segs label="Agents at the same time" value={s.atOnce} options={[[null, "Automatic"], ...[1, 2, 3, 4, 6, 8].filter((n) => n <= room.most).map((n): [number, string] => [n, String(n)])]} onPick={(atOnce) => void change({ atOnce })} /></Setting></Block>
    <AutoRules project={project} />
    <Block title="Memory"><Setting title="When an agent learns something about a project" hint="It can suggest a note. Nothing is kept until you say so."><Segs label="When an agent learns something" value={s.learn ? "ask" : "no"} options={[["ask", "Ask me"], ["no", "Ignore it"]]} onPick={(v) => void change({ learn: v === "ask" })} /></Setting></Block>
    <AppsBlock />
    <Block title="Tell me when"><Setting title="A thread finishes"><Switch label="A thread finishes" on={s.tellDone} onFlip={(tellDone) => void change({ tellDone })} /></Setting><Setting title="Tests still fail, or an agent gets stuck"><Switch label="Tests still fail, or an agent gets stuck" on={s.tellStuck} onFlip={(tellStuck) => void change({ tellStuck })} /></Setting>
      <Setting title="A new version of Orson is out" hint="Orson looks at its releases on GitHub once a day. It sends nothing about you."><Switch label="A new version of Orson is out" on={s.tellNew} onFlip={(tellNew) => void change({ tellNew })} /></Setting></Block>
    <section className="block"><header><h2>Shortcuts</h2></header><div className="card"><Keys label="New thread" keys={[mod, "N"]} /><Keys label="Search" keys={[mod, "K"]} /><Keys label="Open a project" keys={[mod, "O"]} /><Keys label="Show or hide sidebar" keys={[mod, "B"]} /><Keys label="Show or hide changes" keys={[mod, "D"]} /><Keys label="Show or hide terminal" keys={[mod, "J"]} /><Keys label="Stop the agent" keys={["esc"]} />{s.apps && <Keys label="Stop every agent in your apps, from anywhere" keys={["esc", "esc"]} />}</div></section>
    <div className="line small t3" style={{ marginTop: 28, padding: "0 2px" }}>Orson Code {VERSION}{newer && <Button onClick={() => set({ over: { kind: "newer" } })}>{newer} is ready</Button>}<span className="grow" /><Button onClick={() => set({ welcome: true })}>Show the welcome again</Button><Button onClick={() => void attempt(openLicenses)}>Open source licenses</Button></div>
  </Page>;
}
