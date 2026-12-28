import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import type { AgentInfo, Need, Thread } from "./types.ts";

/** Lucide icons (ISC license) and the agents' own logos. */
const load = (files: Record<string, string>) => Object.fromEntries(Object.entries(files).map(([path, svg]) => {
  const from = svg.indexOf(">", svg.indexOf("<svg")) + 1;
  return [path.slice(path.lastIndexOf("/") + 1, -4), svg.slice(from, svg.lastIndexOf("</svg>")).replace(/<title>.*?<\/title>/, "")];
}));
const ICONS = load(import.meta.glob<string>("./icons/*.svg", { query: "?raw", import: "default", eager: true }));
const LOGOS = load(import.meta.glob<string>("./logos/*.svg", { query: "?raw", import: "default", eager: true }));

// These come with the app, so putting them in as they are is safe.
export const Icon = ({ name, size = 16, weight = 1.6, className, label }: { name: string; size?: number; weight?: number; className?: string; label?: string }) =>
  <svg className={className} width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={weight} strokeLinecap="round" strokeLinejoin="round" {...(label ? { role: "img", "aria-label": label } : { "aria-hidden": true })} dangerouslySetInnerHTML={{ __html: ICONS[name] ?? "" }} />;
export const Logo = ({ agent, size = 15, className }: { agent: string; size?: number; className?: string }) => {
  const own = LOGOS[agent === "local" ? "ollama" : agent];
  return own ? <svg className={className} width={size} height={size} viewBox="0 0 24 24" fill="currentColor" fillRule="evenodd" aria-hidden="true" dangerouslySetInnerHTML={{ __html: own }} /> : <Icon name="bot" size={size} className={className} />;
};
/** A logo on a small tile, for where an agent is the subject. */
export const Face = ({ agent, icon, big, dim }: { agent?: string; icon?: string; big?: boolean; dim?: boolean }) =>
  <span className={`face ${big ? "big-face" : ""} ${dim ? "dim" : ""}`}>{icon ? <Icon name={icon} size={big ? 17 : 14} /> : agent && <Logo agent={agent} size={big ? 17 : 13} />}</span>;
export const Ring = ({ size = 14 }: { size?: number }) =>
  <svg className="spin" role="img" aria-label="Working" width={size} height={size} viewBox="0 0 16 16" fill="none" strokeWidth="1.8" strokeLinecap="round"><circle cx="8" cy="8" r="6" stroke="var(--trk)" /><path d="M8 2a6 6 0 0 1 6 6" stroke="var(--live)" /></svg>;
export const Turner = ({ open, size = 14 }: { open: boolean; size?: number }) => <Icon name="chevron-right" size={size} className={`turned ${open ? "yes" : ""}`} />;

type Press = React.ButtonHTMLAttributes<HTMLButtonElement>;
/** A button that's only an icon. */
export const Tap = ({ icon, label, size = 16, className = "", ...rest }: { icon: string; label: string; size?: number } & Press) =>
  <button type="button" className={`b i ${className}`} aria-label={label} title={label} {...rest}><Icon name={icon} size={size} /></button>;
export const Button = ({ kind = "", icon, className = "", children, ...rest }: { kind?: "" | "solid" | "inv"; icon?: string } & Press) =>
  <button type="button" className={`b ${kind} ${className}`} {...rest}>{icon && <Icon name={icon} size={14} />}{children}</button>;

/** What's on top of the interface right now. Pages in Orson's browser would cover it, so they step aside. */
export const covers = new Set<HTMLElement>();
function useCover(ref: React.RefObject<HTMLElement | null>, on = true, moved?: unknown) {
  useLayoutEffect(() => {
    const el = ref.current;
    if (!on || !el) return;
    covers.add(el); dispatchEvent(new Event("orson-covers"));
    return () => { covers.delete(el); dispatchEvent(new Event("orson-covers")); };
  }, [on, moved]);
}
/** A button that opens something next to itself. */
export function Menu({ button, children, className = "b", label, up = false, right = false, at, onClose }: { button?: ReactNode; children: (close: () => void) => ReactNode; className?: string; label: string; up?: boolean; right?: boolean; /** Open here right away, without a button. */ at?: { x: number; y: number }; onClose?: () => void }) {
  const [open, setOpen] = useState(!!at);
  const [place, setPlace] = useState<React.CSSProperties>({ opacity: 0 });
  const own = useRef<HTMLButtonElement>(null), pop = useRef<HTMLDivElement>(null);
  const close = (back = true) => { setOpen(false); setPlace({ opacity: 0 }); if (back) own.current?.focus({ preventScroll: true }); onClose?.(); };
  useLayoutEffect(() => {
    if (!open || !pop.current) return;
    const b = own.current?.getBoundingClientRect() ?? { left: at!.x, right: at!.x, top: at!.y, bottom: at!.y }, // Its real size: it's still growing.
      p = { width: pop.current.offsetWidth, height: pop.current.offsetHeight }, gap = own.current ? 6 : 0;
    const over = b.top - gap - 8, under = innerHeight - b.bottom - gap - 8;
    const above = up ? over >= p.height || over > under : under < p.height && over > under;
    const left = Math.max(8, Math.min(right ? b.right - p.width : b.left, innerWidth - p.width - 8));
    const from = { "--from": `${right ? "100%" : "0"} ${above ? "100%" : "0"}` } as React.CSSProperties;
    setPlace(above ? { left, bottom: innerHeight - b.top + gap, maxHeight: over, ...from } : { left, top: b.bottom + gap, maxHeight: under, ...from });
    (pop.current.querySelector<HTMLElement>("[data-first]") ?? pop.current).focus({ preventScroll: true });
  }, [open]);
  useEffect(() => {
    if (!open) return;
    const away = (e: Event) => { if (!pop.current?.contains(e.target as Node) && !own.current?.contains(e.target as Node)) close(false); };
    addEventListener("pointerdown", away); addEventListener("blur", away); addEventListener("resize", away);
    return () => { removeEventListener("pointerdown", away); removeEventListener("blur", away); removeEventListener("resize", away); };
  }, [open]);
  useCover(pop, open, place);
  return <>
    {!at && <button type="button" ref={own} className={className} aria-haspopup="true" aria-expanded={open} aria-label={label} title={label} onClick={() => open ? close() : setOpen(true)}>{button}</button>}
    {open && createPortal(<div className="pop in" ref={pop} style={place} tabIndex={-1} role="group" aria-label={label} onKeyDown={(e) => { if (e.key === "Escape") { e.stopPropagation(); close(); } else arrows(e, pop.current!); }}>{children(close)}</div>, document.body)}
  </>;
}
/** Move through a list of buttons with the arrow keys. */
export function arrows(e: React.KeyboardEvent, box: HTMLElement) {
  if (e.key !== "ArrowDown" && e.key !== "ArrowUp" || (e.target as HTMLElement).matches("input, textarea")) return;
  const items = [...box.querySelectorAll<HTMLElement>("button:not(:disabled)")], i = items.indexOf(document.activeElement as HTMLElement);
  items[(i + (e.key === "ArrowDown" ? 1 : i < 0 ? 0 : -1) + items.length) % items.length]?.focus();
  e.preventDefault();
}
export const Row = ({ icon, on, children, end, className = "", ...rest }: { icon?: string; on?: boolean; end?: ReactNode } & Press) =>
  <button type="button" className={`row ${on ? "on" : ""} ${className}`} {...rest}>{icon && <Icon name={icon} />}<span className="cut grow">{children}</span>{end}</button>;
/** One of a few choices, with what it means. */
export const Option = ({ on, title, children, icon, onClick }: { on?: boolean; title: string; children: ReactNode; icon?: string; onClick: () => void }) =>
  <button type="button" className="opt" {...(icon ? {} : { role: "radio", "aria-checked": !!on })} onClick={onClick}>{icon ? <Icon name={icon} /> : <i />}<span><b>{title}</b>{children}</span></button>;

export function Segs<T extends string | number | null>({ label, value, options, onPick }: { label: string; value: T; options: [T, string, boolean?][]; onPick: (v: T) => void }) {
  return <div className="segs" role="group" aria-label={label}>{options.map(([v, name, off]) => <button type="button" key={name} className="b" aria-pressed={v === value} disabled={off} onClick={() => onPick(v)}>{name}</button>)}</div>;
}
export const Switch = ({ label, on, onFlip }: { label: string; on: boolean; onFlip: (on: boolean) => void }) => <button type="button" className="sw" role="switch" aria-label={label} aria-checked={on} onClick={() => onFlip(!on)} />;
/** Saves when you're done with it, not at every letter. */
export function Field({ label, value, onSave, mono = true, placeholder }: { label: string; value: string; onSave: (v: string) => void; mono?: boolean; placeholder?: string }) {
  const [text, setText] = useState(value);
  useEffect(() => setText(value), [value]);
  const done = () => { if (text.trim() !== value) onSave(text.trim()); };
  return <input type="text" className={`fld ${mono ? "m" : ""}`} aria-label={label} placeholder={placeholder} spellCheck={false} value={text} onChange={(e) => setText(e.target.value)} onBlur={done} onKeyDown={(e) => { if (e.key === "Enter") e.currentTarget.blur(); if (e.key === "Escape") { e.stopPropagation(); setText(value); } }} />;
}
/** Whether the light version is showing, going by the choice or the system. */
export function useLight(theme: "system" | "dark" | "light") {
  const [light, setLight] = useState(() => matchMedia("(prefers-color-scheme: light)").matches);
  useEffect(() => { const m = matchMedia("(prefers-color-scheme: light)"), see = () => setLight(m.matches); m.addEventListener("change", see); return () => m.removeEventListener("change", see); }, []);
  return theme === "system" ? light : theme === "light";
}
export const Setting = ({ title, hint, children }: { title: string; hint?: ReactNode; children: ReactNode }) => <div className="set"><div>{title}{hint && <p>{hint}</p>}</div>{children}</div>;

/** A sheet on top of everything. The browser keeps the keyboard inside it. */
export function Sheet({ label, width, onClose, children }: { label: string; width: number; onClose: () => void; children: ReactNode }) {
  const ref = useRef<HTMLDialogElement>(null);
  // Before anything inside asks for the keyboard.
  useLayoutEffect(() => { ref.current?.showModal(); (ref.current?.querySelector<HTMLElement>("[data-first]") ?? ref.current)?.focus(); }, []);
  useCover(ref);
  return <dialog ref={ref} className="over" aria-label={label} onCancel={(e) => { e.preventDefault(); onClose(); }} onPointerDown={(e) => { if (e.target === ref.current) onClose(); }} onKeyDown={(e) => { if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) ref.current?.querySelector<HTMLButtonElement>("footer .inv:not(:disabled)")?.click(); if (e.key === "Escape") e.stopPropagation(); }}>
    <div className="panel in" style={{ maxWidth: width }}>{children}</div>
  </dialog>;
}

export const bytes = (n: number) => n >= 1e9 ? `${(n / 1e9).toFixed(1)} GB` : `${Math.round(n / 1e6)} MB`;
export const count = (n: number) => n >= 1e6 ? `${(n / 1e6).toFixed(1)}M` : n >= 1e4 ? `${Math.round(n / 1e3)}k` : n >= 1e3 ? `${(n / 1e3).toFixed(1)}k` : String(n);
export const span = (ms: number) => { const s = Math.max(0, Math.round(ms / 1000)); return s < 60 ? `${s}s` : s < 3600 ? `${Math.floor(s / 60)}m ${s % 60}s` : `${Math.floor(s / 3600)}h ${Math.floor(s / 60) % 60}m`; };
export const clock = (ms: number) => { const s = Math.max(0, Math.round(ms / 1000)); return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`; };
export const ago = (t: number) => { const m = (Date.now() - t) / 60_000; return m < 1 ? "now" : m < 60 ? `${Math.floor(m)}m` : m < 1440 ? `${Math.floor(m / 60)}h` : `${Math.floor(m / 1440)}d`; };
export const plural = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"}`;
export const shortModel = (m: string) => /^[a-z]+$/.test(m) ? m[0]!.toUpperCase() + m.slice(1) : m.slice(m.lastIndexOf("/") + 1);
/** What to call a model that did something. A short name like `opus` stays one: it may have been another version then. */
export const modelName = (agents: AgentInfo[] | undefined, agent: string, model: string) => { const x = agents?.find((a) => a.id === agent)?.about[model]; return x && !x.is ? x.name : shortModel(model); };
export const tilde = (path: string) => path.replace(/^\/(?:Users|home)\/[^/]+/, "~");
export const NEED: Record<Need, [string, string]> = { install: ["Install", "Installing"], signIn: ["Sign in", "Signing in"], update: ["Update", "Updating"], start: ["Start", "Starting"] };
export const added = (files: { added: number }[]) => files.reduce((n, f) => n + f.added, 0);
export const removed = (files: { removed: number }[]) => files.reduce((n, f) => n + f.removed, 0);
export const Stat = ({ files }: { files: { added: number; removed: number }[] }) => <span className="stat"><span className="ok">+{added(files)}</span><span className="no">−{removed(files)}</span></span>;
export const team = (t: Thread) => t.team.length > 0;

/** Re-render every second while something is running. */
export function useTick(on: boolean) {
  const [, tick] = useState(0);
  useEffect(() => { if (!on) return; const t = setInterval(() => tick((n) => n + 1), 1000); return () => clearInterval(t); }, [on]);
}
/** For something that slides in and out. It's `here` until it's gone from view, and `on` while it belongs there. */
export function useSlide(open: boolean) {
  const [here, setHere] = useState(open), [on, setOn] = useState(open);
  useLayoutEffect(() => {
    // Asking for the size makes the browser notice where it starts from.
    if (open) { setHere(true); void document.body.offsetWidth; setOn(true); return; }
    setOn(false); dispatchEvent(new Event("orson-covers"));
    const t = setTimeout(() => setHere(false), 400);
    return () => clearTimeout(t);
  }, [open]);
  return { here: here || open, on: on && open };
}
/** News that goes away by itself. */
export function Toast({ bad, text, onClose }: { bad: boolean; text: string; onClose: () => void }) {
  const ref = useRef<HTMLDivElement>(null);
  useCover(ref, true, text);
  return <div className="toast in" ref={ref} role={bad ? "alert" : "status"}><Icon name={bad ? "circle-x" : "check"} size={15} weight={1.8} className={bad ? "no" : "ok"} /><p className="sel">{text}</p><Tap icon="x" size={14} label="Dismiss" onClick={onClose} /></div>;
}
