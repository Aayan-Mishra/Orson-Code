import hljs from "highlight.js/lib/common";
import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import Markdown, { type Components } from "react-markdown";
import gfm from "remark-gfm";
import { call, openUrl } from "./api.ts";
import { Beside } from "./Beside.tsx";
import { Button, Face, Icon, Logo, Menu, NEED, Ring, Row, Stat, Tap, Turner, clock, count, modelName, plural, span, useSlide, useTick } from "./bits.tsx";
import { Box, saveCheck } from "./Box.tsx";
import { Knew, Learned } from "./Memory.tsx";
import { attempt, AUTO, busy, drafts, fixIt, go, keep, lastTurn, loadEvents, loadStandings, openLink, say, set, saved, setPanel, stop, use, widen } from "./store.ts";
import type { Access, Checkout, Event, Member, Part, Segment, Standing, Thread, Turn } from "./types.ts";

// ---- Text

function Code({ text, lang }: { text: string; lang?: string }) {
  const [copied, setCopied] = useState(false);
  // The highlighter escapes the code itself, so its output is safe to use as HTML.
  const html = useMemo(() => lang && hljs.getLanguage(lang) ? hljs.highlight(text, { language: lang }).value : null, [text, lang]);
  return <div className="code"><pre>{html === null ? text : <span dangerouslySetInnerHTML={{ __html: html }} />}</pre>
    <Tap icon={copied ? "check" : "copy"} size={14} label="Copy" onClick={() => { void navigator.clipboard.writeText(text); setCopied(true); setTimeout(() => setCopied(false), 1500); }} /></div>;
}
const PARTS: Components = {
  pre: ({ children }) => <>{children}</>,
  code: ({ className, children }) => {
    const text = String(children ?? ""), lang = /language-(\S+)/.exec(className ?? "")?.[1];
    return lang || text.endsWith("\n") ? <Code text={text.replace(/\n$/, "")} lang={lang} /> : <code>{children}</code>;
  },
  // Agents link to files too, but by where those are in their own copy.
  a: ({ href, children }) => !/^https?:/.test(href ?? "") ? <code>{children}</code> : <a href={href} title={href} onClick={(e) => { e.preventDefault(); openLink(href!, e); }}>{children}</a>,
  // Loading a picture an agent chose could send information to whoever hosts it.
  img: ({ alt, src }) => <span className="t3">[Picture: {alt || String(src)}]</span>,
  table: ({ children }) => <div className="wide-table"><table>{children}</table></div>,
};
const Prose = memo(({ text }: { text: string }) => <div className="prose"><Markdown remarkPlugins={[gfm]} components={PARTS}>{text}</Markdown></div>);

// ---- What an agent did, step by step

const LOOKS: [RegExp, string][] = [[/^(edit|write|create|update|patch|apply|delete|move|add|str_?replace|multi)/i, "pencil"], [/^(read|open|view|cat|list|ls)/i, "file-text"], [/^(search|grep|glob|find|web|fetch)/i, "search"], [/^(bash|shell|run|exec|command|terminal|local_shell)/i, "terminal"]];
const looks = (e: Event) => e.kind === "vm" ? "box" : e.kind === "app" ? "mouse-pointer-2" : e.kind === "check" ? "flask-conical" : e.kind === "retry" ? "rotate-cw" : LOOKS.find(([r]) => r.test(e.title ?? ""))?.[1] ?? "chevron-right";
function Step({ e, from }: { e: Event; from: number }) {
  const [open, setOpen] = useState(false);
  if (e.kind === "text") return <li className="words">{e.body}</li>;
  const [what, ...rest] = (e.title ?? e.body).split(" · "), bad = e.ok === false && e.kind !== "vm";
  const line = <><Icon name={looks(e)} size={14} /><span className="cut grow">
    {e.kind === "check" ? <>{e.ok ? "Passed" : "Failed"} <span className="m">{e.title}</span></> : e.kind === "vm" ? <>In a VM <span className="m t3">{e.title}</span></> : e.kind === "retry" ? e.body : <>{what} <span className="m t3">{rest.join(" · ")}</span></>}</span><span className="n small t3">{clock(e.at - from)}</span></>;
  const tone = e.kind === "check" ? e.ok ? "ok" : "no" : bad ? "no" : "";
  return <li>{e.body && e.kind !== "retry" ? <button type="button" className={tone} aria-expanded={open} onClick={() => setOpen(!open)}>{line}</button> : <div className={tone}>{line}</div>}{open && <pre className="out in">{e.body}</pre>}</li>;
}
const Log = ({ list, from }: { list: Event[]; from: number }) => <ol className="log in">{list.map((e) => <Step key={e.id} e={e} from={from} />)}</ol>;
const NTH = ["", "first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth", "tenth"];
const TIMES = ["", "one try", "two tries", "three tries", "four tries", "five tries"];

/** How long each stretch took, and which test runs passed. */
function Bars({ list, now, label }: { list: Segment[]; now: number; label: string }) {
  return <div className="bars" role="img" aria-label={label}>{list.filter((g) => g.phase !== "setup").map((g, i) => <span key={i} className={g.phase === "check" ? g.ok ? "ok" : g.ok === false ? "no" : "" : ""} style={{ flexGrow: Math.max(1, ((g.end ?? now) - g.start) / 1000) }} />)}</div>;
}
const story = (list: Segment[]) => list.map((g) => g.phase === "check" ? g.ok ? "tests passed" : g.ok === false ? "tests failed" : "testing" : `${g.phase === "setup" ? "set up" : g.phase === "plan" ? "planned" : "worked"} ${span((g.end ?? Date.now()) - g.start)}`).join(", ");

function How({ turn, steps, cmd }: { turn: Turn; steps: Event[]; cmd: string }) {
  const [open, setOpen] = useState(false);
  const time = span((turn.endedAt ?? Date.now()) - turn.startedAt), ran = turn.segments.some((g) => g.phase === "check");
  const how = turn.outcome === "stopped" ? "and was stopped" : turn.passed ? <>and passed <code>{cmd}</code>{turn.attempts > 1 && ` on the ${NTH[turn.attempts] ?? `${turn.attempts}th`} try`}</> : turn.passed === false ? <>but <code>{cmd}</code> still fails after {TIMES[turn.attempts] ?? `${turn.attempts} tries`}</> : null;
  return <section className="how" aria-label="How this turn went">
    <button type="button" aria-expanded={open} onClick={() => setOpen(!open)}><span className="n" style={{ whiteSpace: "nowrap" }}>Worked for {time}</span>{how && <span className="cut t3">{how}</span>}<Turner open={open} /></button>
    {open && <div className="card in">{(ran || turn.segments.length > 1) && <Bars list={turn.segments} now={turn.endedAt ?? Date.now()} label={story(turn.segments)} />}
      {steps.length ? <Log list={steps} from={turn.startedAt} /> : <p className="t3">{turn.agentName} answered without using any tools.</p>}</div>}
  </section>;
}
function Doing({ t, turn, steps }: { t: Thread; turn: Turn; steps: Event[] }) {
  const [open, setOpen] = useState(false);
  useTick(true);
  const vm = use((s) => s.machine?.vm.isVm) ?? true, last = steps.findLast((e) => e.kind === "tool" || e.kind === "vm");
  const doing = { queued: "Waiting for a free slot", setup: "Making a copy of the project", planning: `${turn.agentName} is splitting up the work`, team: "Working together", checking: `Running ${t.check.cmd}${t.check.runIn === "vm" ? ` in a Linux ${vm ? "VM" : "container"}` : ""}`, working: turn.attempts > 1 ? "Fixing what failed" : "Working", idle: "" }[t.status];
  return <div className="how"><button type="button" aria-expanded={open} onClick={() => setOpen(!open)}><span className="wave cut" role="status">{doing}</span><span className="n t3">{span(Date.now() - turn.startedAt)}</span>{t.status === "working" && last && !open && <span className="cut small t3" style={{ paddingLeft: 4, flexShrink: 1000 }}>{last.title}</span>}{steps.length > 0 && <Turner open={open} />}</button>
    {open && steps.length > 0 && <div className="card in"><Log list={steps} from={turn.startedAt} /></div>}</div>;
}

// ---- A team

const partWord = (p: Part, t: Thread | undefined): [string, boolean] => p.state === "waiting" ? ["Waiting", false] : p.state === "joined" ? ["Done", false] : p.state === "stopped" ? ["Stopped", false] : p.state === "failed" ? ["Couldn’t finish", false]
  : p.clashing.length ? ["Solving a clash", true] : t?.status === "checking" ? ["Testing", true] : t?.status === "queued" ? ["Waiting for a slot", false] : ["Working", true];
const NONE: Event[] = [];
function PartLog({ t, segments, now }: { t: Thread; segments: Segment[]; now: number }) {
  const events = use((s) => s.events[t.id]) ?? NONE, live = use((s) => s.live[t.id]);
  useEffect(() => { void loadEvents(t.id); }, [t.id]);
  const list = events.filter((e) => e.kind !== "user" && e.kind !== "known").slice(-40);
  return <div className="open in"><Bars list={segments} now={now} label={story(segments)} />{list.length ? <Log list={list} from={t.turns[0]?.startedAt ?? t.createdAt} /> : <p className="t3">Nothing yet.</p>}{live && <p className="t2 cut">{live.trim().split("\n").at(-1)}</p>}</div>;
}
function Parts({ turn }: { turn: Turn }) {
  const threads = use((s) => s.threads), part = use((s) => s.panel.part), agents = use((s) => s.machine?.agents);
  useTick(!turn.endedAt);
  const now = turn.endedAt ?? Date.now();
  const rows = turn.parts.map((p) => {
    const t = threads[p.id], segments = t?.turns.flatMap((x) => x.segments) ?? [], first = segments[0]?.start ?? null, end = segments.at(-1)?.end ?? now;
    return { p, t, segments, first, end };
  });
  return <section className="parts card" aria-label="Who is doing what">{rows.map(({ p, t, segments, first, end }) => {
    const [word, live] = partWord(p, t), on = part === p.id;
    return <div key={p.id}><button type="button" className={`row ${on ? "on" : ""}`} aria-pressed={on} onClick={() => setPanel(on ? { part: null } : { part: p.id, tab: "changes" })}>
      <Face big agent={t?.agent} /><span className="job"><b className="cut">{p.job}</b><span className={`cut small ${p.error ? "no" : "t3"}`} title={p.error ?? undefined}>{p.error ?? (t && <>{t.agentName}, {modelName(agents, t.agent, t.model)}</>)}</span></span>
      <span className="state"><span className={p.state === "failed" ? "no" : live ? "" : "t3"}>{word}</span>{first !== null && <span className="n t3">{span(end - first)}</span>}
        {live ? <Ring /> : <Icon name={p.state === "joined" ? "check" : p.state === "failed" ? "circle-x" : p.state === "stopped" ? "square" : "clock"} size={14} weight={p.state === "joined" ? 2.2 : 1.8} className={p.state === "joined" ? "ok" : p.state === "failed" ? "no" : "t3"} />}</span>
    </button>{on && t && <PartLog t={t} segments={segments} now={now} />}</div>;
  })}</section>;
}

// ---- A message and what came of it

const SOME = 5;
/** What a message changed. Each file opens next to the thread. */
function After({ t, turn, last }: { t: Thread; turn: Turn; last: boolean }) {
  const show = (file: string | null) => setPanel({ open: true, tab: "changes", turn: turn.n, part: null, file });
  const undo = turn.before && !busy(t) && <Button icon="undo-2" title="Put the files back to how they were before this message" onClick={() => void attempt(() => call("undo", { thread: t.id, turn: turn.n }))}>{last ? "Undo" : "Undo to here"}</Button>;
  if (!turn.files.length) return <div className="line small t3">No files changed<span className="grow" />{undo}</div>;
  const some = turn.files.length > SOME + 1 ? turn.files.slice(0, SOME) : turn.files;
  return <section className="after card" aria-label="What changed">
    <header><span className="w5">{plural(turn.files.length, "file")} changed</span><Stat files={turn.files} />{last && t.flags.length > 0 && <span className="cut live" title={t.flags.join("\n")}>{t.flags.join(", ")}</span>}<span className="grow" />{undo}<Button kind="solid" onClick={() => show(null)}>Review</Button></header>
    <ul>{some.map((f) => { const cut = f.path.lastIndexOf("/") + 1; return <li key={f.path}><button type="button" title={f.path} onClick={() => show(f.path)}><span className="cut grow">{f.path.slice(cut)}<span className="t3" style={{ paddingLeft: 8 }}>{f.path.slice(0, cut).replace(/\/$/, "")}</span></span><Stat files={[f]} /></button></li>; })}
      {some.length < turn.files.length && <li><button type="button" className="t3" onClick={() => show(null)}>{turn.files.length - some.length} more</button></li>}</ul>
  </section>;
}

/** How many tests failed, in the words of the usual test runners. */
export function tally(text: string): [number, number] | null {
  const n = (r: RegExp) => { const m = [...text.matchAll(r)].at(-1); return m ? Number(m[1]) : null; };
  const failed = n(/^(?:#|ℹ) fail (\d+)/gm) ?? n(/(\d+) failed/g), total = n(/^(?:#|ℹ) tests (\d+)/gm) ?? n(/(\d+) total/g) ?? (failed === null ? null : failed + (n(/(\d+) passed/g) ?? 0));
  return failed && total ? [failed, total] : null;
}
/** Test runners say what passed first. Skip to what didn't. */
const gist = (text: string) => { const at = text.search(/^(?:✖ failing tests:|failures:|=+ FAILURES|\s*● |.*⎯ Failed Tests)/m); return (at > 0 ? text.slice(at) : text).trim(); };
function Failed({ e }: { e: Event }) {
  const [open, setOpen] = useState(true);
  const n = tally(e.body);
  return <section aria-label="What failed"><button type="button" className="fold" aria-expanded={open} onClick={() => setOpen(!open)}><Icon name="circle-x" size={14} weight={1.8} className="no" />{n ? `${n[0]} of ${n[1]} tests fail` : <span><code>{e.title}</code> fails</span>}<Turner open={open} /></button>
    {open && <pre className="out in">{gist(e.body) || "It didn’t print anything."}</pre>}</section>;
}
function Oops({ text, agent, last }: { text: string; agent: string; last: boolean }) {
  const a = use((s) => s.machine?.agents.find((x) => x.id === agent));
  return <div className="oops"><Icon name="circle-x" size={15} weight={1.8} className="no" /><div className="grow"><pre>{text}</pre>{last && a && !a.ready && a.fix && <Button kind="solid" onClick={() => void fixIt(a.id, a.fix!)}>{a.fix.command ? `${NEED[a.fix.need][0]}${a.fix.need === "signIn" ? " to" : ""} ${a.name}` : "See how to fix it"}</Button>}</div></div>;
}
const By = ({ agent, name, children }: { agent: string; name: string; children?: ReactNode }) => <div className="by"><Face agent={agent} /><span className="w5">{name}</span>{children && <span className="t3 cut">{children}</span>}</div>;

const TurnView = memo(({ t, turn, before, events, live, last, onHand }: { t: Thread; turn: Turn; before: Turn | undefined; events: Event[]; live: string; last: boolean; onHand: (m: Member, text: string) => void }) => {
  const threads = use((s) => s.threads), ideas = use((s) => s.ideas), [peek, setPeek] = useState(false);
  const running = !turn.endedAt, isTeam = turn.parts.length > 0;
  const knew = events.find((e) => e.kind === "known"), learned = ideas.filter((i) => i.thread === t.id && i.turn === turn.n).sort((a, b) => a.at - b.at);
  const { steps, words, failed } = useMemo(() => {
    const list = events.filter((e) => e.kind !== "user" && e.kind !== "known");
    // What it said last is the answer. What it said on the way belongs to the steps.
    const end = list.findLastIndex((e) => e.kind === "text");
    let from = end;
    while (from > 0 && list[from - 1]!.kind === "text") from--;
    // While it's working, that's everything since the tests last sent it back.
    const again = running ? list.findLastIndex((e) => e.kind === "retry") + 1 : from;
    const answer = new Set(running ? list.slice(again) : end < 0 ? [] : list.slice(from, end + 1));
    const side = (e: Event) => e.kind === "note" || e.kind === "peer" || e.kind === "error" || e.kind === "join";
    return {
      steps: list.filter((e) => !side(e) && !(e.kind === "text" && (isTeam || answer.has(e)))),
      words: list.filter((e) => side(e) || (e.kind === "text" && (isTeam || answer.has(e)))),
      failed: !running && turn.passed === false ? list.findLast((e) => e.kind === "check" && e.ok === false) : undefined,
    };
  }, [events, running, isTeam, turn.passed]);
  const began = turn.segments.find((g) => g.phase === "team")?.start ?? Infinity;
  const idOf = (name: string) => [...turn.parts.map((p) => threads[p.id]), turn].find((x) => x?.agentName === name)?.agent ?? "";
  const one = (e: Event) => {
    switch (e.kind) {
      case "text": return <Prose key={e.id} text={e.body} />;
      case "error": return <Oops key={e.id} text={e.body} agent={turn.agent} last={last} />;
      case "peer": { const [a = "", b] = (e.title ?? "").split(" to "); return <div key={e.id} style={{ display: "contents" }}><By agent={idOf(a)} name={a}>to {b}</By><Prose text={e.body} /></div>; }
      case "join": return <p key={e.id} className="small t3 line"><Icon name={e.ok ? "git-merge" : "triangle-alert"} size={13} className={e.ok ? "" : "live"} /><span className="cut">{e.ok ? `${e.title} is in` : `${e.title} clashes with a teammate’s work in ${e.body.replaceAll("\n", ", ")}`}</span></p>;
      default: return <p key={e.id} className={`small sel ${e.ok === false ? "live" : "t3"}`} style={{ whiteSpace: "pre-wrap", overflowWrap: "anywhere" }}>{e.title ? `${e.title}: ` : ""}{e.body}</p>;
    }
  };
  const agents = use((s) => s.machine?.agents), swapped = before && before.agent !== turn.agent;
  const chose = turn.auto && !(turn.auto.why === "carries on" && before?.agent === turn.agent) ? `Auto: ${turn.auto.why}` : null;
  const head = turn.auto ? chose : turn.agent === AUTO.agent ? running ? "is choosing an agent" : null : swapped ? `took over from ${before.agentName}` : isTeam || t.status === "planning" && last ? "leads this one" : before?.model === turn.model ? null : turn.model === "default" ? null : modelName(agents, turn.agent, turn.model);
  const body = <>
    <By agent={turn.agent} name={turn.agentName}>{head}</By>
    {knew && <Knew e={knew} />}
    {!running && !(turn.outcome === "error" && !steps.length) && <How turn={turn} steps={steps} cmd={t.check.cmd} />}
    {words.filter((e) => e.at <= began || !isTeam).map(one)}
    {isTeam && <Parts turn={turn} />}
    {isTeam && words.filter((e) => e.at > began).map(one)}
    {live && <Prose text={live} />}
    {running && <Doing t={t} turn={turn} steps={steps} />}
    {turn.outcome === "stopped" && turn.error && <p className="small t3">{turn.error}</p>}
    {failed && <Failed e={failed} />}
    {!running && !turn.undone && (turn.files.length > 0 || turn.before) && <After t={t} turn={turn} last={last} />}
    {!running && learned.map((i) => <Learned key={i.id} i={i} />)}
    {last && !busy(t) && turn.passed === false && <Hand t={t} turn={turn} onHand={onHand} />}
  </>;
  return <article className="turn">
    <div className="said sel">{turn.prompt}</div>
    {turn.undone ? <><button type="button" className="fold t3" aria-expanded={peek} onClick={() => setPeek(!peek)}><Icon name="undo-2" size={14} />Undone. The files went back to before this message.<Turner open={peek} /></button>{peek && <div className="turn undone">{body}</div>}</> : body}
  </article>;
});
const EMPTY: Standing[] = [];
/** When tests keep failing, someone else might see why. */
function Hand({ t, turn, onHand }: { t: Thread; turn: Turn; onHand: (m: Member, text: string) => void }) {
  const agents = use((s) => s.machine?.agents), rows = use((s) => s.standings[t.projectId]) ?? EMPTY;
  const others = agents?.filter((a) => a.ready && a.id !== turn.agent) ?? [];
  const rate = (r: Standing) => r.firstTry / r.checked;
  const mine = rows.find((r) => r.agent === turn.agent && r.model === turn.model);
  const best = rows.filter((r) => r.checked > 1 && r.firstTry && others.some((a) => a.id === r.agent) && (!mine || rate(r) > rate(mine))).sort((a, b) => rate(b) - rate(a) || b.checked - a.checked)[0];
  const next = best ? others.find((a) => a.id === best.agent) : others[0];
  if (!next) return null;
  const to = { agent: next.id, model: best?.model ?? next.models[0] ?? "default" };
  return <div className="hand card"><span>{best ? `${next.name} passes first try more often in this project.` : `${next.name} can pick up where ${turn.agentName} left off.`}</span>
    <button type="button" className="b solid" onClick={() => onHand(to, `${t.check.cmd} still fails after ${turn.agentName}’s work. Find out why and fix it.${t.flags.some((f) => /test/i.test(f)) ? " Check whether the edited tests were right to change." : ""}`)}><Logo agent={next.id} size={14} />Hand it to {next.name}</button></div>;
}

// ---- The thread

export const threadItems = (t: Thread, close: () => void) => <>
  <Row icon="pencil" onClick={() => { close(); set({ over: { kind: "rename", id: t.id } }); }}>Rename</Row>
  <Row icon="archive" disabled={busy(t)} onClick={() => { close(); void attempt(async () => { await call("archive", { thread: t.id, archived: !t.archived }); if (!t.archived) { go({ kind: "new" }); say("Archived. Search still finds it."); } }); }}>{t.archived ? "Bring back" : "Archive"}</Row>
  <Row icon="trash-2" onClick={() => { close(); set({ over: { kind: "sure", title: "Delete this thread?", yes: "Delete", text: `“${t.title}” and its copy of the project will be gone for good.${t.files.length && t.applied !== t.commit && t.branched !== t.commit ? " It has changes you haven’t applied or committed." : ""} Your folder and branches stay as they are.`, run: () => call("delete", { thread: t.id }) } }); }}>Delete</Row>
</>;

function Ship({ t, remote }: { t: Thread; remote: boolean }) {
  if (!t.files.length || !t.commit) return null;
  const here = t.place === "here", applied = t.applied === t.commit, off = busy(t);
  const apply = () => void attempt(async () => { await call("apply", { thread: t.id }); say("The changes are in your folder, staged for a commit."); });
  const commit = (push: boolean) => set({ over: { kind: "commit", id: t.id, push } });
  const pushed = t.pushed && t.branched === t.commit;
  const first = t.prUrl ? { icon: "git-pull-request", name: pushed ? "Open PR" : "Update PR", run: () => pushed ? void openUrl(t.prUrl!) : commit(true) } : remote ? { icon: "git-pull-request", name: "Create PR", run: () => set({ over: { kind: "ship", id: t.id } }) }
    : here ? { icon: "git-commit-horizontal", name: "Commit", run: () => commit(false) } : { icon: applied ? "check" : "folder-down", name: applied ? "Applied" : "Apply", run: apply };
  return <div className="duo"><Button kind="solid" icon={first.icon} disabled={off || first.name === "Applied"} onClick={first.run}>{first.name}</Button>
    <Menu right className="b solid i" label="More ways to use these changes" button={<Icon name="chevron-down" size={14} />}>{(close) => <>
      {!here && <Row icon="folder-down" disabled={off || applied} onClick={() => { close(); apply(); }}>{applied ? "Applied to my folder" : "Apply to my folder"}</Row>}
      <Row icon="git-commit-horizontal" disabled={off || t.branched === t.commit} onClick={() => { close(); commit(false); }}>{here ? "Commit" : t.branch ? `Commit to ${t.branch}` : "Commit to a branch"}</Row>
      {remote && <Row icon="arrow-up" disabled={off || pushed} onClick={() => { close(); if (t.branched === t.commit) void attempt(async () => { await call("push", { thread: t.id }); say(`Pushed ${t.branch}.`); }); else commit(true); }}>Push the branch</Row>}
      {t.prUrl && <Row icon="external-link" onClick={() => { close(); void openUrl(t.prUrl!); }}>Open the pull request</Row>}
    </>}</Menu></div>;
}

/** Drag it to give the thread or what's next to it more room. Twice puts it back. */
function Split() {
  const drag = (e: React.PointerEvent<HTMLDivElement>) => {
    const el = e.currentTarget, room = el.closest(".sheet")!.getBoundingClientRect(), to = (m: PointerEvent, last: boolean) => widen((room.right - m.clientX) / room.width * 100, last);
    el.setPointerCapture(e.pointerId); el.classList.add("now"); document.documentElement.toggleAttribute("data-drag", true);
    el.onpointermove = (m) => void to(m, false);
    el.onpointerup = el.onpointercancel = () => { el.onpointermove = el.onpointerup = el.onpointercancel = null; el.classList.remove("now"); document.documentElement.removeAttribute("data-drag"); widen(parseFloat(document.documentElement.style.getPropertyValue("--beside"))); };
  };
  return <div className="split" role="separator" aria-orientation="vertical" aria-label="Room for changes, terminal and browser" tabIndex={0} onMouseDown={(e) => e.preventDefault() /* Or it selects the text it passes. */} onPointerDown={drag} onDoubleClick={() => widen(44)}
    onKeyDown={(e) => { const by = { ArrowLeft: 3, ArrowRight: -3 }[e.key]; if (by) { e.preventDefault(); widen(saved("beside", 44) + by); } }} />;
}
export function ThreadView({ t }: { t: Thread }) {
  const project = use((s) => s.projects[t.projectId]), panel = use((s) => s.panel), threads = use((s) => s.threads);
  const events = use((s) => s.events[t.id]) ?? NONE, live = use((s) => s.live[t.id]) ?? "";
  const [team, setTeam] = useState<Member[]>(t.auto ? [AUTO] : [{ agent: t.agent, model: t.model }, ...t.team]);
  const [access, setAccess] = useState<Access>(t.access);
  const [remote, setRemote] = useState(false);
  const scroller = useRef<HTMLDivElement>(null), [stuck, setStuck] = useState(true);
  const byTurn = useMemo(() => { const m = new Map<number, Event[]>(); for (const e of events) { const l = m.get(e.turn); if (l) l.push(e); else m.set(e.turn, [e]); } return m; }, [events]);
  useEffect(() => { void call<Checkout>("checkout", { project: t.projectId }).then((c) => setRemote(c.remote), () => {}); void loadStandings(t.projectId); }, [t.projectId]);
  // Follow along, unless the reader has scrolled up.
  useLayoutEffect(() => { if (stuck && scroller.current) scroller.current.scrollTop = scroller.current.scrollHeight; }, [events, live, t, stuck, panel.open]);
  // Lines break elsewhere while the sidebar or the panel moves.
  useLayoutEffect(() => { const el = scroller.current; if (!stuck || !el) return; const o = new ResizeObserver(() => { el.scrollTop = el.scrollHeight; }); o.observe(el.firstElementChild!); return () => o.disconnect(); }, [stuck]);
  const running = busy(t), last = lastTurn(t), beside = useSlide(panel.open);
  const send = async (text: string) => {
    const [lead, ...rest] = team;
    if (!lead) return false;
    setStuck(true);
    const ok = await attempt(async () => { await call("send", { thread: t.id, message: { text, agent: lead.agent, model: lead.model, access, team: rest } }); return true; });
    if (ok) keep("team", team);
    return !!ok;
  };
  const parts = [...new Set(t.turns.flatMap((x) => x.parts.map((p) => p.id)))], tokens = [t, ...parts.flatMap((id) => threads[id] ?? [])].flatMap((x) => x.turns).reduce((n, x) => n + x.tokens, 0);
  const where = t.place === "here" ? `Works in your folder, on ${t.baseBranch}` : t.branch ?? (last?.parts.length && running ? "Finished parts join this thread’s copy" : `In its own copy, from ${t.baseBranch}`);
  return <>
    <main className="main">
      <header className="bar" data-tauri-drag-region>
        <h1 data-tauri-drag-region>{project && <button type="button" className="crumb cut wide" onClick={() => go({ kind: "project", id: project.id })}>{project.name}</button>}<i className="wide">/</i><Menu label="Rename, archive or delete" button={<><span className="cut">{t.title}</span><Icon name="chevron-down" size={13} className="ico" /></>}>{(close) => threadItems(t, close)}</Menu></h1>
        <Ship t={t} remote={remote} />
        <Tap icon="panel-right" label="Show or hide changes" aria-pressed={panel.open} onClick={() => setPanel({ open: !panel.open })} />
      </header>
      <div className="talk" ref={scroller} onScroll={(e) => { const b = e.currentTarget; setStuck(b.scrollHeight - b.scrollTop - b.clientHeight < 60); }}><div>
        {t.turns.map((x, i) => <TurnView key={x.n} t={t} turn={x} before={t.turns.slice(0, i).findLast((y) => !y.undone)} events={byTurn.get(x.n) ?? NONE} live={x.endedAt ? "" : live} last={x === last} onHand={(m, text) => { setTeam([m]); drafts.put(t.id, text); }} />)}
      </div></div>
      <div className="foot"><div><div className="tray">
        {!stuck && <button type="button" className="jump" aria-label="Jump to the latest" title="Jump to the latest" onClick={() => setStuck(true)}><Icon name="chevron-down" /></button>}
        <Box id={t.id} project={t.projectId} rows={2} placeholder={running ? "Queue a follow-up" : "Reply"} team={team} onTeam={setTeam} access={access} onAccess={setAccess} check={t.check} onCheck={(c) => void saveCheck(t.id, c)} running={running} onStop={() => void stop(t)} onSend={send}
          above={t.queue.map((m, i) => <div className="next" key={i}><span className="t3">Next</span><span className="cut grow">{m.text}</span><Tap icon="x" size={14} label="Remove from queue" onClick={() => void attempt(() => call("unqueue", { thread: t.id, index: i, text: m.text }))} /></div>)} />
        <div className="under"><Icon name={last?.parts.length ? "git-merge" : "git-branch"} size={13} /><span className="cut grow">{where}</span>{tokens > 0 && <span className="n wide">{count(tokens)} tokens</span>}</div>
      </div></div></div>
    </main>
    {beside.here && <div className={`aside ${beside.on ? "" : "away"}`}><Split /><Beside t={t} /></div>}
  </>;
}
