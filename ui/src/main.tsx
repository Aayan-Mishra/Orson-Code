import { Component, StrictMode, useEffect, useLayoutEffect, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { inApp, mac, onFull, onMenu, onThread, ready } from "./api.ts";
import { Button, Tap, Toast } from "./bits.tsx";
import { MemoryPage } from "./Memory.tsx";
import { Over } from "./Over.tsx";
import { Agents, NewThread, ProjectPage, SettingsPage } from "./Pages.tsx";
import { Side, key } from "./Side.tsx";
import { busy, get, go, hush, keep, openProject, set, setPanel, setSide, showTab, start, saved, stop, uncover, use, widen } from "./store.ts";
import { ThreadView } from "./Thread.tsx";
import { TreePage } from "./Tree.tsx";
import { Welcome } from "./Welcome.tsx";
import "./style.css";
import "./looks.css";

const DO: Record<string, () => void> = {
  new: () => go({ kind: "new" }), open: () => void openProject(), settings: () => go({ kind: "settings" }), sidebar: () => setSide(!get().side),
  search: () => set({ over: get().over?.kind === "search" ? null : { kind: "search" } }), changes: () => showTab("changes"), terminal: () => showTab("terminal"),
  browser: () => { if (get().view.kind === "thread") { setPanel({ open: true, tab: "browser" }); dispatchEvent(new Event("orson-address")); } }, reload: () => void dispatchEvent(new Event("orson-reload")),
};
const KEYS: Record<string, string> = { n: "new", o: "open", ",": "settings", b: "sidebar", k: "search", d: "changes", j: "terminal", l: "browser" };

function View() {
  const view = use((s) => s.view), threads = use((s) => s.threads), projects = use((s) => s.projects);
  if (view.kind === "agents") return <Agents />;
  if (view.kind === "settings") return <SettingsPage />;
  if (view.kind === "memory") return <MemoryPage key={view.id} id={view.id} />;
  if (view.kind === "thread" && threads[view.id]) return <ThreadView key={view.id} t={threads[view.id]!} />;
  if (view.kind === "project" && projects[view.id]) return <ProjectPage key={view.id} p={projects[view.id]!} />;
  if (view.kind === "tree" && projects[view.id]) return <TreePage key={view.id} p={projects[view.id]!} />;
  return <NewThread />;
}
function App() {
  const loaded = use((s) => s.loaded), broken = use((s) => s.broken), side = use((s) => s.side), welcome = use((s) => s.welcome), theme = use((s) => s.settings.theme), look = use((s) => s.settings.look), toast = use((s) => s.toast);
  // Remembered here as well, so the next start has the right colors before the engine answers.
  useLayoutEffect(() => { const page = document.documentElement; page.dataset.look = look; page.toggleAttribute("data-clear", mac && inApp && look !== "contrast"); keep("look", look); keep("theme", theme); }, [look, theme]);
  useLayoutEffect(() => {
    const light = matchMedia("(prefers-color-scheme: light)");
    const paint = () => { document.documentElement.dataset.theme = theme === "system" ? light.matches ? "light" : "dark" : theme; };
    paint();
    light.addEventListener("change", paint);
    return () => light.removeEventListener("change", paint);
  }, [theme]);
  useEffect(() => { if (loaded || broken) ready(); }, [loaded, broken]);
  if (broken) return <div className="o"><p className="t2 sel" style={{ margin: "auto", padding: 24, maxWidth: 480 }}>{broken}</p></div>;
  if (!loaded) return <div className="o" data-tauri-drag-region />;
  return <div className={`o ${mac && inApp ? "mac" : ""} ${side ? "" : "folded"}`}>
    {welcome ? <Welcome /> : <><Side /><Tap className="fold" icon="panel-left" label={`${side ? "Hide" : "Show"} sidebar (${key("B")})`} aria-expanded={side} onClick={() => setSide(!side)} /><div className="sheet" onPointerDownCapture={uncover}><View /></div></>}
    <Over />
    {toast && <Toast {...toast} onClose={hush} />}
  </div>;
}

/** If the interface trips over something, say so. The engine and its agents carry on without it. */
class Net extends Component<{ children: ReactNode }, { bug: Error | null }> {
  override state = { bug: null as Error | null };
  static getDerivedStateFromError(bug: unknown) { return { bug: bug instanceof Error ? bug : new Error(String(bug)) }; }
  override render() {
    const { bug } = this.state;
    return bug ? <div className="o" data-tauri-drag-region><div style={{ margin: "auto", padding: 24, maxWidth: 520 }}>
      <h1 className="big">Orson’s window hit a bug</h1><p className="t2" style={{ margin: "8px 0 14px" }}>Your threads are safe, and agents that are working keep going.</p>
      <pre className="t3 small sel" style={{ whiteSpace: "pre-wrap", overflowWrap: "anywhere", maxHeight: 220, overflowY: "auto", marginBottom: 16 }}>{`${bug.name}: ${bug.message}\n${(bug.stack ?? "").split("\n").slice(0, 6).join("\n")}`}</pre>
      <Button kind="inv" onClick={() => location.reload()}>Reload the window</Button></div></div> : this.props.children;
  }
}

onThread((id) => { const t = get().threads[id]; if (t && !get().welcome) go({ kind: "thread", id: t.partOf ?? id }); });
onMenu((id) => { if (!get().welcome || id === "open") DO[id]?.(); });
addEventListener("keydown", (e) => {
  const s = get();
  if (e.key === "Escape" && !e.defaultPrevented && !(e.target as HTMLElement).closest(".term") && !s.over && s.view.kind === "thread") { const t = s.threads[s.view.id]; if (t && busy(t)) void stop(t); return; }
  // In the Mac app these come from the menu bar.
  const mod = mac ? e.metaKey && !inApp : e.ctrlKey && !(e.target as HTMLElement).closest(".term");
  const id = mod && !e.altKey && !e.shiftKey ? KEYS[e.key.toLowerCase()] : undefined;
  if (id && !s.welcome) { e.preventDefault(); DO[id]!(); }
});
// Files dropped on the window would replace the app.
for (const k of ["dragover", "drop"]) addEventListener(k, (e) => e.preventDefault());
if (inApp) addEventListener("contextmenu", (e) => { if (!(e.target as HTMLElement).closest("input, textarea, .sel, .talk, pre, .diff, .term")) e.preventDefault(); });

widen(saved("beside", 44));
onFull((full) => void document.documentElement.toggleAttribute("data-full", full));
void start();
createRoot(document.getElementById("root")!).render(<StrictMode><Net><App /></Net></StrictMode>);
