import { FitAddon } from "@xterm/addon-fit";
import { WebglAddon } from "@xterm/addon-webgl";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import hljs from "highlight.js/lib/common";
import { memo, useEffect, useMemo, useRef, useState } from "react";
import { call, inTurn, openUrl } from "./api.ts";
import { Icon, Logo, Menu, Row, Stat, Tap, Turner } from "./bits.tsx";
import { Browser } from "./Browser.tsx";
import { get, lastTurn, onTerm, openLink, setPanel, use } from "./store.ts";
import type { Thread } from "./types.ts";

interface Line { kind: "add" | "del" | "ctx"; n: number; text: string }
interface DiffFile { path: string; from?: string; note?: string; added: number; removed: number; hunks: { start: number; lines: Line[] }[] }

/** Undo git's quoting of paths with unusual characters. */
const unquote = (p: string) => {
  if (!p.startsWith('"')) return p.replace(/\t$/, "");
  const raw = p.slice(1, -1).replace(/\\([0-7]{3}|.)/g, (_, c: string) => /^[0-7]{3}$/.test(c) ? String.fromCharCode(parseInt(c, 8)) : ({ n: "\n", t: "\t" } as Record<string, string>)[c] ?? c);
  try { return new TextDecoder("utf-8", { fatal: true }).decode(Uint8Array.from(raw, (c) => c.charCodeAt(0))); } catch { return raw; }
};
export function parseDiff(text: string): DiffFile[] {
  const files: DiffFile[] = [];
  let f: DiffFile | undefined, hunk: DiffFile["hunks"][number] | undefined, left = 0, right = 0, o = 0, n = 0;
  for (const l of text.split("\n")) {
    // Count lines off against the hunk header: a removed "-- x" line looks like a file header otherwise.
    if (hunk && f && (left > 0 || right > 0)) {
      const kind = l[0] === "+" ? "add" : l[0] === "-" ? "del" : l[0] === "\\" ? null : "ctx";
      if (!kind) continue;
      if (kind !== "add") left--;
      if (kind !== "del") right--;
      if (kind === "add") f.added++;
      if (kind === "del") f.removed++;
      hunk.lines.push({ kind, text: l.slice(1).replace(/\r$/, ""), n: kind === "del" ? o : n });
      if (kind !== "add") o++;
      if (kind !== "del") n++;
      continue;
    }
    if (l.startsWith("diff --git ")) {
      hunk = undefined;
      f = { path: unquote(l.match(/ ("b\/.*"|b\/.*)$/)?.[1] ?? "").replace(/^b\//, ""), added: 0, removed: 0, hunks: [] };
      files.push(f);
    } else if (!f) continue;
    else if (l.startsWith("+++ ") && l !== "+++ /dev/null") f.path = unquote(l.slice(4)).replace(/^b\//, "");
    else if (l.startsWith("--- ") && l !== "--- /dev/null") f.path = unquote(l.slice(4)).replace(/^a\//, "");
    else if (l.startsWith("rename from ")) f.from = unquote(l.slice(12));
    else if (l.startsWith("rename to ")) f.path = unquote(l.slice(10));
    else if (l.startsWith("new file")) f.note = "New file";
    else if (l.startsWith("deleted file")) f.note = "Deleted";
    else if (l.startsWith("Binary files")) f.note = `${f.note ?? "Changed"}, not text`;
    const m = l.match(/^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/);
    if (m && f) {
      o = Number(m[1]); left = Number(m[2] ?? 1); n = Number(m[3]); right = Number(m[4] ?? 1);
      hunk = { start: n, lines: [] };
      f.hunks.push(hunk);
    }
  }
  return files;
}

const escape = (t: string) => t.replace(/[&<>]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;" })[c]!);
const LANG: Record<string, string> = { mjs: "javascript", cjs: "javascript", mts: "typescript", cts: "typescript", vue: "xml", svelte: "xml", html: "xml", svg: "xml", yml: "yaml", toml: "ini", zsh: "bash", Dockerfile: "bash", h: "c", hpp: "cpp", kts: "kotlin", jsonc: "json" };
const langOf = (path: string) => { const x = path.slice(path.lastIndexOf("/") + 1), e = x.slice(x.lastIndexOf(".") + 1), l = LANG[e] ?? e; return hljs.getLanguage(l) ? l : null; };
/** Highlight lines together, so a comment that spans several is seen as one, then take them apart again. */
function paint(lines: string[], lang: string | null): string[] {
  if (!lang) return lines.map(escape);
  const open: string[] = [];
  return hljs.highlight(lines.join("\n"), { language: lang, ignoreIllegals: true }).value.split("\n").map((l) => {
    const before = open.join("");
    for (const m of l.matchAll(/<span [^>]*>|<\/span>/g)) if (m[0] === "</span>") open.pop(); else open.push(m[0]);
    return before + l + "</span>".repeat(open.length);
  });
}
/** Mark the characters from `a` to `b`, not counting tags. */
function mark(html: string, a: number, b: number) {
  let at = 0, out = "", on = false;
  for (const [t] of html.matchAll(/<[^>]*>|&[a-z]+;|[\s\S]/gu)) {
    if (t[0] === "<" && t.length > 1) { out += on ? `</mark>${t}<mark>` : t; continue; }
    if (at >= a && at < b && !on) { out += "<mark>"; on = true; }
    if (at >= b && on) { out += "</mark>"; on = false; }
    out += t; at += t[0] === "&" && t.length > 1 ? 1 : t.length;
  }
  return on ? `${out}</mark>` : out;
}
/** The part of a line that's different, if most of it is the same. */
function changed(a: string, b: string): [number, number, number] | null {
  let s = 0, e = 0;
  const word = /[\p{L}\p{N}_$]/u;
  while (s < a.length && s < b.length && a[s] === b[s]) s++;
  while (e < a.length - s && e < b.length - s && a[a.length - 1 - e] === b[b.length - 1 - e]) e++;
  // Whole words read better than single letters.
  while (s > 0 && word.test(a[s - 1]!) && (word.test(a[s] ?? "") || word.test(b[s] ?? ""))) s--;
  while (e > 0 && word.test(a[a.length - e]!) && (word.test(a[a.length - e - 1] ?? "") || word.test(b[b.length - e - 1] ?? ""))) e--;
  return a.trim() && (s - (a.length - a.trimStart().length) + e) * 3 >= Math.max(a.trim().length, b.trim().length) ? [s, a.length - e, b.length - e] : null;
}
function render(f: DiffFile) {
  const lang = f.added + f.removed > 4000 ? null : langOf(f.path);
  return f.hunks.map((h) => {
    const now = h.lines.filter((l) => l.kind !== "del"), was = h.lines.filter((l) => l.kind !== "add");
    const a = paint(now.map((l) => l.text), lang), b = paint(was.map((l) => l.text), lang), html = new Map<Line, string>();
    was.forEach((l, i) => html.set(l, b[i]!));
    now.forEach((l, i) => html.set(l, a[i]!));
    for (let i = 0; i < h.lines.length;) {
      const dels: Line[] = [], adds: Line[] = [];
      while (h.lines[i]?.kind === "del") dels.push(h.lines[i++]!);
      while (h.lines[i]?.kind === "add") adds.push(h.lines[i++]!);
      if (dels.length === adds.length) dels.forEach((d, j) => {
        const c = changed(d.text, adds[j]!.text);
        if (c) { html.set(d, mark(html.get(d)!, c[0], c[1])); html.set(adds[j]!, mark(html.get(adds[j]!)!, c[0], c[2])); }
      });
      if (!dels.length && !adds.length) i++;
    }
    return { start: h.start, end: now.at(-1)?.n ?? h.start, lines: h.lines.map((l) => ({ ...l, html: html.get(l)! })) };
  });
}

const FileDiff = memo(({ f }: { f: DiffFile }) => {
  const [open, setOpen] = useState(f.added + f.removed <= 600);
  const cut = f.path.lastIndexOf("/") + 1;
  const hunks = useMemo(() => open ? render(f) : [], [f, open]);
  return <section data-path={f.path}>
    <button type="button" aria-expanded={open} onClick={() => setOpen(!open)}><Turner open={open} /><span className="cut grow" title={f.path}><span className="t3">{f.path.slice(0, cut)}</span>{f.path.slice(cut)}{f.note && <span className="t3" style={{ paddingLeft: 8 }}>{f.note}</span>}</span><Stat files={[f]} /></button>
    {open && <div className="lines">
      {f.from && f.from !== f.path && <div className="note">Moved from {f.from}</div>}
      {hunks.map((h, i) => { const skip = h.start - (i ? hunks[i - 1]!.end : 0) - 1; return <div key={i}>
        {skip > 0 && <div className="skip"><Icon name="unfold-vertical" size={13} />{skip} unchanged {skip === 1 ? "line" : "lines"}</div>}
        {/* The highlighter escapes the code itself, so its output is safe to use as HTML. */}
        {h.lines.map((l, j) => <div key={j} className={`l ${l.kind}`}><b>{l.n}</b><span dangerouslySetInnerHTML={{ __html: l.html || " " }} /></div>)}
      </div>; })}
    </div>}
  </section>;
});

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

/** What changed, a terminal in the same folder, and a browser. */
export function Beside({ t }: { t: Thread }) {
  const { tab, turn, part } = use((s) => s.panel), threads = use((s) => s.threads);
  const parts = (t.turns.findLast((x) => x.parts.length)?.parts ?? []).flatMap((p) => threads[p.id] ?? []);
  const shown = parts.find((p) => p.id === part) ?? t, turns = t.turns.filter((x) => !x.undone && x.files.length);
  const one = turns.find((x) => x.n === turn);
  return <aside className="beside" aria-label="Changes, terminal and browser">
    <header>
      <button type="button" className="b" aria-pressed={tab === "changes" && shown === t} onClick={() => setPanel({ tab: "changes", part: null })}>Changes</button>
      {parts.map((p) => <button type="button" key={p.id} className="b" aria-pressed={tab === "changes" && shown === p} title={`${p.agentName}: ${p.title}`} aria-label={`${p.agentName}'s changes for ${p.title}`} onClick={() => setPanel({ tab: "changes", part: p.id })}><Logo agent={p.agent} /></button>)}
      <button type="button" className="b" aria-pressed={tab === "terminal"} onClick={() => setPanel({ tab: "terminal" })}>Terminal</button>
      <button type="button" className="b" aria-pressed={tab === "browser"} onClick={() => setPanel({ tab: "browser" })}>Browser</button>
      <span className="grow" />
      {tab === "changes" && <>{shown.files.length > 0 && <Stat files={shown === t && one ? one.files : shown.files} />}
        {shown === t && turns.length > 1 && <Menu right label="Which changes to show" button={<>{one ? `Message ${t.turns.indexOf(one) + 1}` : "All changes"}<Icon name="chevrons-up-down" size={13} /></>}>{(close) => <>
          <Row on={!one} onClick={() => { setPanel({ turn: null }); close(); }}>All changes</Row><hr />
          {turns.map((x) => <Row key={x.n} on={x === one} end={<Stat files={x.files} />} onClick={() => { setPanel({ turn: x.n }); close(); }}>{x.prompt}</Row>)}</>}</Menu>}</>}
      <Tap className="slim" icon="x" label="Close" onClick={() => setPanel({ open: false })} />
    </header>
    {tab === "changes" ? <Changes key={shown.id} t={shown} turn={shown === t && one ? one.n : null} />
      : tab === "browser" ? <Browser key={t.id} t={t} />
      : t.ready || t.place === "here" ? <Term key={t.id} id={`${t.id}:shell`} open={(cols, rows) => call("termOpen", { id: `${t.id}:shell`, thread: t.id, project: t.projectId, cols, rows })} /> : <p className="empty">{lastTurn(t) ? "The terminal opens once this thread's copy is ready." : ""}</p>}
  </aside>;
}
