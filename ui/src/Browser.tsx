import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { call, hasPages, inApp, openUrl, pages, type PageNow } from "./api.ts";
import { Term, forgetTerm, hasTerm } from "./Beside.tsx";
import { Button, Icon, Tap, covers } from "./bits.tsx";
import { go, setTab, use } from "./store.ts";
import type { Site, Sites, Thread } from "./types.ts";

/** What someone types, as an address. A number is a port on this computer. */
export function toUrl(text: string): string | null {
  const t = text.trim(), local = /^(localhost|[\w-]+\.(local|localhost|test)|\d+\.\d+\.\d+\.\d+|\[[\da-f:]+\])(:\d+)?([/?#]|$)/i;
  const url = /^\d{2,5}$/.test(t) ? `http://localhost:${t}` : /^https?:\/\//i.test(t) ? t : local.test(t) ? `http://${t}` : /^[^\s/@:]+\.[^\s/@:]+(:\d+)?([/?#]|$)/.test(t) ? `https://${t}` : "";
  try { return new URL(url).href; } catch { return null; }
}
/** The part of an address that says where you are. */
const short = (url: string) => url.replace(/^https?:\/\/(www\.)?/, "").replace(/\/$/, "");
const at = (s: Site) => `http://localhost:${s.port}/`;
/** Off the Mac, the window can't show pages yet. They open in the browser people have. */
const outside = inApp && !hasPages;
const SIZES = [["smartphone", "Phone", 390], ["tablet", "Tablet", 820], ["monitor", "Desktop", 1280]] as const;

/** What each thread's page was last sent to, so it's still where it was when someone comes back to it. */
const opened = new Map<string, string>();

/** A browser for what a thread makes. In the app the page itself is a separate view that the window lays over `slot`. */
export function Browser({ t }: { t: Thread }) {
  const tab = use((s) => s.tabs[t.id]), url = tab?.url ?? "", wide = tab?.wide ?? null, project = use((s) => s.projects[t.projectId]);
  const side = use((s) => s.side), term = `${t.id}:site`;
  const [now, setNow] = useState<PageNow | null>(null), [sites, setSites] = useState<Sites | null>(null);
  const [text, setText] = useState(short(url)), [typing, setTyping] = useState(false), [error, setError] = useState("");
  /** What the project's server prints, instead of the page. */
  const [log, setLog] = useState(false), [run, setRun] = useState(0), [waiting, setWaiting] = useState<number[] | null>(null);
  const slot = useRef<HTMLDivElement>(null), field = useRef<HTMLInputElement>(null);
  const failed = !!now?.failed, page = !!url && !typing && !log && !failed;

  const look = useCallback(() => call<Sites>("sites", { thread: t.id }).then((s) => { setSites(s); return s; }, () => null), [t.id]);
  const show = (to: string) => { if (outside) { setError(""); setWaiting(null); return void openUrl(to); } setError(""); setTyping(false); setLog(false); setWaiting(null); opened.delete(t.id); setNow(null); setTab(t.id, { url: to }); setText(short(to)); };
  const start = () => { forgetTerm(term); setError(""); setTyping(false); setRun((n) => n + 1); setWaiting(sites?.running.filter((s) => s.own).map((s) => s.port) ?? []); setLog(true); };

  // Keep up with what's running, more closely while the list is on screen or something is starting.
  const close = !page || !!waiting;
  useEffect(() => {
    let over = false, timer = 0;
    const again = async () => { await look(); if (!over) timer = window.setTimeout(again, close ? 1200 : 5000); };
    void again();
    const ended = (e: Event) => { if ((e as CustomEvent).detail === term) { setWaiting(null); void look(); } };
    addEventListener("orson-term-closed", ended);
    return () => { over = true; clearTimeout(timer); removeEventListener("orson-term-closed", ended); };
  }, [look, close, term]);
  // Once it's up, go there.
  useEffect(() => { const up = waiting && sites?.running.find((s) => s.own && !waiting.includes(s.port)); if (up) show(at(up)); }, [sites, waiting]);

  // The page goes where the slot is, unless something else has to be seen there.
  const put = useCallback(() => {
    const r = slot.current?.getBoundingClientRect();
    if (!hasPages || !url) return;
    if (!page || !r?.width) return void pages.place(t.id, null).catch(() => {});
    // It would lag behind the panel while that slides.
    const hidden = innerWidth <= 780 && side || r.right > innerWidth || !!slot.current?.closest(".away") || [...covers].some((c) => { const o = c.getBoundingClientRect(); return o.width > 0 && o.left < r.right && o.right > r.left && o.top < r.bottom && o.bottom > r.top; });
    const place = { x: r.x, y: r.y, width: r.width, height: r.height, scale: wide ? Math.min(1, r.width / wide) : 1 };
    const bad = (e: unknown) => setError(String(e));
    if (opened.get(t.id) !== url) { opened.set(t.id, url); void pages.open(t.id, url, place).catch(bad); if (!hidden) return; }
    void pages.place(t.id, hidden ? null : place).catch(bad);
  }, [t.id, url, page, wide, side]);
  useLayoutEffect(() => {
    put();
    let next = 0;
    const soon = () => { cancelAnimationFrame(next); next = requestAnimationFrame(put); };
    const size = new ResizeObserver(soon);
    if (slot.current) size.observe(slot.current);
    // The panel slides in on small windows, so where it ends up only shows afterwards.
    addEventListener("resize", soon); addEventListener("transitionend", soon); addEventListener("orson-covers", put);
    return () => { cancelAnimationFrame(next); size.disconnect(); removeEventListener("resize", soon); removeEventListener("transitionend", soon); removeEventListener("orson-covers", put); };
  }, [put]);
  useEffect(() => () => { if (hasPages) void pages.place(t.id, null); }, [t.id]);

  // Pages change without telling anyone, so ask.
  useEffect(() => {
    if (!hasPages || !url) return;
    let over = false, timer = 0;
    const again = async () => {
      const n = await pages.now(t.id).catch(() => null);
      if (over) return;
      // Only a few pages are kept, so this one may be gone.
      if (!n) { opened.delete(t.id); put(); } else setNow((o) => o && JSON.stringify(o) === JSON.stringify(n) ? o : n);
      timer = window.setTimeout(again, n?.loading || !n && page ? 200 : 700);
    };
    void again();
    return () => { over = true; clearTimeout(timer); };
  }, [t.id, url, page, put]);
  const where = now?.url && now.url !== "about:blank" ? now.url : url;
  useEffect(() => { if (!typing) setText(short(where)); }, [where, typing]);

  const reload = () => { setError(""); if (hasPages) { setNow((n) => n && { ...n, failed: false, loading: true }); void pages.go(t.id, "reload"); } else setRun((n) => n + 1); };
  useEffect(() => {
    const type = () => { setLog(false); field.current?.focus(); field.current?.select(); }, again = () => { if (url) reload(); };
    addEventListener("orson-address", type); addEventListener("orson-reload", again);
    return () => { removeEventListener("orson-address", type); removeEventListener("orson-reload", again); };
  });
  useEffect(() => { if (!url) field.current?.focus({ preventScroll: true }); }, []);

  const own = sites?.running.filter((s) => s.own) ?? [], others = sites?.running.filter((s) => !s.own) ?? [], ready = t.ready || t.place === "here";
  const site = (s: Site) => <button type="button" className="row site" key={s.port} onMouseDown={(e) => e.preventDefault()} onClick={() => show(at(s))}><Icon name="globe" /><span className="n">localhost:{s.port}</span><span className="cut grow t3">{s.program}{!s.own && ` in ${s.folder}`}</span></button>;
  return <div className="web">
    <form className="web-bar" onSubmit={(e) => { e.preventDefault(); const to = toUrl(text); if (to) { show(to); field.current?.blur(); } else setError("Type a web address, or a port like 3000."); }}>
      {hasPages && <><Tap icon="arrow-left" label="Back" disabled={!now?.back} onClick={() => void pages.go(t.id, "back")} /><Tap icon="arrow-right" label="Forward" disabled={!now?.forward} onClick={() => void pages.go(t.id, "forward")} /></>}
      {now?.loading ? <Tap icon="x" label="Stop loading" onClick={() => void pages.go(t.id, "stop")} /> : !outside && <Tap icon="rotate-cw" size={15} label="Reload" disabled={!url} onClick={reload} />}
      <input ref={field} className={`fld ${now?.loading && page ? "busy" : ""}`} type="text" inputMode="url" aria-label="Address" placeholder="Address or port" spellCheck={false} autoComplete="off" title={now?.title || undefined} value={text}
        onFocus={(e) => { setTyping(true); setText(where); requestAnimationFrame(() => e.target.select()); }} onChange={(e) => { setText(e.target.value); setError(""); }} onBlur={() => { setTyping(false); setError(""); }}
        onKeyDown={(e) => { if (e.key === "Escape") { e.stopPropagation(); e.currentTarget.blur(); } }} />
      {!outside && SIZES.map(([icon, name, w]) => <Tap key={icon} className="wide" icon={icon} label={`${name} width`} aria-pressed={wide === w} disabled={!url} onClick={() => setTab(t.id, { wide: wide === w ? null : w })} />)}
      {(sites?.on || log) && <Tap icon="terminal" label="What your project prints" aria-pressed={log} onClick={() => setLog(!log)} />}
      {!outside && <Tap icon="external-link" size={15} label="Open in your browser" disabled={!url} onClick={() => void openUrl(where)} />}
    </form>
    {error && <p className="web-note no" role="alert">{error}</p>}
    {log ? <><div className="web-note line"><code className="cut">{sites?.start}</code><span className={`grow ${waiting && sites?.on ? "wave" : "t3"}`}>{waiting ? "Starting" : sites?.on ? "" : "Stopped"}</span>
        {sites?.on ? <Button kind="solid" onClick={() => void call("termClose", { id: term })}>Stop</Button> : !waiting && <Button kind="solid" onClick={start}>Start again</Button>}</div>
        {(sites?.on || waiting || hasTerm(term)) && <Term key={run} id={term} open={(cols, rows) => call("serve", { thread: t.id, cols, rows })} />}</>
      : page ? <div className="web-page"><div ref={slot} style={wide ? { maxWidth: wide } : undefined}>{!hasPages && !inApp && <iframe key={run} title="Page" src={url} style={{ width: "100%", height: "100%", border: 0, borderRadius: 8, background: "#fff" }} />}</div></div>
      : <div className="web-start">
        {failed && !typing && <section><h2>Couldn’t open {short(url)}</h2><p className="t3">{/^https?:\/\/(localhost|127\.|\[::1\])/.test(url) ? "Nothing is answering there. Is it still running?" : "Check the address and your connection."}</p><Button kind="solid" onClick={reload}>Try again</Button></section>}
        {own.length > 0 && <section><h2>This thread</h2>{own.map(site)}</section>}
        {sites && !sites.on && !own.length && (sites.start && ready ? <section><h2>This thread</h2><p className="t3">{outside ? "Start this thread’s copy and open it in your browser." : "Start this thread’s copy and look at it here."}{t.access !== "full" && " It runs in the sandbox."}</p><div className="line"><Button kind="inv" onMouseDown={(e) => e.preventDefault()} onClick={start}>Start</Button><code className="cut">{sites.start}</code></div></section>
          : project && ready && <section><h2>This thread</h2><p className="t3">Orson doesn’t know how to start this project.</p><Button kind="solid" onMouseDown={(e) => e.preventDefault()} onClick={() => go({ kind: "project", id: project.id })}>Set a start command</Button></section>)}
        {others.length > 0 && <section><h2>Also running on this computer</h2>{others.map(site)}</section>}
      </div>}
  </div>;
}
