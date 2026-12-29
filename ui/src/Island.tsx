import { StrictMode, useCallback, useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { Icon } from "./bits.tsx";
import { Arrow, NameTag, inkOf } from "./cursors.tsx";
import type { Desk, Hand } from "./types.ts";
import "./cursors.css";
import "./island.css";

/** What this page may ask of the app: `island.rs` knows these and nothing else. */
type Tell = { do: "ready" } | { do: "rect"; at: [number, number, number, number] | null } | { do: "answer"; id: number; yes: boolean; always: boolean } | { do: "stop" | "carryOn" | "quiet" } | { do: "open"; thread: string };
declare global { interface Window { ipc?: { postMessage(m: string): void }; desk?: (d: Desk) => void; seen?: (s: Record<string, boolean>) => void } }
const tell = (t: Tell) => window.ipc?.postMessage(JSON.stringify(t));

/** Where this screen begins, counted from the top left of the main one, which has the island. */
const q = new URLSearchParams(location.search), LEFT = Number(q.get("x") ?? 0), TOP = Number(q.get("y") ?? 0), MAIN = q.get("main") !== "0";
const PACE = { slow: "1.05s", even: ".6s", fast: ".16s" };

/** The last place it was at counts while it looks around or waits. */
/** `gone` once it has let go of everything, `away` while the user can’t see the app it’s in. */
type Shown = Hand & { gone?: boolean; away?: boolean };
function Cursor({ h }: { h: Shown }) {
  const [at, setAt] = useState<[number, number] | null>(null), seen = useRef(false);
  useEffect(() => {
    if (!h.at) return;
    if (seen.current) return setAt(h.at);
    // It comes out of the island.
    seen.current = true;
    setAt([innerWidth / 2 + LEFT, 30]);
    const id = requestAnimationFrame(() => requestAnimationFrame(() => setAt(h.at)));
    return () => cancelAnimationFrame(id);
  }, [h.at?.[0], h.at?.[1]]);
  if (!at) return null;
  const still = h.state === "waiting" || h.state === "held";
  return <div className="cx" style={{ transform: `translateX(${at[0] - LEFT}px)`, opacity: h.gone || h.away ? 0 : still ? .55 : 1 }}><div className="cy" style={{ transform: `translateY(${at[1] - TOP}px)` }}>
    {h.hits > 0 && <span key={`r${h.hits}`} className="ring" style={{ borderColor: inkOf(h.agent) }} />}
    <span key={`t${h.hits}`} className={`tip ${h.hits ? "hit" : ""}`}><Arrow agent={h.agent} /></span><NameTag agent={h.agent} name={h.agentName} />
  </div></div>;
}

const Stop = () => <button type="button" className="stop" aria-label="Stop every agent" title="Stop every agent (Esc twice)" onClick={() => tell({ do: "stop" })}><i /></button>;
/** Where it is, for when its app is behind others or on another desktop. */
const Where = ({ h }: { h: Shown }) => h.away && h.app ? <span className="where">{h.app}</span> : null;
const Name = ({ h }: { h: { agent: string; agentName: string } }) => <b style={{ color: inkOf(h.agent) }}>{h.agentName}</b>;
const Pill = ({ children, on, go }: { children: ReactNode; on?: boolean; go: () => void }) => <button type="button" className={`pill ${on ? "on" : ""}`} onClick={go}>{children}</button>;
const CarryOn = () => <Pill on go={() => tell({ do: "carryOn" })}>Carry on</Pill>;

interface Thought { n: number; agent: string; agentName: string; says: string }
/** It can come up right where the user is about to click, so for a moment that doesn't count as an answer. */
function Ask({ a }: { a: NonNullable<Desk["ask"]> }) {
  const since = useRef(performance.now());
  const say = (yes: boolean, always = false) => () => { if (performance.now() - since.current > 600) tell({ do: "answer", id: a.id, yes, always }); };
  return <div className="ask" role="alertdialog" aria-label={a.title}>
    <div className="top"><span className="arrows"><Arrow agent={a.agent} size={17} /></span><Stop /></div>
    <h2>{a.title}</h2>{a.text && <p>{a.text}</p>}
    <div className="does"><Pill go={say(false)}>Not now</Pill>{a.always && <Pill go={say(true, true)}>Always allow</Pill>}<Pill on go={say(true)}>{a.yes}</Pill></div>
  </div>;
}

/** What the island shows now, and a name for that so it knows when it's something else. */
function face(d: Desk & { hands: Shown[] }, all: Thought[] | null, flip: () => void): [string, ReactNode] | null {
  const held = d.hands.some((h) => h.state === "held"), end = d.end;
  if (d.ask) return [`ask ${d.ask.id}`, <Ask a={d.ask} />];
  if (d.hands.length > 0 && all) return ["all", <div className="lanes">
    <div className="top"><button type="button" onClick={flip} style={{ fontWeight: 550 }}>What they’ve been thinking</button><span className="right">{held && <CarryOn />}<Stop /></span></div>
    <button type="button" onClick={flip} style={{ width: "100%" }}><ul>{all.slice(-8).map((t) => <li key={t.n} className="lane"><Arrow agent={t.agent} size={17} /><Name h={t} /><span className="cut">{t.says}</span></li>)}</ul></button>
  </div>];
  if (d.hands.length > 1) return ["lanes", <div className="lanes">
    <div className="top"><button type="button" onClick={flip} style={{ fontWeight: 550 }}>{d.hands.length} agents</button><span className="right">{held && <CarryOn />}<Stop /></span></div>
    <ul>{d.hands.slice(0, 6).map((h) => <li key={h.thread}><button type="button" className="lane" style={{ width: "100%" }} title="Open this thread" onClick={() => tell({ do: "open", thread: h.thread })}><Arrow agent={h.agent} size={17} /><Name h={h} /><span className="cut">{h.says}</span><Where h={h} /></button></li>)}</ul>
  </div>];
  const h = d.hands[0];
  if (h) return ["one", <div className="say">
    <div className="top"><span className="arrows"><Arrow agent={h.agent} size={17} /></span><span className="right">{held && <CarryOn />}<Stop /></span></div>
    <button type="button" className="mid" title="Show what it’s been thinking" onClick={flip}><Name h={h} /><span className="cut">{h.says}</span><Where h={h} /></button>
  </div>];
  if (end?.how === "done") return ["done", <div className="say">
    <div className="top"><span className={end.ok ? "good" : "bad"}><Icon name={end.ok ? "check" : "triangle-alert"} size={17} weight={2.2} /></span><Pill on go={() => { tell({ do: "open", thread: end.thread }); tell({ do: "quiet" }); }}>Review</Pill></div>
    <div className="mid"><span className="cut">{end.text}</span></div>
  </div>];
  if (end) return ["stopped", <div className="say"><div className="top"><i className="still" /><CarryOn /></div><div className="mid">Stopped. Nothing else will change.</div></div>];
  return null;
}

/** Hangs from the top of the screen, and grows to fit whatever it says. */
function Isle({ d }: { d: Desk & { hands: Shown[] } }) {
  const [open, setOpen] = useState(false), thoughts = useRef<Thought[]>([]), box = useRef<HTMLDivElement>(null), inner = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState<[number, number]>([200, 0]), shown = useRef<[string, ReactNode] | null>(null);
  const [old, setOld] = useState<{ n: number; node: ReactNode } | null>(null);
  for (const h of d.hands) { const last = thoughts.current.findLast((t) => t.agent === h.agent); if (last?.says !== h.says) thoughts.current = [...thoughts.current.slice(-30), { n: (thoughts.current.at(-1)?.n ?? 0) + 1, agent: h.agent, agentName: h.agentName, says: h.says }]; }
  const busy = d.hands.length > 0;
  useEffect(() => { if (!busy) { setOpen(false); thoughts.current = []; } }, [busy]);
  const flip = useCallback(() => setOpen((o) => !o), []);
  const now = face(d, open ? thoughts.current : null, flip), key = now?.[0] ?? "";
  useLayoutEffect(() => {
    const before = shown.current;
    shown.current = now;
    if (before && now && before[0] !== now[0]) setOld((o) => ({ n: (o?.n ?? 0) + 1, node: before[1] }));
  });
  // Only what's there now counts for the size.
  useLayoutEffect(() => {
    const el = inner.current;
    if (!el) return;
    const fit = () => setSize([el.offsetWidth, el.offsetHeight]);
    fit();
    const see = new ResizeObserver(fit);
    see.observe(el);
    return () => see.disconnect();
  }, [key]);
  const [w, h] = size;
  // The app lets every click through, except on the island.
  useEffect(() => tell({ do: "rect", at: now ? [innerWidth / 2 - w / 2, 0, w, h] : null }), [!now, w, h]);
  return <div ref={box} className={`isle ${now ? "" : "gone"}`} role="status" aria-label="Orson" style={{ width: w, height: h }}>
    {old && now && <div key={`old${old.n}`} className="face1 old" aria-hidden="true" onAnimationEnd={() => setOld(null)}>{old.node}</div>}
    <div key={key} ref={inner} className="face1">{(now ?? shown.current)?.[1]}</div>
  </div>;
}

function Page() {
  const [d, setD] = useState<Desk>({ hands: [], ask: null, end: null, pace: "even" });
  // A cursor fades where it was before it's taken away.
  const [cursors, setCursors] = useState<Shown[]>([]), [seen, setSeen] = useState<Record<string, boolean>>({});
  const away = (h: Shown): Shown => ({ ...h, away: seen[h.thread] === false });
  useEffect(() => { window.desk = setD; window.seen = setSeen; tell({ do: "ready" }); }, []);
  useEffect(() => {
    setCursors((c) => [...d.hands, ...c.filter((o) => !d.hands.some((h) => h.thread === o.thread)).map((o) => ({ ...o, gone: true }))].sort((a, b) => a.thread.localeCompare(b.thread)));
    const id = setTimeout(() => setCursors((c) => c.filter((h) => !h.gone)), 500);
    return () => clearTimeout(id);
  }, [d]);
  return <div style={{ "--pace": PACE[d.pace], height: "100%" } as CSSProperties}>{cursors.map((h) => <Cursor key={h.thread} h={away(h)} />)}{MAIN && <Isle d={{ ...d, hands: d.hands.map(away) }} />}</div>;
}
createRoot(document.getElementById("root")!).render(<StrictMode><Page /></StrictMode>);
