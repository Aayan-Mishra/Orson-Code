import { FitAddon } from "@xterm/addon-fit";
import { WebglAddon } from "@xterm/addon-webgl";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { useEffect, useRef, useState } from "react";
import { call, inTurn, openUrl } from "./api.ts";
import { Icon, Logo, Menu, Row, Stat, Tap } from "./bits.tsx";
import { Browser } from "./Browser.tsx";
import { FileDiff, parseDiff, type DiffFile } from "./Diff.tsx";
import { get, lastTurn, onTerm, openLink, setPanel, use } from "./store.ts";
import { Tree } from "./Tree.tsx";
import type { Thread } from "./types.ts";

function Changes({ t, turn }: { t: Thread; turn: number | null }) {
  const wrap = use((s) => s.settings.wrap), file = use((s) => s.panel.file), list = useRef<HTMLDivElement>(null);
  const [found, setFound] = useState<{ turn: number | null; files: DiffFile[] } | null>(null), files = found?.files;
  const [error, setError] = useState("");
  const of = turn === null ? `${t.commit} ${t.joins.length}` : t.turns.find((x) => x.n === turn)?.after;
  useEffect(() => {
    let old = false;
    call<string>("diff", { thread: t.id, turn }).then((d) => { if (!old) { setFound({ turn, files: parseDiff(d) }); setError(""); } }, (e: Error) => { if (!old) setError(e.message); });
    return () => { old = true; };
  }, [t.id, turn, of]);
  useEffect(() => {
    if (!file || found?.turn !== turn) return;
    list.current?.querySelector(`[data-path="${CSS.escape(file)}"]`)?.scrollIntoView({ block: "start" });
    setPanel({ file: null });
  }, [file, found, turn]);
  if (error) return <p className="empty">{error}</p>;
  if (!files) return null;
  if (!files.length) return <p className="empty">{t.status === "idle" ? "Nothing has changed." : "Changes show up here as soon as the agent is done."}</p>;
  return <div ref={list} className={`diff ${wrap ? "" : "flat"}`}>{files.map((f) => <FileDiff key={f.path} f={f} />)}</div>;
}

const css = (v: string) => getComputedStyle(document.documentElement).getPropertyValue(v).trim();
interface Live { term: Terminal; fit: FitAddon; el: HTMLElement }
/** Terminals keep going while something else is on screen. */
const terms = new Map<string, Live>();
onTerm((p) => {
  if (p.type === "term") terms.get(p.id)?.term.write(p.data);
  if (p.type !== "termClosed") return;
  // What a setup or a project's own server said last is still worth reading.
  if (!p.id.startsWith("setup:") && !(p.id.endsWith(":site") && get().threads[p.id.slice(0, -5)])) forgetTerm(p.id);
  window.dispatchEvent(new CustomEvent("orson-term-closed", { detail: p.id }));
});
const colors = () => {
  const light = document.documentElement.dataset.theme === "light";
  return { background: "#00000000", foreground: css("--t1"), cursor: css("--t2"), cursorAccent: css("--sheet"), selectionBackground: light ? "#0000001f" : "#ffffff2e", red: css("--no"), green: css("--ok"), yellow: css("--live"), blue: css("--fn"), magenta: css("--kw"), cyan: css("--ty"), black: light ? "#1a1a1a" : "#5b5b5f", white: light ? "#6b6b6b" : "#d6d6d6",
    brightRed: css("--no"), brightGreen: css("--ok"), brightYellow: css("--live"), brightBlue: css("--fn"), brightMagenta: css("--kw"), brightCyan: css("--ty"), brightBlack: css("--t3"), brightWhite: css("--t1") };
};
export const hasTerm = (id: string) => terms.has(id);
export function forgetTerm(id: string) { terms.get(id)?.term.dispose(); terms.delete(id); }
export function Term({ id, open }: { id: string; open: (cols: number, rows: number) => Promise<unknown> }) {
  const at = useRef<HTMLDivElement>(null);
  const theme = use((s) => s.settings.theme), look = use((s) => s.settings.look);
  const [again, setAgain] = useState(0), [error, setError] = useState("");
  useEffect(() => {
    const own = terms.get(id), t = own ?? { term: new Terminal({ allowTransparency: true, /* Prompts made for a dark terminal stay readable in a light one. */ minimumContrastRatio: 4.5, fontFamily: css("--mono"), fontSize: 12, lineHeight: 1.35, scrollback: 5000, theme: colors() }), fit: new FitAddon(), el: document.createElement("div") };
    at.current!.append(t.el);
    if (!own) {
      terms.set(id, t);
      t.term.loadAddon(t.fit); t.term.open(t.el);
      t.term.registerLinkProvider({ provideLinks: (y, found) => found([...(t.term.buffer.active.getLine(y - 1)?.translateToString(true) ?? "").matchAll(/https?:\/\/[^\s"'<>]*[^\s"'<>.,;:!?)\]}]/g)].map((m) => ({
        text: m[0], range: { start: { x: m.index + 1, y }, end: { x: m.index + m[0].length, y } },
        // Signing in only works where the user is known.
        activate: (e, url) => id.startsWith("setup:") ? void openUrl(url) : openLink(url, e),
      }))) });
      // Faster, and it draws the symbols many prompts use without needing a special font.
      try { const gl = new WebglAddon(); gl.onContextLoss(() => gl.dispose()); t.term.loadAddon(gl); } catch { /* It draws with plain text instead. */ }
      t.fit.fit();
      const opened = open(t.term.cols, t.term.rows), then = inTurn(opened);
      opened.catch((e: Error) => { setError(e.message); forgetTerm(id); });
      t.term.onData((data) => void then("termWrite", { id, data }).catch(() => {}));
      t.term.onResize(({ cols, rows }) => void then("termResize", { id, cols, rows }).catch(() => {}));
    }
    let soon = 0;
    // The program inside hears about every new size, so wait until it stops changing.
    const size = new ResizeObserver(() => { clearTimeout(soon); soon = window.setTimeout(() => { if (t.el.isConnected && t.el.clientHeight) t.fit.fit(); }, 90); });
    size.observe(at.current!);
    t.term.focus();
    const closed = (e: Event) => { if ((e as CustomEvent).detail === id && !terms.has(id)) setAgain((n) => n + 1); };
    addEventListener("orson-term-closed", closed);
    return () => { size.disconnect(); removeEventListener("orson-term-closed", closed); t.el.remove(); };
  }, [id, again]);
  useEffect(() => { const t = terms.get(id); if (t) requestAnimationFrame(() => { t.term.options.theme = colors(); }); }, [theme, look, id]);
  return error ? <p className="empty">{error}</p> : <div className="term" ref={at} onKeyDown={(e) => { if (e.key === "Escape") e.stopPropagation(); }} />;
}

/** What changed, a terminal in the same folder, a browser, and the project's Git tree. */
export function Beside({ t }: { t: Thread }) {
  const { tab, turn, part } = use((s) => s.panel), threads = use((s) => s.threads);
  const parts = (t.turns.findLast((x) => x.parts.length)?.parts ?? []).flatMap((p) => threads[p.id] ?? []);
  const shown = parts.find((p) => p.id === part) ?? t, turns = t.turns.filter((x) => !x.undone && x.files.length);
  const one = turns.find((x) => x.n === turn);
  return <aside className="beside" aria-label="Changes, terminal, browser and Git tree">
    <header>
      <button type="button" className="b" aria-pressed={tab === "changes" && shown === t} onClick={() => setPanel({ tab: "changes", part: null })}>Changes</button>
      {parts.map((p) => <button type="button" key={p.id} className="b" aria-pressed={tab === "changes" && shown === p} title={`${p.agentName}: ${p.title}`} aria-label={`${p.agentName}'s changes for ${p.title}`} onClick={() => setPanel({ tab: "changes", part: p.id })}><Logo agent={p.agent} /></button>)}
      <button type="button" className="b" aria-pressed={tab === "terminal"} onClick={() => setPanel({ tab: "terminal" })}>Terminal</button>
      <button type="button" className="b" aria-pressed={tab === "browser"} onClick={() => setPanel({ tab: "browser" })}>Browser</button>
      <button type="button" className="b" aria-pressed={tab === "tree"} onClick={() => setPanel({ tab: "tree" })}>Git tree</button>
      <span className="grow" />
      {tab === "changes" && <>{shown.files.length > 0 && <Stat files={shown === t && one ? one.files : shown.files} />}
        {shown === t && turns.length > 1 && <Menu right label="Which changes to show" button={<>{one ? `Message ${t.turns.indexOf(one) + 1}` : "All changes"}<Icon name="chevrons-up-down" size={13} /></>}>{(close) => <>
          <Row on={!one} onClick={() => { setPanel({ turn: null }); close(); }}>All changes</Row><hr />
          {turns.map((x) => <Row key={x.n} on={x === one} end={<Stat files={x.files} />} onClick={() => { setPanel({ turn: x.n }); close(); }}>{x.prompt}</Row>)}</>}</Menu>}</>}
      <Tap className="slim" icon="x" label="Close" onClick={() => setPanel({ open: false })} />
    </header>
    {tab === "changes" ? <Changes key={shown.id} t={shown} turn={shown === t && one ? one.n : null} />
      : tab === "browser" ? <Browser key={t.id} t={t} />
      : tab === "tree" ? <Tree key={t.projectId} project={t.projectId} />
      : t.ready || t.place === "here" ? <Term key={t.id} id={`${t.id}:shell`} open={(cols, rows) => call("termOpen", { id: `${t.id}:shell`, thread: t.id, project: t.projectId, cols, rows })} /> : <p className="empty">{lastTurn(t) ? "The terminal opens once this thread's copy is ready." : ""}</p>}
  </aside>;
}
