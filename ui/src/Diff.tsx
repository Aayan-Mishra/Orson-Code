import hljs from "highlight.js/lib/common";
import { memo, useMemo, useState } from "react";
import { Icon, Stat, Turner } from "./bits.tsx";

interface Line { kind: "add" | "del" | "ctx"; n: number; text: string }
export interface DiffFile { path: string; from?: string; note?: string; added: number; removed: number; hunks: { start: number; lines: Line[] }[] }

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

export const FileDiff = memo(({ f }: { f: DiffFile }) => {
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
