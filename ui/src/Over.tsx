import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { call, openUrl, windows } from "./api.ts";
import { Term, forgetTerm } from "./Beside.tsx";
import { Button, Icon, Logo, NEED, Sheet, Stat, Switch, Tap, plural, tilde } from "./bits.tsx";
import { NoteSheet } from "./Memory.tsx";
import { End, key, since } from "./Side.tsx";
import { attempt, get, go, loadEvents, openProject, say, set, use, type Over as Which } from "./store.ts";
import type { Need, Thread } from "./types.ts";

const close = () => set({ over: null });
interface Hit { id: string; mark: ReactNode; name: string; where: string; end: ReactNode; run: () => void }
const Head = ({ title, onClose = close }: { title: string; onClose?: () => void }) => <header><h1>{title}</h1><Tap icon="x" label="Close" onClick={onClose} /></header>;

type Action = [icon: string, name: string, key: string, run: () => void];
function Search() {
  const threads = use((s) => s.threads), projects = use((s) => s.projects), tree = use((s) => s.project ? s.projects[s.project] : undefined);
  const [find, setFind] = useState(""), [at, setAt] = useState(0);
  const list = useRef<HTMLDivElement>(null);
  const q = find.trim().toLowerCase(), words = q.split(/\s+/).filter(Boolean);
  const groups = useMemo(() => {
    const hit = (...t: string[]) => words.every((w) => t.join(" ").toLowerCase().includes(w));
    const mine = Object.values(threads).filter((t) => !t.partOf && (q ? hit(t.title, projects[t.projectId]?.name ?? "", t.agentName) || t.turns.some((x) => hit(x.prompt)) : !t.archived)).sort((a, b) => since(b) - since(a));
    const actions: Action[] = [["square-pen", "New thread", key("N"), () => go({ kind: "new" })], ["folder-open", "Open a project", key("O"), () => { close(); void openProject(); }], ...(tree ? [["git-merge", `Git tree of ${tree.name}`, "", () => go({ kind: "tree", id: tree.id })] satisfies Action] : []), ["blocks", "Agents and local models", "", () => go({ kind: "agents" })], ["settings", "Settings", key(","), () => go({ kind: "settings" })]];
    const all: { name: string; rows: Hit[] }[] = [
      { name: q ? "Threads" : "Recent threads", rows: mine.slice(0, q ? 12 : 5).map((t) => ({ id: t.id, mark: t.team.length ? <Icon name="users" size={15} /> : <Logo agent={t.agent} />, name: t.title, where: `${projects[t.projectId]?.name ?? ""}${t.archived ? ", archived" : ""}`, end: <End t={t} />, run: () => go({ kind: "thread", id: t.id }) })) },
      { name: "Projects", rows: Object.values(projects).filter((p) => hit(p.name, p.path)).map((p) => ({ id: p.id, mark: <Icon name="folder" size={15} />, name: p.name, where: tilde(p.path), end: null, run: () => go({ kind: "project", id: p.id }) })) },
      { name: "Actions", rows: actions.filter((a) => hit(a[1])).map(([icon, name, k, run]) => ({ id: name, mark: <Icon name={icon} size={15} />, name, where: "", end: k && <span className="small t3">{k}</span>, run })) },
    ];
    return all.filter((g) => g.rows.length);
  }, [threads, projects, tree, q]);
  const rows = groups.flatMap((g) => g.rows), now = rows[Math.min(at, rows.length - 1)];
  useEffect(() => { list.current?.querySelector("[aria-selected=true]")?.scrollIntoView({ block: "nearest" }); }, [at, q]);
  return <Sheet label="Search" width={580} onClose={close}>
    <label className="find"><Icon name="search" /><input data-first type="text" role="combobox" aria-expanded="true" aria-controls="hits" aria-activedescendant={now && `hit-${now.id}`} spellCheck={false} aria-label="Search threads, projects and actions" placeholder="Search threads, projects and actions" value={find} onChange={(e) => { setFind(e.target.value); setAt(0); }}
      onKeyDown={(e) => { if (e.key === "ArrowDown" || e.key === "ArrowUp") { e.preventDefault(); setAt((Math.min(at, rows.length - 1) + (e.key === "ArrowDown" ? 1 : -1) + rows.length) % Math.max(1, rows.length)); } if (e.key === "Enter" && !e.nativeEvent.isComposing) { e.preventDefault(); now?.run(); } }} />
      <button type="button" className="b" aria-label="Close search" style={{ height: 22, padding: "0 6px", marginRight: -4, fontSize: 12, background: "var(--f1)" }} onClick={close}>esc</button></label>
    <div className="hits" id="hits" role="listbox" ref={list}>{groups.map((g) => <div key={g.name} role="group" aria-label={g.name}><h2>{g.name}</h2>{g.rows.map((r) => <button type="button" key={r.id} id={`hit-${r.id}`} role="option" tabIndex={-1} aria-selected={r === now} className="row" onPointerMove={() => { const i = rows.indexOf(r); if (i !== at) setAt(i); }} onClick={r.run}>{r.mark}<b className="cut">{r.name}</b><span className="cut grow t3">{r.where}</span>{r.end}</button>)}</div>)}
      {!rows.length && <p className="t2" style={{ padding: "14px 11px" }}>Nothing called “{find.trim()}”.</p>}</div>
  </Sheet>;
}

const slug = (t: string) => t.toLowerCase().normalize("NFKD").replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "").replace(/^(.{0,40})(?:-.*)?$/, "$1").slice(0, 40) || "changes";
/** A name no other thread has taken. */
function branchFor(t: Thread) {
  if (t.branch) return t.branch;
  const name = `orson/${slug(t.title)}`, taken = new Set(Object.values(get().threads).filter((x) => x.projectId === t.projectId).map((x) => x.branch));
  let n = 1;
  while (taken.has(n > 1 ? `${name}-${n}` : name)) n++;
  return n > 1 ? `${name}-${n}` : name;
}
/** Long names end in dots, which look odd in Git. */
const heading = (t: Thread) => t.title.replace(/[.…]+$/, "");
/** What the agent said at the end, which usually sums it up. */
const summary = (t: Thread) => { const all = get().events[t.id] ?? [], end = all.findLastIndex((e) => e.kind === "text"); let from = end; while (from > 0 && all[from - 1]!.kind === "text") from--; return end < 0 ? "" : all.slice(from, end + 1).map((e) => e.body).join("\n\n"); };
const Passes = ({ t }: { t: Thread }) => {
  const x = t.turns.findLast((y) => !y.undone && y.passed !== null), old = !!x && t.turns.some((y) => !y.undone && y.n > x.n && y.files.length);
  if (!x) return null;
  return <span className="line t2" style={{ gap: 6 }}>{old ? null : <Icon name={x.passed ? "check" : "circle-x"} size={14} weight={2} className={x.passed ? "ok" : "no"} />}<span className="cut"><code>{t.check.cmd}</code> {old ? "hasn’t run on the latest changes" : `${x.passed ? "passes" : "fails"}${t.check.runIn === "vm" ? " in a VM" : ""}`}</span></span>;
};
function Pull({ t }: { t: Thread }) {
  const [title, setTitle] = useState(heading(t)), [body, setBody] = useState(() => summary(t)), [branch, setBranch] = useState(branchFor(t));
  const [doing, setDoing] = useState(""), [error, setError] = useState("");
  // The thread may not have been opened yet.
  useEffect(() => { void Promise.resolve(loadEvents(t.id)).then(() => setBody((b) => b || summary(t))); }, []);
  const run = async () => {
    setError("");
    try {
      if (t.branched !== t.commit) { setDoing("Committing"); await call("commit", { thread: t.id, message: title, branch }); }
      if (!t.pushed || t.branched !== t.commit) { setDoing("Pushing the branch"); await call("push", { thread: t.id }); }
      setDoing("Opening the pull request");
      const r = await call<{ url: string; created: boolean }>("pullRequest", { thread: t.id, title, body });
      close();
      say(r.created ? "The pull request is open." : "The branch is pushed. Finish the pull request in your browser.");
      void openUrl(r.url);
    } catch (e) { setError((e as Error).message); setDoing(""); }
  };
  return <Sheet label="Create pull request" width={540} onClose={() => { if (!doing) close(); }}><Head title="Create pull request" />
    <div className="body">
      <div className="line m t3" style={{ gap: 7 }}><span className="cut t2">{branch}</span><Icon name="arrow-right" size={13} /><span>{t.baseBranch}</span></div>
      {!t.branch && t.place !== "here" && <label>Branch<input className="fld m" spellCheck={false} value={branch} onChange={(e) => setBranch(e.target.value)} /></label>}
      <label>Title<input data-first className="fld" value={title} onChange={(e) => setTitle(e.target.value)} /></label>
      <label>Description<textarea className="fld" rows={7} value={body} onChange={(e) => setBody(e.target.value)} /></label>
      <div className="line" style={{ flexWrap: "wrap", marginTop: 14, minHeight: 28 }}><span>{plural(t.files.length, "file")} changed</span><Stat files={t.files} /><span className="grow" /><Passes t={t} /></div>
      {t.flags.length > 0 && <p className="live small">{t.flags.join(", ")}</p>}
      {error && <p className="no sel" role="alert" style={{ whiteSpace: "pre-wrap", overflowWrap: "anywhere", marginTop: 8 }}>{error}</p>}
    </div>
    <footer>{doing ? <span className="wave" role="status" style={{ lineHeight: "32px", padding: "0 12px" }}>{doing}</span> : <><Button className="tall" onClick={close}>Cancel</Button><Button kind="inv" className="tall" disabled={!title.trim() || !branch.trim()} onClick={() => void run()}>{error ? "Try again" : t.prUrl ? "Push and update" : "Push and create"}</Button></>}</footer>
  </Sheet>;
}
function Commit({ t, push }: { t: Thread; push: boolean }) {
  const here = t.place === "here";
  const [message, setMessage] = useState(heading(t)), [branch, setBranch] = useState(branchFor(t)), [doing, setDoing] = useState(false), [error, setError] = useState("");
  const run = async () => {
    setDoing(true); setError("");
    try { await call("commit", { thread: t.id, message, branch }); if (push) await call("push", { thread: t.id }); close(); say(`${push ? "Committed and pushed" : "Committed"} to ${here ? t.baseBranch : branch}.`); } catch (e) { setError((e as Error).message); setDoing(false); }
  };
  return <Sheet label="Commit" width={480} onClose={close}><Head title={push ? "Commit and push" : "Commit"} />
    <form onSubmit={(e) => { e.preventDefault(); void run(); }} style={{ display: "contents" }}><div className="body">
      <label>Message<textarea data-first className="fld" rows={3} value={message} onChange={(e) => setMessage(e.target.value)} /></label>
      {here ? <p className="small t3" style={{ marginTop: 12 }}>Commits this thread’s {plural(t.files.length, "file")} to the branch you have checked out.</p> : <label>Branch<input className="fld m" spellCheck={false} disabled={!!t.branch} value={branch} onChange={(e) => setBranch(e.target.value)} /></label>}
      <div className="line" style={{ marginTop: 14 }}><span>{plural(t.files.length, "file")} changed</span><Stat files={t.files} /><span className="grow" /><Passes t={t} /></div>
      {error && <p className="no sel" role="alert" style={{ whiteSpace: "pre-wrap", overflowWrap: "anywhere", marginTop: 8 }}>{error}</p>}
    </div><footer><Button className="tall" onClick={close}>Cancel</Button><button type="submit" className="b inv tall" disabled={doing || !message.trim() || !branch.trim()}>{push ? "Commit and push" : "Commit"}</button></footer></form>
  </Sheet>;
}

/** The maker's own installer or sign-in, in a terminal the user can see and type in. */
function SettingUp({ tool, need }: { tool: string; need: Need }) {
  const setup = use((s) => s.setups.find((x) => x.tool === tool)), machine = use((s) => s.machine);
  const name = tool === "vm" ? "Linux VMs" : tool === "local" ? "Ollama" : machine?.agents.find((a) => a.id === tool)?.name ?? tool;
  const [begun, setBegun] = useState(!!setup?.running), [again, setAgain] = useState(0), term = `setup:${tool}`;
  useEffect(() => { if (setup?.running) setBegun(true); }, [setup?.running]);
  useEffect(() => { if (begun && !setup) { forgetTerm(term); close(); say(need === "signIn" ? `You’re signed in to ${name}.` : `${name} is ready.`); } }, [begun, setup]);
  const running = !!setup?.running;
  const doing = need === "signIn" ? `Signing in to ${name}` : `${NEED[need][1]} ${name}`;
  return <Sheet label={doing} width={640} onClose={close}><Head title={doing} />
    <div className="body">
      <p className="t2">{need === "signIn" ? `This is ${name}’s own sign-in. Orson never sees your password.` : need === "start" ? "This starts it in the background." : `This runs the official command from ${name}’s maker. It may ask you something below.`}</p>
      <Term key={again} id={term} open={(cols, rows) => call("setUp", { tool, need, cols, rows })} />
      {!running && setup?.error && <p className="no sel" role="alert" style={{ whiteSpace: "pre-wrap", overflowWrap: "anywhere", marginTop: 10 }}>{setup.error}</p>}
    </div>
    <footer>{running ? <><span className="wave grow" role="status">{need === "signIn" ? "Waiting for you to finish" : "Working"}</span><Button className="tall" onClick={() => { setBegun(false); void call("termClose", { id: term }).catch(() => {}); forgetTerm(term); close(); }}>Cancel</Button><Button kind="solid" className="tall" onClick={close}>Hide</Button></>
      : <><Button className="tall" onClick={() => { forgetTerm(term); close(); }}>Close</Button>{setup?.error && <Button kind="inv" className="tall" onClick={() => { forgetTerm(term); setBegun(false); setAgain(again + 1); }}>Try again</Button>}</>}</footer>
  </Sheet>;
}

/** Split a command the way a shell would, without running one. */
export function words(line: string): string[] {
  const out: string[] = [];
  for (const m of line.matchAll(/(?:[^\s"'\\]|\\.|"(?:[^"\\]|\\.)*"|'[^']*')+/g)) out.push(m[0].replace(/\\(.)|"((?:[^"\\]|\\.)*)"|'([^']*)'/g, (_, a?: string, b?: string, c?: string) => a ?? b?.replace(/\\(["\\$`])/g, "$1") ?? c ?? ""));
  return out;
}
function CustomAgent() {
  const [name, setName] = useState(""), [command, setCommand] = useState(""), [acp, setAcp] = useState(false), [models, setModels] = useState(""), [folders, setFolders] = useState(""), [error, setError] = useState("");
  const list = (t: string) => t.split(",").map((x) => x.trim()).filter(Boolean);
  const save = async () => { try { await call("saveAgent", { agent: { id: "", name: name.trim(), command: words(command), acp, ...(models.trim() && { models: list(models) }), folders: list(folders).map((f) => f.replace(/^~\//, "")) } }); close(); say(`${name.trim()} is added.`); } catch (e) { setError((e as Error).message); } };
  return <Sheet label="Custom agent" width={500} onClose={close}><Head title="Custom agent" />
    <form onSubmit={(e) => { e.preventDefault(); void save(); }} style={{ display: "contents" }}><div className="body">
      <p className="t2">Any program that takes a request and changes files can be an agent.</p>
      <label>Name<input data-first className="fld" value={name} onChange={(e) => setName(e.target.value)} /></label>
      <label>Command<input className="fld m" spellCheck={false} placeholder={acp ? "my-agent acp" : "my-agent --print {prompt}"} value={command} onChange={(e) => setCommand(e.target.value)} /></label>
      <p className="small t3" style={{ marginTop: 6 }}>{acp ? "Orson talks to it over its standard input and output." : "{prompt} becomes your message and {model} the chosen model. Without {prompt}, the message goes to its standard input."}</p>
      <div className="set"><div>It speaks the Agent Client Protocol<p>Then Orson can show its steps as they happen.</p></div><Switch label="It speaks the Agent Client Protocol" on={acp} onFlip={setAcp} /></div>
      <label style={{ marginTop: 0 }}>Models, separated by commas<input className="fld m" spellCheck={false} placeholder="Only if it lets you choose" value={models} onChange={(e) => setModels(e.target.value)} /></label>
      <label>Folders in your home folder it keeps its settings in<input className="fld m" spellCheck={false} placeholder=".my-agent" value={folders} onChange={(e) => setFolders(e.target.value)} /></label>
      {error && <p className="no" role="alert" style={{ marginTop: 10 }}>{error}</p>}
    </div><footer><Button className="tall" onClick={close}>Cancel</Button><button type="submit" className="b inv tall" disabled={!name.trim() || !words(command).length}>Add agent</button></footer></form>
  </Sheet>;
}
const UPDATE = windows ? "irm https://orson.aayanmishra.com/install.ps1 | iex" : "curl -fsSL https://orson.aayanmishra.com/install.sh | bash";
function Newer() {
  const version = use((s) => s.newer), working = use((s) => Object.values(s.threads).filter((t) => t.status !== "idle" && !t.partOf).length), [copied, setCopied] = useState(false);
  if (!version) return null;
  return <Sheet label={`Orson ${version} is ready`} width={520} onClose={close}><Head title={`Orson ${version} is ready`} />
    <div className="body"><p className="t2">You have {VERSION}. To update, run this in {windows ? "PowerShell" : "a terminal"}, then quit Orson and open it again. Your threads and settings stay.</p>
      <pre className="out sel" style={{ margin: "14px 0 0", whiteSpace: "pre-wrap", overflowWrap: "anywhere" }}>{UPDATE}</pre>
      {working > 0 && <p className="small live" style={{ marginTop: 10 }}>{plural(working, "thread")} still working. Quitting would stop {working === 1 ? "it" : "them"}.</p>}</div>
    <footer><Button className="tall" style={{ marginRight: "auto" }} onClick={() => void openUrl("https://github.com/Aayan-Mishra/Orson-Code/releases/latest")}>What’s new</Button><Button className="tall" onClick={close}>Later</Button>
      <Button kind="inv" className="tall" data-first onClick={() => { void navigator.clipboard.writeText(UPDATE); setCopied(true); }}>{copied ? "Copied" : "Copy command"}</Button></footer></Sheet>;
}
function Rename({ t }: { t: Thread }) {
  const [title, setTitle] = useState(t.title);
  return <Sheet label="Rename thread" width={420} onClose={close}><Head title="Rename thread" /><form onSubmit={(e) => { e.preventDefault(); void attempt(() => call("rename", { thread: t.id, title: title.trim() })); close(); }} style={{ display: "contents" }}>
    <div className="body"><label>Name<input data-first className="fld" value={title} onFocus={(e) => e.target.select()} onChange={(e) => setTitle(e.target.value)} /></label></div><footer><Button className="tall" onClick={close}>Cancel</Button><button type="submit" className="b inv tall" disabled={!title.trim()}>Rename</button></footer></form></Sheet>;
}
function Sure({ o }: { o: Extract<Which, { kind: "sure" }> }) {
  return <Sheet label={o.title} width={420} onClose={close}><Head title={o.title} /><div className="body"><p className="t2" style={{ textWrap: "pretty", overflowWrap: "anywhere" }}>{o.text}</p></div><footer><Button className="tall" onClick={close}>Cancel</Button><Button kind="inv" data-first className="tall" onClick={() => { close(); void attempt(o.run); }}>{o.yes}</Button></footer></Sheet>;
}

export function Over() {
  const o = use((s) => s.over), threads = use((s) => s.threads);
  if (!o) return null;
  if (o.kind === "search") return <Search />;
  if (o.kind === "setup") return <SettingUp key={o.tool} tool={o.tool} need={o.need} />;
  if (o.kind === "custom") return <CustomAgent />;
  if (o.kind === "newer") return <Newer />;
  if (o.kind === "note") return <NoteSheet key={o.idea ?? o.was} project={o.project} was={o.was} idea={o.idea} />;
  if (o.kind === "sure") return <Sure o={o} />;
  const t = threads[o.id];
  if (!t) return null;
  return o.kind === "ship" ? <Pull t={t} /> : o.kind === "commit" ? <Commit t={t} push={o.push} /> : <Rename t={t} />;
}
