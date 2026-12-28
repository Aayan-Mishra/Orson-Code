import { useEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { call } from "./api.ts";
import { Button, Face, Field, Icon, Option, Segs, Setting, tilde } from "./bits.tsx";
import { ACCESS } from "./Box.tsx";
import { AgentItem, Fixer, Looks, Models, Ready, computer } from "./Pages.tsx";
import { change, editProject, go, keep, openProject, recolor, saved, set, setSide, use } from "./store.ts";
import type { Access, Project } from "./types.ts";

const STEPS = 5, CROWD = ["claude", "codex", "antigravity", "opencode", "grok", "muse", "devin", "hermes", "local"];
const nth = (i: number) => ({ "--i": i }) as CSSProperties;
const Mark = () => <svg className="draw" width="76" height="76" viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M20.4 12A8.4 8.4 0 1 1 17.94 6.06" pathLength={1} stroke="currentColor" strokeWidth="2.7" strokeLinecap="round" /><circle cx="20.4" cy="12" r="2" /></svg>;

/** The first time. The last step's page becomes the app's own: the sidebar comes out from under it. */
export function Welcome() {
  const m = use((s) => s.machine), settings = use((s) => s.settings), projects = use((s) => s.projects);
  const [step, setStep] = useState(0), [dir, setDir] = useState(1), [leaving, setLeaving] = useState(false), [over, setOver] = useState(false);
  const [more, setMore] = useState(false), [id, setId] = useState<string | null>(null), later = useRef(0);
  useEffect(() => { void call("refresh"); return () => clearTimeout(later.current); }, []);
  const p = id ? projects[id] : undefined, soon = (ms: number, then: () => void) => { later.current = window.setTimeout(then, matchMedia("(prefers-reduced-motion: reduce)").matches ? 0 : ms); };
  const move = (by: number) => { if (leaving || over) return; setDir(by); setLeaving(true); soon(170, () => { setStep(step + by); setLeaving(false); }); };
  const done = () => { if (over) return; keep("welcomed", true); setOver(true); soon(200, () => { const side = saved("side", true); set({ welcome: false, side: false }); go({ kind: "new" }); setTimeout(() => side && innerWidth > 780 && setSide(true), 120); }); };
  const next = () => step < STEPS - 1 ? move(1) : done();
  useEffect(() => {
    const enter = (e: KeyboardEvent) => { if (e.key === "Enter" && !e.defaultPrevented && !(e.target as HTMLElement).closest("button, input, dialog")) next(); };
    addEventListener("keydown", enter); return () => removeEventListener("keydown", enter);
  });
  const open = async (title?: string) => { const x = await openProject(title); if (x) setId(x.id); };
  const edit = (x: Partial<Project>) => void (id && editProject(id, x));
  const agents = m?.agents.filter((a) => a.id !== "local") ?? [], here = agents.filter((a) => a.ready || a.fix?.need !== "install"), rest = agents.filter((a) => !here.includes(a));
  const known = Object.keys(projects).length > 0;

  const panes: (() => ReactNode)[] = [
    () => <><Mark /><h1>Welcome to Orson Code</h1><p className="lede">All your coding agents in one place, working together on the same project.</p>
      <Button kind="inv" className="go-on" onClick={next}>Get started</Button>
      <div className="crowd" aria-hidden="true">{CROWD.map((a, i) => <span key={a} style={nth(i)}><Face big agent={a} /></span>)}</div></>,
    () => <><h1>Meet your team</h1><p className="lede">{!m ? `Looking for the agents on this ${computer}.` : here.length ? `These are on your ${computer} already. They use your own accounts, and you can add more at any time.` : "Set up at least one to start. You can also use a local model, which is free."}</p>
      {!m ? <ul className="list card" aria-label="Looking for agents">{[92, 64, 108, 78].map((w, i) => <li key={w} className="item ghost" style={nth(i)}><span className="face big-face" /><span className="who-is"><u style={{ width: w }} /><u /></span></li>)}</ul>
        : <ul className="list card" key="found">{here.map((a) => <AgentItem key={a.id} a={a} plain />)}
          {m.local.ollama === "missing" && !m.local.models.length ? <li className="item"><Face big agent="local" dim /><span className="who-is"><b>Local models</b><em className="cut">Free, and nothing leaves this {computer}</em></span><Fixer tool="local" fix={m.agents.find((a) => a.id === "local")!.fix!} /></li> : <Models m={m} max={1} />}
          {(more || !here.length) && rest.map((a) => <AgentItem key={a.id} a={a} plain />)}</ul>}
      {!more && here.length > 0 && rest.length > 0 && <div><Button className="t3 more" onClick={() => setMore(true)}>Show {rest.length} more<Icon name="chevron-down" size={13} /></Button></div>}</>,
    () => <><h1>How much may they do?</h1><p className="lede">Every thread starts with this. You can change it for any message.</p>
      <div className="card choices" role="radiogroup" aria-label="What agents may do">{(Object.keys(ACCESS) as Access[]).map((a) => <Option key={a} on={settings.access === a} title={ACCESS[a][0]} onClick={() => void change({ access: a })}>{ACCESS[a][1]}</Option>)}</div>
      {m && <div className="card rows"><div className="item"><Face big icon="box" dim={!m.vm.ready} /><span className="who-is"><b>Test in a throwaway Linux {m.vm.ready && !m.vm.isVm ? "container" : "VM"}</b><em>Risky commands run there, not on your {computer}. It’s deleted afterwards.</em></span>{m.vm.ready ? <Ready /> : m.vm.fix && <Fixer tool="vm" fix={m.vm.fix} />}</div></div>}</>,
    () => <><h1>Make it yours</h1><p className="lede">Pick a look. There’s more in Settings.</p><Looks />
      <div className="shades"><Segs label="Appearance" value={settings.theme} options={[["system", "System"], ["dark", "Dark"], ["light", "Light"]]} onPick={(theme) => recolor({ theme })} /></div></>,
    () => <><h1>{p ? "Ready when you are" : "Open your first project"}</h1><p className="lede">Every thread works in its own copy, so your folder only changes when you say so.</p>
      {p ? <div className="card rows"><div className="item"><Face big icon="folder" /><span className="who-is"><b className="cut">{p.name}</b><em className="cut">{tilde(p.path)}</em></span><Button className="right" onClick={() => void open()}>Change</Button></div>
        <Setting title="Tests" hint={p.checkCmd ? "Found in the project. Runs after every change." : "Runs after every change. Failures go back to the agent."}><Field label="Test command" placeholder="None" value={p.checkCmd} onSave={(checkCmd) => edit({ checkCmd })} /></Setting>
        <Setting title="Setup" hint={p.setupCmd ? "Found in the project. Runs once in every new copy." : "Runs once in every new copy."}><Field label="Setup command" placeholder="None" value={p.setupCmd} onSave={(setupCmd) => edit({ setupCmd })} /></Setting></div>
        : <div className="two"><button type="button" className="card" onClick={() => void open()}><Face big icon="folder-open" /><b>Open a folder</b><em>One with code in it already.</em></button>
          <button type="button" className="card" onClick={() => void open("Make or pick an empty folder")}><Face big icon="plus" /><b>Start something new</b><em>In an empty folder.</em></button></div>}</>,
  ];
  return <div className={`welcome ${over ? "over-now" : ""}`} style={{ "--dir": dir } as CSSProperties}><header data-tauri-drag-region />
    <main className={`pane ${["hello", "", "short", "short", "short"][step]} ${leaving ? "leave" : ""}`} key={step} aria-live="polite"><div>{panes[step]!()}</div></main>
    <footer className={step ? "" : "hid"}><Button className="left" onClick={() => move(-1)}>Back</Button>
      <div className="dots" role="img" aria-label={`Step ${step} of ${STEPS - 1}`}>{Array.from({ length: STEPS - 1 }, (_, i) => <i key={i} className={i + 1 === step ? "on" : ""} />)}</div>
      {step < STEPS - 1 ? <Button kind="inv" className="tall" onClick={next}>Continue</Button> : p ? <Button kind="inv" className="tall" onClick={done}>Start first thread</Button> : <Button className="tall right" onClick={done}>{known ? "Done" : "Skip for now"}</Button>}</footer>
  </div>;
}
