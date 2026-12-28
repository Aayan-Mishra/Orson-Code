import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { call } from "./api.ts";
import { Button, Face, Icon, Logo, Menu, NEED, Option, Row, Segs, Ring, Tap, arrows, shortModel } from "./bits.tsx";
import { AUTO, attempt, chooseProject, drafts, fixIt, go, set, use } from "./store.ts";
import type { Access, AgentInfo, Check, Member, Picked, Standing, Task } from "./types.ts";

export const ACCESS: Record<Access, [string, string]> = {
  write: ["Can edit", "They can change files and run commands, but only inside their own copy of your project."],
  read: ["Look only", "They can read your code and answer questions. They can’t change anything."],
  full: ["Full access", "No limits. They can change anything on this computer that you can."],
};
export const TASKS: Record<Task, string> = { question: "Questions", fix: "Bug fixes", feature: "New features", interface: "Interface work", tests: "Tests", refactor: "Refactoring", docs: "Docs" };
/** Who Auto would give what right now. It changes with every result and with every agent that comes or goes. */
export function usePicks(project: string | null, on = true): Picked[] | null {
  const [picks, setPicks] = useState<Picked[] | null>(null);
  const agents = use((s) => s.machine?.agents), rules = use((s) => s.settings.auto), results = use((s) => project ? s.standings[project] : undefined);
  useEffect(() => {
    if (!on || !agents) return;
    let gone = false;
    call<Picked[]>("picks", { project: project ?? "" }).then((p) => { if (!gone) setPicks(p); }, () => { if (!gone) setPicks([]); });
    return () => { gone = true; };
  }, [project, on, agents, rules, results]);
  return picks;
}
const NONE: Standing[] = [];
const MAKERS: Record<string, string> = { opencode: "OpenCode", nous: "Nous Portal", custom: "your own server", nvidia: "NVIDIA", openai: "OpenAI", openrouter: "OpenRouter", github: "GitHub", "github-copilot": "GitHub Copilot", xai: "xAI", deepseek: "DeepSeek", ollama: "Ollama", lmstudio: "LM Studio" };
const maker = (id: string) => MAKERS[id] ?? id[0]!.toUpperCase() + id.slice(1).replaceAll("-", " ");
/** An agent's models, by where they come from if it gets them from several places. Older ones come last. */
function grouped(a: AgentInfo): [string, string[]][] {
  if (a.id === "local") return [["", a.models]];
  const by = new Map<string, string[]>();
  for (const m of a.models) { const from = m.indexOf(a.id === "hermes" ? ":" : "/"), k = a.about[m]?.older ? "Earlier versions" : from > 0 ? `From ${maker(m.slice(0, from))}` : ""; by.set(k, [...(by.get(k) ?? []), m]); }
  return [...by].sort(([a], [b]) => +(a === "Earlier versions") - +(b === "Earlier versions"));
}
/** The listed model behind a short name. */
const real = (a: AgentInfo | undefined, m: string | undefined) => m && (a?.about[m]?.is ?? m);
const SCORES = [["price", "Price"], ["smart", "Intelligence"], ["fast", "Speed"]] as const;
const money = (n: number) => `$${n % 1 ? n.toFixed(2) : n}`;
const price = (a: AgentInfo, m: string, x = a.about[m]) => !x?.cost ? m === "default" ? "Depends on what it’s set to" : "No price to go by" : x.cost[1] ? `${money(x.cost[0])} in, ${money(x.cost[1])} out per million tokens without a plan` : a.id === "local" ? "Free. Its speed depends on this computer" : `Free through ${a.name}`;
const EFFORT: Record<string, string> = { minimal: "Minimal", low: "Low", medium: "Medium", high: "High", xhigh: "Extra high", max: "Max" };
/** The same model at different efforts belongs together. Gives each model's ids. */
function byModel(a: AgentInfo, list: string[]): string[][] {
  const by = new Map<string, string[]>();
  for (const m of list) { const e = a.about[m]?.effort, k = e ? m.slice(0, -e.length) : m; by.set(k, [...(by.get(k) ?? []), m]); }
  return [...by.values()];
}
/** A model, what it's good at, and how it scores. */
function Model({ a, m, name, on, from, tried, onSee, onPick }: { a: AgentInfo; m: string; name?: string; on: boolean; /** Say whose it is. */ from?: boolean; tried: string; onSee: () => void; onPick: () => void }) {
  const x = a.about[m];
  return <button type="button" className={`row model ${on ? "on" : ""}`} aria-pressed={on} title={x?.note ? `${m}\n${x.note}` : m} onClick={onPick} onPointerEnter={onSee} onFocus={onSee}>
    {from && <Logo agent={a.id} />}
    <span className="grow about"><span className="line"><b className="cut">{name ?? x?.name ?? shortModel(m)}</b>{on && <Icon name="check" size={13} weight={2.4} />}{tried && <span className="small t3 tried">{tried}</span>}</span><span className="cut small t3">{from && `${a.name}${x?.note ? ". " : ""}`}{x?.note}</span></span>
    <span className="scores">{SCORES.map(([k, name]) => <span key={k} role="img" aria-label={x?.[k] ? `${name} ${x[k]} out of 5` : `${name} unknown`} title={x?.[k] ? `${name}: ${x[k]} out of 5` : `${name}: nothing to go by`}><em>{name}</em>{x?.[k] ? [1, 2, 3, 4, 5].map((n) => <i key={n} className={n <= x[k]! ? "on" : ""} />) : <s />}</span>)}</span>
  </button>;
}
const Heads = ({ children }: { children: ReactNode }) => <h3 className="heads"><span className="cut grow">{children}</span>{SCORES.map(([k, name]) => <span key={k} className="head" aria-hidden>{name}</span>)}</h3>;

/** Close when the user clicks somewhere else. */
function useAway(box: React.RefObject<HTMLElement | null>, onClose: () => void) {
  useEffect(() => {
    box.current?.scrollIntoView({ block: "nearest" });
    const away = (e: PointerEvent) => { const t = e.target as Element; if (!box.current?.contains(t) && !t.closest("[data-chip]")) onClose(); };
    addEventListener("pointerdown", away);
    return () => removeEventListener("pointerdown", away);
  }, []);
}
/** Everyone on the team. Choosing one changes who that is. */
function Members({ team, onPick, onClose, className }: { team: Member[]; onPick: (at: number) => void; onClose: () => void; className: string }) {
  const agents = use((s) => s.machine?.agents), box = useRef<HTMLElement>(null);
  useAway(box, onClose);
  useEffect(() => box.current?.querySelector("button")?.focus(), []);
  return <section ref={box} className={className} aria-label="Team" onKeyDown={(e) => { if (e.key === "Escape") { e.stopPropagation(); onClose(); } else arrows(e, box.current!); }}><div className="members">
    {team.map((m, n) => <button type="button" key={n} className="row" onClick={() => onPick(n)}><Face agent={m.agent} /><span className="cut">{agents?.find((a) => a.id === m.agent)?.name ?? m.agent}</span><span className="cut grow t3">{agents?.find((a) => a.id === m.agent)?.about[m.model]?.name ?? shortModel(m.model)}</span>{!n && <span className="small t3">Leads</span>}<Icon name="chevron-right" size={14} className="ico" /></button>)}
    <button type="button" className="row add" onClick={() => onPick(team.length)}><Icon name="plus" />Add another agent</button></div></section>;
}
/** Who works on something: an agent and one of its models. */
export function Picker({ team, at, project, onTeam, onClose, onBack, auto = true, className = "pick in" }: { /** Whether the choice can be left to Orson. */ auto?: boolean; team: Member[]; /** Which one to change. Past the end adds one. */ at: number; project: string | null; onTeam: (t: Member[]) => void; onClose: () => void; /** If it came from the list of the team. */ onBack?: () => void; className?: string }) {
  const agents = use((s) => s.machine?.agents), setups = use((s) => s.setups);
  const standings = use((s) => project ? s.standings[project] : undefined) ?? NONE;
  const mine = team[at], back = onBack ?? onClose;
  const [picked, setTab] = useState<string>();
  const tab = picked ?? mine?.agent ?? agents?.find((a) => a.ready && !team.some((m) => m.agent === a.id))?.id ?? team[0]?.agent ?? agents?.[0]?.id;
  const [find, setFind] = useState("");
  const box = useRef<HTMLElement>(null);
  const shown = agents?.find((a) => a.id === tab), typed = find.trim();
  // It hands work to one agent at a time, so it takes the place of a whole team.
  const canAuto = auto && at === 0, picks = usePicks(project, canAuto && tab === AUTO.agent);
  const note = (agent: string, model: string) => { const r = standings.find((x) => x.agent === agent && x.model === model); return r ? `Passed ${r.firstTry} of ${r.checked} first try` : ""; };
  const [seen, see] = useState<[AgentInfo, string]>();
  const choose = (agent: string, model: string) => { onTeam(Object.assign([...team], { [at]: { agent, model } })); back(); };
  const hits = useMemo(() => {
    const words = typed.toLowerCase().split(/\s+/);
    return typed ? (agents ?? []).filter((a) => a.ready).flatMap((a) => a.models.filter((m) => words.every((w) => `${m} ${a.about[m]?.name} ${a.name}`.toLowerCase().includes(w))).map((m) => ({ a, m }))).sort((x, y) => +!!x.a.about[x.m]?.older - +!!y.a.about[y.m]?.older).slice(0, 80) : [];
  }, [agents, typed]);
  useAway(box, onClose);
  const keys = (e: React.KeyboardEvent) => {
    if (e.key === "Escape") { e.stopPropagation(); return back(); }
    const typing = (e.target as HTMLElement).matches("input");
    if (typing && e.key === "Enter" && hits[0]) { e.preventDefault(); return choose(hits[0].a.id, hits[0].m); }
    if (typing && e.key === "ArrowDown") { e.preventDefault(); return box.current?.querySelector<HTMLElement>(".which button")?.focus(); }
    arrows(e, (e.target as HTMLElement).closest<HTMLElement>(".who, .which") ?? box.current!);
  };
  const setup = setups.find((s) => s.tool === tab && s.running);
  // It only says in a conversation which models it has, so it's asked once someone wants to know.
  const quiet = shown?.id === "hermes" && shown.ready && shown.models.length < 2, [asking, setAsking] = useState(false);
  useEffect(() => {
    if (!quiet) return;
    let gone = false;
    const done = () => { if (!gone) setAsking(false); };
    setAsking(true); call("models", { agent: "hermes" }).then(done, done);
    return () => { gone = true; setAsking(false); };
  }, [quiet]);
  // The one under the pointer, else the one that's chosen.
  const [who, which] = seen && (typed || seen[0].id === tab) ? seen : [shown, shown?.id === mine?.agent ? real(shown, mine?.model) : shown?.models[0]];
  const scored = typed ? hits.length > 0 : !!shown?.ready && tab !== AUTO.agent;
  return <section ref={box} className={className} aria-label="Choose an agent and a model" onKeyDown={keys}>
    <label>{onBack ? <Tap icon="arrow-left" label="Back to the team" style={{ margin: "0 -4px 0 -8px" }} onClick={onBack} /> : <Icon name="search" size={15} />}<input autoFocus type="text" spellCheck={false} aria-label="Search every agent's models" placeholder="Search every agent's models" value={find} onChange={(e) => setFind(e.target.value)} /></label>
    {typed ? <div className="lists"><div className="which" role="group" aria-label="Matching models">
      {hits.length > 0 && <Heads>{hits.length === 1 ? "1 match" : `${hits.length} matches`}</Heads>}
      {hits.map(({ a, m }) => <Model key={`${a.id} ${m}`} a={a} m={m} from on={mine?.agent === a.id && real(a, mine.model) === m} tried={note(a.id, m)} onSee={() => see([a, m])} onPick={() => choose(a.id, m)} />)}
      {!hits.length && <p className="t2" style={{ padding: 8 }}>No agent lists a model like that.</p>}
      {shown?.ready && shown.id !== "local" && <Row icon="pencil" onClick={() => choose(shown.id, typed)}>Use “{typed}” with {shown.name}</Row>}
    </div></div> : <div className="lists">
      <div className="who" role="group" aria-label="Agents">{canAuto && agents && <button type="button" className={`row ${tab === AUTO.agent ? "on" : ""}`} aria-pressed={tab === AUTO.agent} onClick={() => setTab(AUTO.agent)}><Logo agent="auto" /><span className="cut grow">Auto</span></button>}{agents?.map((a) => <button type="button" key={a.id} className={`row ${a.id === tab ? "on" : ""} ${a.ready ? "" : "off"}`} aria-pressed={a.id === tab} title={a.name} onClick={() => setTab(a.id)}><Logo agent={a.id} /><span className="cut grow">{a.name}</span>{!a.ready && a.fix && <span className="small t3 wide">{NEED[a.fix.need][0]}</span>}</button>)}</div>
      {canAuto && tab === AUTO.agent ? <div className="which" role="group" aria-label="Auto">
        <button type="button" className={`row ${mine?.agent === AUTO.agent ? "on" : ""}`} aria-pressed={mine?.agent === AUTO.agent} onClick={() => { onTeam([AUTO]); onClose(); }}><span className="cut" style={{ color: "var(--t1)" }}>Let Orson choose</span><span className="grow">{mine?.agent === AUTO.agent && <Icon name="check" size={14} weight={2.2} />}</span></button>
        <p className="small t3" style={{ padding: "4px 8px 6px", textWrap: "pretty" }}>Each message goes to whoever has the best results at that kind of task.{team.length > 1 ? " It works alone, without a team." : ""}</p>
        {!!picks?.length && <><h3>Right now that’s</h3>{picks.map((p) => <div key={p.task} className="line would" title={`${p.agentName}: ${p.why}`}><span className="cut grow">{TASKS[p.task]}</span><Logo agent={p.agent} size={14} /><span className="cut">{p.agentName}</span></div>)}</>}
      </div> : <div className="which" role="group" aria-label={`${shown?.name ?? "Agent"}'s models`}>
        {!agents && <p className="t2" style={{ padding: 8 }}>Looking for agents…</p>}
        {shown?.ready && <Heads>{shown.id === "local" ? "On this computer" : "Models"}</Heads>}
        {shown?.ready && grouped(shown).map(([label, list]) => <div key={label}>{label && <h3>{label}</h3>}
          {byModel(shown, list).map((same) => {
            // At one of several efforts: the one that's chosen, else a high one, which is what they're usually listed first with.
            const now = mine?.agent === shown.id ? real(shown, mine.model) : undefined, m = same.find((m) => m === now) ?? same.find((m) => shown.about[m]?.effort === "high") ?? same[0]!;
            const model = <Model key={m} a={shown} m={m} name={same.length > 1 ? shown.about[m]?.name.replace(/\s*\([^)]*\)$/, "") : undefined} on={m === now} tried={note(shown.id, m)} onSee={() => see([shown, m])} onPick={() => choose(shown.id, m)} />;
            return same.length < 2 ? model : <div key={same[0]} className="same">{model}<div className="efforts" role="group" aria-label="How hard it thinks">{same.map((m) => <button type="button" key={m} className="b" aria-pressed={m === now} title={m} onPointerEnter={() => see([shown, m])} onFocus={() => see([shown, m])} onClick={() => choose(shown.id, m)}>{EFFORT[shown.about[m]?.effort ?? ""] ?? shortModel(m)}</button>)}</div></div>;
          })}</div>)}
        {asking && <p className="line small t3" style={{ padding: "6px 8px" }} role="status"><Ring size={13} />Asking {shown?.name} for its models</p>}
        {shown && !shown.ready && <div style={{ padding: 8 }}><p className="t2" style={{ marginBottom: 12, overflowWrap: "anywhere" }}>{shown.reason ?? `${shown.name} can’t be used right now.`}</p>
          {shown.id === "local" && !shown.fix ? <Button kind="solid" onClick={() => go({ kind: "agents" })}>Choose a model to download</Button>
            : shown.fix && <Button kind="solid" onClick={() => { onClose(); void fixIt(shown.id, shown.fix!); }}>{setup ? `${NEED[setup.need][1]}…` : shown.fix.command ? NEED[shown.fix.need][0] : "See how"}</Button>}</div>}
        {shown?.id === "local" && shown.ready && <Row icon="download" onClick={() => go({ kind: "agents" })}>Download another</Row>}
      </div>}</div>}
    {scored && who && which && <p className="facts small"><span className="cut grow"><b>{who.about[which]?.name ?? shortModel(which)}</b>{price(who, which)}</span><span title="Price is what the maker charges. Intelligence is the Epoch Capabilities Index by Epoch AI, CC BY 4.0. Speed is how the maker describes the model.">Fuller is better<span className="wide">. Intelligence by Epoch AI</span></span></p>}
    {team.length > 1 && mine && <footer><span className="cut grow t3">{at ? "Works on the parts the lead hands out" : "Leads the team: splits the work and puts it together"}</span>
      {at > 0 && <Button onClick={() => { onTeam([mine, ...team.filter((_, i) => i !== at)]); back(); }}>Make lead</Button>}<Button onClick={() => { onTeam(team.filter((_, i) => i !== at)); onClose(); }}>Remove</Button></footer>}
  </section>;
}

/** One agent and its model, as a button that changes them. */
export function Chip({ m, on, onClick }: { m: Member | undefined; on: boolean; onClick: () => void }) {
  const a = use((s) => s.machine?.agents.find((x) => x.id === m?.agent)), looking = use((s) => !s.machine);
  return <button type="button" data-chip className="b chip" aria-expanded={on} title="Change agent or model" onClick={onClick}>
    {m ? m.agent === AUTO.agent ? <><Logo agent="auto" /><span>Auto</span></> : <><Logo agent={m.agent} /><span>{a?.name ?? m.agent}</span><span className="cut">{a?.about[m.model]?.name ?? shortModel(m.model)}</span></> : <span>{looking ? "Looking for agents…" : "Choose an agent"}</span>}<Icon name="chevron-down" size={13} weight={1.8} /></button>;
}
const checkName = (c: Check, vm: boolean) => c.cmd ? `${c.cmd} ${c.runIn === "vm" ? `in a ${vm ? "VM" : "container"}` : "here"}` : "No tests";
function CheckForm({ value, onPick }: { value: Check; onPick: (c: Check) => void }) {
  const vm = use((s) => s.machine?.vm);
  const [c, setC] = useState(value);
  return <form className="form" onSubmit={(e) => { e.preventDefault(); onPick({ ...c, cmd: c.cmd.trim() }); }}>
    <label><span>Run after every change</span><input data-first className="fld m" spellCheck={false} placeholder="npm test" value={c.cmd} onChange={(e) => setC({ ...c, cmd: e.target.value })} /></label>
    <p className="small t3">If it fails, the agent gets the output and tries again. Leave it empty to skip.</p>
    <div className="line"><span className="grow">Where</span><Segs label="Where tests run" value={c.runIn} options={[["vm", vm?.isVm === false && vm.ready ? "Container" : "Linux VM", !vm?.ready], ["host", "Here"]]} onPick={(runIn) => setC({ ...c, runIn })} /></div>
    {vm && !vm.ready && <p className="small t3">{vm.reason}</p>}
    <div className="line"><span className="grow">Tries</span><Segs label="Tries" value={c.tries} options={[1, 2, 3, 5].map((n) => [n, String(n)])} onPick={(tries) => setC({ ...c, tries })} /></div>
    <button type="submit" className="b solid" style={{ alignSelf: "flex-end" }}>Done</button>
  </form>;
}

const cache = new Map<string, Promise<string[]>>();
const filesOf = (project: string) => { let f = cache.get(project); if (!f) { f = call<string[]>("files", { project }).catch(() => []); cache.set(project, f); setTimeout(() => cache.delete(project), 20_000); } return f; };
/** Matches in the file name count for more than matches in its folders. */
function rank(files: string[], q: string) {
  const s = q.toLowerCase();
  return files.map((f) => { const l = f.toLowerCase(), i = l.lastIndexOf("/") + 1, name = l.indexOf(s, i); return { f, n: name === i ? 0 : name > 0 ? 1 : l.includes(s) ? 2 : 9 }; }).filter((x) => x.n < 9).sort((a, b) => a.n - b.n || a.f.length - b.f.length).slice(0, 8).map((x) => x.f);
}

/** Where messages are written, and who gets them. */
export function Box({ id, project, placeholder, rows, team, onTeam, access, onAccess, check, onCheck, running = false, onStop, onSend, above, below = false }: {
  id: string; project: string | null; placeholder: string; rows: number; team: Member[]; onTeam: (t: Member[]) => void; access: Access; onAccess: (a: Access) => void; check: Check; onCheck: (c: Check) => void;
  running?: boolean; onStop?: () => void; onSend: (text: string) => Promise<boolean>; above?: ReactNode; /** Whether there is more room under the box than over it. */ below?: boolean;
}) {
  const [text, setText] = useState(() => drafts.read(id));
  const [at, setAt] = useState<number | "team" | null>(null);
  const [tag, setTag] = useState<{ from: number; q: string } | null>(null);
  const [files, setFiles] = useState<string[]>([]);
  const [i, setI] = useState(0);
  const [sending, setSending] = useState(false);
  const vm = use((s) => s.machine?.vm.isVm) ?? true;
  const area = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    setText(drafts.read(id)); setAt(null); area.current?.focus();
    const back = (e: Event) => { if ((e as CustomEvent).detail === id) { setText(drafts.read(id)); area.current?.focus(); } };
    addEventListener("orson-draft", back);
    return () => removeEventListener("orson-draft", back);
  }, [id]);
  useLayoutEffect(() => { const b = area.current; if (b) { b.style.height = "0"; b.style.height = `${Math.max(rows * 22 + 13, Math.min(b.scrollHeight, innerHeight * 0.4))}px`; } }, [text, rows]);
  const found = useMemo(() => tag ? rank(files, tag.q) : [], [files, tag]);
  const type = (v: string, caret: number) => {
    setText(v); drafts.write(id, v);
    const m = v.slice(0, caret).match(/(^|\s)@([^\s@]*)$/);
    setTag(m ? { from: caret - m[2]!.length - 1, q: m[2]! } : null); setI(0);
    if (m && project) void filesOf(project).then(setFiles);
  };
  const insert = (f: string) => {
    const b = area.current!, v = `${text.slice(0, tag!.from)}@${f} ${text.slice(b.selectionStart)}`, caret = tag!.from + f.length + 2;
    setText(v); drafts.write(id, v); setTag(null);
    requestAnimationFrame(() => { b.focus(); b.setSelectionRange(caret, caret); });
  };
  const typed = !!text.trim(), ready = typed && !sending && !!project && team.length > 0;
  const send = async () => {
    if (!ready) return;
    setSending(true); setAt(null);
    if (await onSend(text.trim())) { setText(""); drafts.write(id, ""); }
    setSending(false);
    area.current?.focus();
  };
  const keys = (e: React.KeyboardEvent) => {
    if (e.nativeEvent.isComposing) return;
    if (tag && found.length) {
      if (e.key === "ArrowDown" || e.key === "ArrowUp") { e.preventDefault(); return setI((i + (e.key === "ArrowDown" ? 1 : -1) + found.length) % found.length); }
      if (e.key === "Enter" || e.key === "Tab") { e.preventDefault(); return insert(found[i]!); }
      if (e.key === "Escape") { e.stopPropagation(); return setTag(null); }
    }
    if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); void send(); }
  };
  const flip = (n: number) => setAt(at === n ? null : n);
  const shut = () => { setAt(null); area.current?.focus(); }, look = `pick in ${below ? "lower" : ""}`, crew = team.length > 1;
  const picker = at === "team" && crew ? <Members team={team} onPick={setAt} onClose={shut} className={look} />
    : typeof at === "number" && <Picker key={at} team={team} at={at} project={project} onTeam={onTeam} onClose={shut} onBack={crew ? () => setAt("team") : undefined} className={look} />;
  const stop = running && !typed;
  return <>
    <div className="box">
      {picker}
      {tag && found.length > 0 && <ul className="pick files in" role="listbox" aria-label="Files" style={{ padding: 5 }}>{found.map((f, n) => <li key={f} className="row" role="option" aria-selected={n === i} onPointerDown={(e) => { e.preventDefault(); insert(f); }}><Icon name="file-text" size={14} /><span className="cut" style={{ color: "var(--t1)" }}>{f.slice(f.lastIndexOf("/") + 1)}</span><span className="cut grow t3">{f.slice(0, f.lastIndexOf("/"))}</span></li>)}</ul>}
      {above}
      <textarea ref={area} rows={rows} aria-label="Message" placeholder={placeholder} value={text} onChange={(e) => type(e.target.value, e.target.selectionStart)} onKeyDown={keys} onBlur={() => setTag(null)} />
      <div className="tools">
        {crew ? <button type="button" data-chip className="b chip" aria-expanded={at !== null} aria-label={`Team of ${team.length}`} title="Change who works on this" onClick={() => setAt(at === null ? "team" : null)}><span className="crew">{team.slice(0, 4).map((m, n) => <Face key={n} agent={m.agent} />)}</span><span>Team of {team.length}</span><Icon name="chevron-down" size={13} weight={1.8} /></button>
          : <><Chip m={team[0]} on={at === 0} onClick={() => flip(0)} />{team.length > 0 && team[0]!.agent !== AUTO.agent && <Tap data-chip icon="users" size={15} label="Add another agent to work together" aria-pressed={at === 1} onClick={() => flip(1)} />}</>}
        <Menu up label="What the agent may do" className={`b ${access === "full" ? "risky" : ""}`} button={<><Icon name="shield" size={14} /><span className="cut word">{ACCESS[access][0]}</span></>}>
          {(close) => <div role="radiogroup" aria-label="What the agent may do" style={{ width: 310 }}>{(Object.keys(ACCESS) as Access[]).map((a) => <Option key={a} on={a === access} title={ACCESS[a][0]} onClick={() => { onAccess(a); close(); }}>{ACCESS[a][1]}</Option>)}</div>}
        </Menu>
        <Menu up label="Has to pass before a turn counts as done" button={<><Icon name="flask-conical" size={14} /><span className="cut word" style={{ maxWidth: 200 }}>{checkName(check, vm)}</span></>}>{(close) => <CheckForm value={check} onPick={(c) => { onCheck(c); close(); }} />}</Menu>
        <span className="grow" />
        <button type="button" className="go" disabled={!stop && !ready} aria-label={stop ? "Stop" : running ? "Queue message" : "Send"} title={stop ? "Stop (esc)" : running ? "Queue message" : "Send"} onClick={() => stop ? onStop?.() : void send()}>{stop ? <i /> : <Icon name="arrow-up" weight={2.2} />}</button>
      </div>
    </div>
  </>;
}
/** The project a new thread goes in. */
export function ProjectMenu({ id, onOpen }: { id: string; onOpen: () => void }) {
  const projects = use((s) => s.projects);
  return <Menu label="Choose a project" button={<>{projects[id]?.name}<Icon name="chevron-down" weight={1.8} className="ico" /></>}>
    {(close) => <>{Object.values(projects).map((p) => <Row key={p.id} icon="folder" on={p.id === id} onClick={() => { chooseProject(p.id); close(); }}>{p.name}</Row>)}<hr /><Row icon="folder-open" onClick={() => { close(); onOpen(); }}>Open a project</Row></>}
  </Menu>;
}
export const saveCheck = (thread: string, check: Check) => attempt(() => call("setCheck", { thread, check }));
export const showSearch = () => set({ over: { kind: "search" } });
