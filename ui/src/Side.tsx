import { useMemo, useState } from "react";
import { mac } from "./api.ts";
import { Button, Icon, Logo, Menu, Ring, Tap, ago, useTick, useLight } from "./bits.tsx";
import { showSearch } from "./Box.tsx";
import { busy, chooseProject, go, lastTurn, openProject, recolor, unread, use } from "./store.ts";
import { threadItems } from "./Thread.tsx";
import type { Thread } from "./types.ts";

export const Name = () => <div className="name grow"><b>Orson</b> <span>Code</span></div>;
export const key = (k: string) => mac ? `⌘${k}` : `Ctrl ${k}`;
/** When the user last said something, so the list doesn't jump around while agents work. */
export const since = (t: Thread) => t.turns.at(-1)?.startedAt ?? t.createdAt;
export function End({ t }: { t: Thread }) {
  if (busy(t)) return <Ring />;
  const x = lastTurn(t);
  if (x && (x.passed === false || x.outcome === "error")) return <Icon name="circle-x" size={14} weight={1.8} className="no" label={x.outcome === "error" ? "Couldn't go on" : "Tests fail"} />;
  if (unread(t)) return <span className="dot" role="img" aria-label="Finished, not seen yet" />;
  if (t.prUrl) return <Icon name="git-pull-request" size={14} weight={1.8} className="ok" label="Pull request open" />;
  return <span className="n small t3">{ago(since(t))}</span>;
}
const FEW = 7;
export function Side() {
  const projects = use((s) => s.projects), threads = use((s) => s.threads), view = use((s) => s.view), theme = use((s) => s.settings.theme);
  const [all, setAll] = useState<Record<string, boolean>>({}), [menu, setMenu] = useState<{ t: Thread; x: number; y: number } | null>(null);
  useTick(false);
  const groups = useMemo(() => {
    const by = new Map<string, Thread[]>(Object.keys(projects).map((id) => [id, []]));
    for (const t of Object.values(threads)) if (!t.archived && !t.partOf) by.get(t.projectId)?.push(t);
    for (const l of by.values()) l.sort((a, b) => since(b) - since(a));
    return Object.values(projects).map((p) => ({ p, list: by.get(p.id)! })).sort((a, b) => (b.list[0] ? since(b.list[0]) : b.p.createdAt) - (a.list[0] ? since(a.list[0]) : a.p.createdAt));
  }, [projects, threads]);
  const dark = !useLight(theme);
  return <nav className="side" aria-label="Threads">
    <header data-tauri-drag-region><Name /><Tap icon="search" label={`Search (${key("K")})`} onClick={showSearch} /></header>
    <button type="button" className={`row ${view.kind === "new" ? "on" : ""}`} aria-current={view.kind === "new" ? "page" : undefined} onClick={() => go({ kind: "new" })}><Icon name="square-pen" /><span className="grow">New thread</span><span className="small t3">{key("N")}</span></button>
    <button type="button" className={`row ${view.kind === "agents" ? "on" : ""}`} aria-current={view.kind === "agents" ? "page" : undefined} onClick={() => go({ kind: "agents" })}><Icon name="blocks" /><span className="grow">Agents</span></button>
    <div className="threads">
      {groups.map(({ p, list }) => { const here = (view.kind === "project" || view.kind === "tree") && view.id === p.id, shown = all[p.id] ? list : list.slice(0, FEW); return <section key={p.id}>
        <h2><button type="button" className={`row ${here ? "on" : ""}`} title="Project settings" aria-current={here ? "page" : undefined} onClick={() => go({ kind: "project", id: p.id })}><span className="cut">{p.name}</span></button><Tap className="add" icon="plus" size={14} label={`New thread in ${p.name}`} onClick={() => { chooseProject(p.id); go({ kind: "new" }); }} /></h2>
        {shown.map((t) => { const on = view.kind === "thread" && view.id === t.id; return <button type="button" key={t.id} className={`row ${on ? "on" : ""}`} aria-current={on ? "page" : undefined} title={t.title} onClick={() => go({ kind: "thread", id: t.id })} onContextMenu={(e) => { e.preventDefault(); setMenu({ t, x: e.clientX, y: e.clientY }); }}>
          {t.team.length ? <Icon name="users" size={14} /> : <Logo agent={t.agent} size={14} />}<span className="cut grow">{t.title}</span><End t={t} /></button>; })}
        {list.length > FEW && <button type="button" className="row t3" onClick={() => setAll({ ...all, [p.id]: !all[p.id] })}><Icon name="ellipsis" size={14} />{all[p.id] ? "Show fewer" : `${list.length - FEW} more`}</button>}
      </section>; })}
      <button type="button" className="row t3" style={{ marginTop: 14 }} onClick={() => void openProject()}><Icon name="folder-plus" size={14} />Open a project</button>
    </div>
    <footer className="line" style={{ paddingTop: 6 }}><Button icon="settings" aria-pressed={view.kind === "settings"} onClick={() => go({ kind: "settings" })}>Settings</Button><span className="grow" /><Tap icon="sun-moon" label="Switch between light and dark" onClick={() => recolor({ theme: dark ? "light" : "dark" })} /></footer>
    {menu && <Menu key={`${menu.x} ${menu.y}`} label={menu.t.title} at={menu} onClose={() => setMenu(null)}>{(close) => threadItems(menu.t, close)}</Menu>}
  </nav>;
}
