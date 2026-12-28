import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { call } from "./api.ts";
import { Button, Icon, Logo, Stat, Tap, ago, arrows, plural } from "./bits.tsx";
import { FileDiff, parseDiff, type DiffFile } from "./Diff.tsx";
import { lay, type Spot } from "./lanes.ts";
import { go, use } from "./store.ts";
import type { Commit, GitTree, Project, Ref, Shown, Thread } from "./types.ts";

const LANE = 14, ROW = 32, MID = ROW / 2, STEP = 300, TOGETHER = 50;
/** The engine doesn't give more than this. */
const END = 5_000;
/** More lines than this next to each other and there's no room left for words, so the rest share the last lane. */
const MOST = 10;
const x = (lane: number) => Math.min(lane, MOST - 1) * LANE + LANE / 2 + 2;
const COLORS = ["var(--t2)", "var(--fn)", "var(--st)", "var(--kw)", "var(--ty)", "var(--ok)"];
const color = (n: number) => COLORS[n ? (n - 1) % (COLORS.length - 1) + 1 : 0];

const Lines = ({ spot, wide, here, merge }: { spot: Spot; wide: number; here: boolean; merge: boolean }) => <svg width={wide} height={ROW} aria-hidden="true" fill="none" strokeWidth="1.6">
  {spot.bits.map((b, i) => {
    const [y0, y1] = b.top ? [0, MID] : [MID, ROW], a = x(b.from), z = x(b.to);
    return <path key={i} stroke={color(b.color)} d={a === z ? `M${a} ${y0}V${y1}` : `M${a} ${y0}C${a} ${y0 + MID * .75} ${z} ${y1 - MID * .75} ${z} ${y1}`} />;
  })}
  {here && <circle cx={x(spot.lane)} cy={MID} r="7" fill={color(spot.color)} opacity=".22" />}
  <circle className="spot" cx={x(spot.lane)} cy={MID} r={merge ? 3 : 4} stroke={color(spot.color)} fill={merge ? "var(--sheet)" : color(spot.color)} />
</svg>;

/** How long ago, or the day once that says more. */
const when = (at: number) => {
  const d = new Date(at), now = new Date();
  return now.getTime() - at < 7 * 86_400_000 ? ago(at) : d.toLocaleDateString(undefined, d.getFullYear() === now.getFullYear() ? { day: "numeric", month: "short" } : { month: "short", year: "numeric" });
};
interface Name { ref: Ref; /** The same branch on a server, if it's at the same commit. */ also: string | null; thread: Thread | undefined }
/** A branch and its copy on a server are usually in the same place. One name is enough then. */
function names(refs: Ref[], threads: Map<string, Thread>): Name[] {
  const own = refs.filter((r) => r.kind === "head" || r.kind === "branch"), far = refs.filter((r) => r.kind === "remote");
  const twin = (r: Ref) => far.find((f) => f.name.slice(f.name.indexOf("/") + 1) === r.name)?.name ?? null, taken = new Set(own.map(twin));
  return [...own.map((ref) => ({ ref, also: twin(ref), thread: threads.get(ref.name) })), ...refs.filter((r) => r.kind === "tag" || r.kind === "remote" && !taken.has(r.name)).map((ref) => ({ ref, also: null, thread: undefined }))];
}
const say = ({ ref, also }: Name) => ref.kind === "head" ? ref.name ? `${ref.name}, the branch your folder is on${also ? `. Also at ${also}` : ""}` : "Your folder is here, not on a branch" : ref.kind === "tag" ? `Tag ${ref.name}` : also ? `${ref.name}, also at ${also}` : ref.name;
const Chip = ({ n }: { n: Name }) => <span className={`ref ${n.ref.kind}`} title={say(n)}>
  {n.thread ? <Logo agent={n.thread.agent} size={12} /> : <Icon name={n.ref.kind === "tag" ? "tag" : n.ref.kind === "remote" ? "globe" : "git-branch"} size={12} />}
  <span className="cut">{n.ref.name || "Your folder"}</span>{n.also && <Icon name="globe" size={11} />}</span>;

const FEW = 2;
const Line = memo(({ c, spot, wide, here, threads, on, onOpen }: { c: Commit; spot: Spot; wide: number; here: boolean; threads: Map<string, Thread>; on: boolean; onOpen: (c: Commit) => void }) => {
  const all = c.refs.length ? names(c.refs, threads) : [], rest = all.slice(FEW);
  return <button type="button" className={`commit ${on ? "on" : ""}`} data-id={c.id} aria-label={`${c.subject || "No message"}, ${c.author}, ${new Date(c.at).toLocaleString()}${all.length ? `. ${all.map(say).join(". ")}` : ""}`} onClick={() => onOpen(c)}>
    <Lines spot={spot} wide={wide} here={here} merge={c.parents.length > 1} />
    {all.slice(0, FEW).map((n) => <Chip key={`${n.ref.kind} ${n.ref.name}`} n={n} />)}{rest.length > 0 && <span className="ref" title={rest.map(say).join("\n")}>+{rest.length}</span>}
    <span className={`cut grow ${c.parents.length > 1 ? "t3" : ""}`} title={c.subject}>{c.subject || "No message"}</span>
    <span className="cut who t3">{c.author}</span><span className="n small t3 when" title={new Date(c.at).toLocaleString()}>{when(c.at)}</span>
  </button>;
});

/** One commit: what it says and what it changed. */
function One({ project, c, threads, onClose }: { project: string; c: Commit; threads: Map<string, Thread>; onClose: () => void }) {
  const wrap = use((s) => s.settings.wrap), view = use((s) => s.view), [got, setGot] = useState<Shown & { files: DiffFile[] } | null>(null), [error, setError] = useState(""), [copied, setCopied] = useState(false);
  const back = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    let old = false;
    back.current?.focus({ preventScroll: true });
    call<Shown>("show", { project, commit: c.id }).then((s) => { if (!old) setGot({ ...s, files: parseDiff(s.diff) }); }, (e: Error) => { if (!old) setError(e.message); });
    return () => { old = true; };
  }, [project, c.id]);
  useEffect(() => { if (!copied) return; const t = setTimeout(() => setCopied(false), 1400); return () => clearTimeout(t); }, [copied]);
  // The first line is the title, also if it goes on for longer than a title should.
  const more = got?.message.slice(got.message.search(/\n\s*\n|$/)).trim(), all = names(c.refs, threads), thread = all.find((n) => n.thread)?.thread;
  return <div className="one in" role="region" aria-label={c.subject} onKeyDown={(e) => { if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); onClose(); } }}>
    <header><button type="button" ref={back} className="b" onClick={onClose}><Icon name="arrow-left" size={14} />All commits</button><span className="grow" />{!!got?.files.length && <Stat files={got.files} />}
      <button type="button" className="b" aria-label="Copy the commit’s ID" title={c.id} onClick={() => void navigator.clipboard.writeText(c.id).then(() => setCopied(true), () => {})}><Icon name={copied ? "check" : "copy"} size={13} /><code>{c.id.slice(0, 7)}</code></button></header>
    <div className={`diff ${wrap ? "" : "flat"}`}>
      <div className="says"><h2>{c.subject || "No message"}</h2>{more && <p className="t2">{more}</p>}
        <div className="line t3"><span className="cut">{c.author}, {new Date(c.at).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" })}</span></div>
        {all.length > 0 && <div className="refs">{all.map((n) => <Chip key={`${n.ref.kind} ${n.ref.name}`} n={n} />)}</div>}
        {thread && !(view.kind === "thread" && view.id === thread.id) && <Button kind="solid" onClick={() => go({ kind: "thread", id: thread.id })}><Logo agent={thread.agent} size={13} />Open its thread</Button>}</div>
      {error ? <p className="empty">{error}</p> : got && (got.big ? <p className="empty">This one changed too much to show here.</p> : got.files.length ? <>
        {c.parents.length > 1 && <p className="t3 merged"><Icon name="git-merge" size={13} />What this merge brought in, {plural(got.files.length, "file")}</p>}{got.files.map((f) => <FileDiff key={f.path} f={f} />)}</> : <p className="empty">This one changed no files.</p>)}
    </div>
  </div>;
}

/** A project's commits, with a line for each of its branches. */
export function Tree({ project }: { project: string }) {
  const all = use((s) => s.threads), [most, setMost] = useState(STEP), [tree, setTree] = useState<GitTree | null>(null), [error, setError] = useState(""), [open, setOpen] = useState<Commit | null>(null);
  const list = useRef<HTMLDivElement>(null), last = useRef(""), from = useRef("");
  const threads = useMemo(() => new Map(Object.values(all).filter((t) => t.projectId === project && t.branch).map((t) => [t.branch!, t])), [all, project]);
  // What a thread does that could add to the tree. Anything else is noticed when the user comes back to the window.
  const news = Object.values(all).filter((t) => t.projectId === project).map((t) => `${t.id}${t.branch}${t.branched}${t.pushed}${t.status}`).join();
  useEffect(() => {
    let old = false;
    const look = () => void call<GitTree>("tree", { project, most }).then((t) => {
      const now = JSON.stringify(t);
      if (old || now === last.current) return;
      last.current = now; setTree(t); setError("");
    }, (e: Error) => { if (!old) setError(e.message); });
    look();
    addEventListener("focus", look);
    return () => { old = true; removeEventListener("focus", look); };
  }, [project, most, news]);
  const spots = useMemo(() => tree ? lay(tree.commits, tree.head) : [], [tree]);
  const wide = Math.min(MOST, spots.reduce((n, s) => Math.max(n, s.lane + 1, ...s.bits.map((b) => Math.max(b.from, b.to) + 1)), 1)) * LANE + 6;
  const show = useMemo(() => (c: Commit) => { from.current = c.id; setOpen(c); }, []);
  // Back to where the user was in the list.
  useLayoutEffect(() => { if (!open && from.current) list.current?.querySelector<HTMLElement>(`[data-id="${from.current}"]`)?.focus({ preventScroll: true }); }, [open]);
  if (error) return <p className="empty">{error}</p>;
  if (!tree) return null;
  if (!tree.commits.length) return <p className="empty">This project has no commits yet.</p>;
  const parts = Array.from({ length: Math.ceil(tree.commits.length / TOGETHER) }, (_, i) => i * TOGETHER);
  return <div className="tree">
    <div className="commits" ref={list} inert={!!open} role="group" aria-label="Commits, newest first" onKeyDown={(e) => arrows(e, list.current!)}>
      {/* In parts, so the ones out of sight cost nothing to draw. */}
      {parts.map((from) => <div key={from} style={{ containIntrinsicBlockSize: `auto ${Math.min(TOGETHER, tree.commits.length - from) * ROW}px` }}>
        {tree.commits.slice(from, from + TOGETHER).map((c, i) => <Line key={c.id} c={c} spot={spots[from + i]!} wide={wide} here={c.id === tree.head} threads={threads} on={open?.id === c.id} onOpen={show} />)}</div>)}
      {tree.more && most < END && <button type="button" className="b more" onClick={() => setMost(most + STEP)}>Show older commits</button>}
    </div>
    {open && <One key={open.id} project={project} c={open} threads={threads} onClose={() => setOpen(null)} />}
  </div>;
}

/** The same with the whole window to itself. */
export const TreePage = ({ p }: { p: Project }) => <main className="main">
  <header className="bar" data-tauri-drag-region><h1 data-tauri-drag-region><button type="button" className="crumb cut" onClick={() => go({ kind: "project", id: p.id })}>{p.name}</button><i>/</i><span className="cut">Git tree</span></h1>
    <Tap icon="x" label="Close" onClick={() => go({ kind: "project", id: p.id })} /></header>
  <Tree project={p.id} />
</main>;
