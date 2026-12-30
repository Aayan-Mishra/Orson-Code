import { useEffect, useRef, useState } from "react";
import { call, inApp, openNotes } from "./api.ts";
import { Button, Face, Icon, Logo, Menu, Row, Sheet, Tap, Turner, plural } from "./bits.tsx";
import { Block, Page } from "./Pages.tsx";
import { attempt, go, loadNotes, say, set, use } from "./store.ts";
import type { AgentInfo, Event, Idea, Note } from "./types.ts";

const waits = (i: Idea) => i.said === "waiting";
export const useWaiting = (project?: string) => use((s) => s.ideas).filter((i) => waits(i) && (!project || i.projectId === project));
const when = (t: number) => {
  const m = Math.floor((Date.now() - t) / 60_000), h = Math.floor(m / 60), d = Math.floor(h / 24);
  return m < 1 ? "just now" : m < 60 ? `${plural(m, "minute")} ago` : h < 24 ? `${plural(h, "hour")} ago` : d < 2 ? "yesterday" : d < 21 ? `${d} days ago` : `${Math.floor(d / 7)} weeks ago`;
};
const keepIt = (i: Idea, text?: string) => attempt(async () => { await call("keepIdea", { id: i.id, text }); return true; });
const dropIt = (i: Idea) => attempt(() => call("dropIdea", { id: i.id }));

/** Which thread something came from, if that's still there. */
function From({ i }: { i: Idea }) {
  const there = use((s) => !!s.threads[i.thread]);
  return there ? <button type="button" className="link" onClick={() => go({ kind: "thread", id: i.thread })}>{i.title}</button> : <>{i.title}</>;
}
/** What to look out for before keeping one. */
const Careful = ({ i }: { i: Idea }) => i.web ? <em className="warn"><Icon name="triangle-alert" size={13} weight={1.8} />{i.agentName} had been outside your project before this, on a website or in a message. Make sure it’s true.</em> : null;
const Instead = ({ i }: { i: Idea }) => i.instead ? <em className="was">Instead of: <s>{i.instead}</s></em> : null;

/** A suggestion in the thread it came up in. */
export function Learned({ i }: { i: Idea }) {
  const project = use((s) => s.projects[i.projectId]?.name) ?? "this project", [edit, setEdit] = useState<string | null>(null);
  const field = useRef<HTMLTextAreaElement>(null), wrote = edit !== null;
  useEffect(() => { if (wrote) { field.current?.focus(); field.current?.select(); } }, [wrote]);
  const again = <Button className="right" onClick={() => void attempt(() => call("askAgain", { id: i.id }))}>Undo</Button>;
  if (i.said === "kept") return <div className="line small t3 in"><Icon name="check" size={14} weight={2.2} className="ok" /><span className="grow cut" title={i.text}><button type="button" className="link" onClick={() => go({ kind: "memory", id: i.projectId })}>Every agent in {project}</button> now knows: {i.text}</span>{again}</div>;
  if (i.said === "dropped") return <div className="line small t3 in"><Icon name="x" size={14} weight={2} /><span className="grow cut" title={i.text}>Not kept: {i.text}</span>{again}</div>;
  const keep = async () => { if (await keepIt(i, edit?.trim() || undefined)) setEdit(null); };
  return <section className="learned card" aria-label="Worth remembering?">
    <header><Icon name="notebook" size={15} /><span className="w5 grow">Worth remembering?</span><span className="small t3 cut">for {project}</span></header>
    {wrote ? <textarea ref={field} className="fld" rows={2} aria-label="The note" value={edit} onChange={(e) => setEdit(e.target.value)} onKeyDown={(e) => { if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) { e.preventDefault(); void keep(); } if (e.key === "Escape") { e.preventDefault(); setEdit(null); } }} /> : <p className="sel">{i.text}</p>}
    <div className="small t3 sel">{i.why}<Instead i={i} /><Careful i={i} /></div>
    <footer>{wrote ? <Button onClick={() => setEdit(null)}>Cancel</Button> : <><Button onClick={() => void dropIt(i)}>{i.instead ? "Keep the old one" : "No"}</Button><Button onClick={() => setEdit(i.text)}>Edit</Button></>}<Button kind="solid" disabled={edit?.trim() === ""} onClick={() => void keep()}>{i.instead ? "Use this one" : "Keep"}</Button></footer>
  </section>;
}

/** What an agent knew before it started. */
export function Knew({ e }: { e: Event }) {
  const [open, setOpen] = useState(false), n = Number(e.title);
  return <section className="how knew" aria-label="What it knew at the start"><button type="button" aria-expanded={open} onClick={() => setOpen(!open)}><Icon name="notebook" size={14} /><span className="cut">Started with {plural(n, "note")}</span><Turner open={open} /></button>
    {open && <ul className="card in sel">{e.body.split("\n").map((l, k) => <li key={k}>{l.replace(/^\d+\. /, "")}</li>)}</ul>}</section>;
}

const byWhom = (agents: AgentInfo[] | undefined, by: string | null) => by && (/^(you|me)\b/i.test(by) ? "user" : agents?.find((a) => by.startsWith(`${a.name},`) || by === a.name)?.id);
function Item({ n, project }: { n: Note; project: string }) {
  const i = use((s) => s.ideas.find((x) => x.id === n.idea)), agents = use((s) => s.machine?.agents), who = i?.agent ?? byWhom(agents, n.by);
  const edit = () => set({ over: { kind: "note", project, was: n.text } });
  return <li className="item top">{who && who !== "user" ? <Face big agent={who} /> : <Face big icon={n.by ? "user" : "file-text"} />}
    <span className="who-is"><b className="long"><button type="button" onClick={edit}>{n.text}</button></b><em>{i ? <>{i.agentName}, from <From i={i} />, {when(i.at)}</> : n.by ? n.by[0]!.toUpperCase() + n.by.slice(1) : "Written in the file"}</em></span>
    <Menu right className="b i right" label="More for this note" button={<Icon name="ellipsis" />}>{(close) => <><Row icon="pencil" onClick={() => { close(); edit(); }}>Edit</Row><Row icon="trash-2" onClick={() => { close(); void forget(project, n.text); }}>Delete</Row></>}</Menu></li>;
}
const forget = (project: string, text: string) => attempt(async () => { await call("forgetNote", { project, text }); say("Deleted. Agents won’t hear it any more."); return true; });
function Waiting({ i }: { i: Idea }) {
  return <li className="item top"><Face big agent={i.agent} /><span className="who-is sel"><b className="long">{i.text}</b><em>{i.why}</em><em>{i.agentName}, from <From i={i} />, {when(i.at)}</em><Instead i={i} /><Careful i={i} /></span>
    <span className="acts">{i.instead ? <Button onClick={() => void dropIt(i)}>Keep the old one</Button> : <Tap icon="x" label="Don’t keep it" onClick={() => void dropIt(i)} />}<Tap icon="pencil" size={15} label="Edit" onClick={() => set({ over: { kind: "note", project: i.projectId, was: null, idea: i.id } })} /><Button kind="solid" onClick={() => void keepIt(i)}>{i.instead ? "Use this one" : "Keep"}</Button></span></li>;
}
const Step = ({ icon, title, children }: { icon: string; title: string; children: string }) => <li className="item"><Face big icon={icon} /><span className="who-is"><b>{title}</b><em>{children}</em></span></li>;

export function MemoryPage({ id }: { id: string | null }) {
  const projects = use((s) => s.projects), all = useWaiting(), known = use((s) => id ? s.notes[id] : undefined), learn = use((s) => s.settings.learn);
  // The user may have been in the file meanwhile.
  useEffect(() => { if (!id) return; const load = () => void loadNotes(id); load(); addEventListener("focus", load); return () => removeEventListener("focus", load); }, [id]);
  const p = id ? projects[id] : undefined, waiting = all.filter((i) => i.projectId === id).sort((a, b) => b.at - a.at);
  const write = <Button icon="plus" className="right" onClick={() => set({ over: { kind: "note", project: id!, was: null } })}>Write one</Button>;
  if (!p) return <Page><h1 className="big">Memory</h1><p className="lede">Your agents forget everything between threads. Orson remembers it for them, one project at a time. Open a project first.</p></Page>;
  const none = known && !known.notes.length;
  return <Page><div className="line" style={{ gap: 12 }}><h1 className="big grow">Memory</h1>
    <Menu right className="b solid" label="Choose a project" button={<><Icon name="folder" size={14} /><span className="cut">{p.name}</span><Icon name="chevron-down" size={13} className="ico" /></>}>{(close) => Object.values(projects).sort((a, b) => a.name.localeCompare(b.name)).map((x) => { const n = all.filter((i) => i.projectId === x.id).length; return <Row key={x.id} icon="folder" on={x.id === id} end={n > 0 && <span className="n small live">{n} waiting</span>} onClick={() => { close(); go({ kind: "memory", id: x.id }); }}>{x.name}</Row>; })}</Menu></div>
    <p className="lede">{none && !waiting.length ? "Your agents forget everything between threads. Here’s where Orson remembers it for them." : "What your agents have learned about this project. They suggest a note, you decide, and from then on every agent here knows it."}</p>
    {waiting.length > 0 && <Block title="Waiting for you" note="no agent hears these until you keep them"><ul>{waiting.map((i) => <Waiting key={i.id} i={i} />)}</ul></Block>}
    {!known ? null : none ? waiting.length ? <div className="line" style={{ marginTop: 20 }}>{write}</div> : <Block title="How it works" end={write}><ul>
      <Step icon="square-pen" title="An agent learns something">{learn ? "Such as a step the tests need, or a mistake that’s easy to make." : "Suggestions are off, so for now this is only for what you write yourself."}</Step><Step icon="check" title="You decide if it’s worth keeping">It asks in the thread. Nothing is kept behind your back.</Step><Step icon="users" title="Every agent here knows it from then on">Codex can learn it, and Claude Code can use it in the next thread.</Step></ul></Block>
      : <Block title={p.name} note={`${plural(known.notes.length, "note")}, for every agent in this project`} end={write}><ul>{known.notes.map((n, k) => <Item key={`${k} ${n.text}`} n={n} project={p.id} />)}</ul></Block>}
    {known && <div className="line small t3" style={{ margin: "14px 2px 0", alignItems: "flex-start" }}><span className="grow" style={{ textWrap: "pretty" }}>{known.left > 0 && `That’s more than an agent reads before it starts, so it has to look up the last ${known.left}. `}These stay in {p.name}. They’re in a plain file on this computer, so you can change them in any editor. Rules in a file like AGENTS.md still count.</span>{inApp && <Button icon="external-link" className="right" onClick={() => void attempt(() => openNotes(p.id))}>Open the file</Button>}</div>}
  </Page>;
}

/** A note on its own: a new one, one that's there, or a suggestion in the user's words. */
export function NoteSheet({ project, was, idea }: { project: string; was: string | null; idea?: string }) {
  const n = use((s) => s.notes[project]?.notes.find((x) => x.text === was)), i = use((s) => s.ideas.find((x) => x.id === (idea ?? n?.idea))), name = use((s) => s.projects[project]?.name);
  const [text, setText] = useState(was ?? i?.text ?? ""), [error, setError] = useState(""), close = () => set({ over: null });
  const save = async () => { try { await (idea ? call("keepIdea", { id: idea, text }) : call("writeNote", { project, text, was })); close(); } catch (e) { setError((e as Error).message); } };
  const title = was || idea ? "Note" : "New note";
  return <Sheet label={title} width={520} onClose={close}><header><h1>{title}</h1><Tap icon="x" label="Close" onClick={close} /></header><form onSubmit={(e) => { e.preventDefault(); void save(); }} style={{ display: "contents" }}>
    <div className="body"><label>What agents in {name} get to read<textarea data-first className="fld note" rows={3} placeholder="Prices are in cents, never decimals." value={text} onChange={(e) => { setText(e.target.value); setError(""); }} onKeyDown={(e) => { if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) { e.preventDefault(); if (text.trim()) void save(); } }} /></label>
      {error && <p className="no" role="alert" style={{ marginTop: 10 }}>{error}</p>}
      {i && <><h2 className="small t2">Where it came from</h2><div className="card came"><div className="line" style={{ gap: 9 }}><Logo agent={i.agent} /><span className="grow cut">{i.agentName}, in <From i={i} /></span><span className="small t3">{when(i.at)}</span></div>{(i.why || i.instead || i.web) && <div className="small t2 sel">{i.why}<Instead i={i} /><Careful i={i} /></div>}</div></>}</div>
    <footer>{was && <Button className="tall bad" style={{ marginRight: "auto" }} onClick={() => void forget(project, was).then((ok) => ok && close())}>Delete</Button>}<Button className="tall" onClick={close}>Cancel</Button><button type="submit" className="b inv tall" disabled={!text.trim() || text.trim() === was}>{idea || !was ? "Keep" : "Save"}</button></footer></form></Sheet>;
}
