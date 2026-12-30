import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open } from "@tauri-apps/plugin-dialog";
import { openUrl as openInBrowser } from "@tauri-apps/plugin-opener";
import type { Push } from "./types.ts";

/** The desktop app talks to the engine directly. While building the interface a browser can too, through a bridge. */
export const inApp = "__TAURI_INTERNALS__" in window;
export const mac = /Mac/.test(navigator.userAgent), windows = /Windows/.test(navigator.userAgent);

export async function call<T = void>(method: string, args: object = {}): Promise<T> {
  if (inApp) try { return await invoke<T>("call", { call: { method, args } }); } catch (e) { throw new Error(String(e)); }
  const r = await fetch("/bridge/call", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ method, args }) });
  const v = await r.json();
  if (!r.ok) throw new Error(v.error);
  return v as T;
}

/** Calls made together can overtake each other. These wait for the one before, starting with `first`. */
export function inTurn(first: Promise<unknown> = Promise.resolve()) {
  let last = first.catch(() => {});
  return <T = void>(method: string, args: object = {}) => { const now = last.then(() => call<T>(method, args)); last = now.catch(() => {}); return now; };
}

export interface PagePlace { x: number; y: number; width: number; height: number; scale: number }
export interface PageNow { url: string; title: string; loading: boolean; back: boolean; forward: boolean; failed: boolean }
/** Orson's browser. Its pages aren't part of the interface: the window puts them on top of it. */
export const hasPages = inApp && mac;
let last: Promise<unknown> = Promise.resolve();
const page = <T,>(what: string, args: object) => { const now = last.then(() => invoke<T>(`page_${what}`, { ...args })); last = now.catch(() => {}); return now; };
export const pages = {
  open: (id: string, url: string, place: PagePlace) => page<void>("open", { id, url, place }),
  place: (id: string, place: PagePlace | null) => page<void>("place", { id, place }),
  go: (id: string, to: "back" | "forward" | "reload" | "stop") => page<void>("go", { id, to }),
  now: (id: string) => page<PageNow | null>("now", { id }),
  close: (id: string) => hasPages ? page<void>("close", { id }) : Promise.resolve(),
};

/** The window stays hidden until there's something to show. */
export const ready = () => { if (inApp) void invoke("ready"); };

/** Hear everything the engine says from now on. */
export async function subscribe(on: (p: Push) => void) {
  if (inApp) return invoke<void>("subscribe", { on: new Channel<Push>(on) });
  let after = (await (await fetch("/bridge/events?after=now")).json() as { next: number }).next;
  void (async () => {
    for (;;) try {
      const r = await (await fetch(`/bridge/events?after=${after}`)).json() as { next: number; pushes: Push[] };
      after = r.next;
      r.pushes.forEach(on);
    } catch { await new Promise((r) => setTimeout(r, 1000)); }
  })();
}
/** What the user picked in the menu bar. */
export const onMenu = (on: (id: string) => void) => { if (inApp) void listen<string>("do", (e) => on(e.payload)); };

/** The thread the user picked in the island. */
export const onThread = (on: (id: string) => void) => { if (inApp) void listen<string>("thread", (e) => on(e.payload)); };

/** Whether the window fills the screen. A Mac then hides the three buttons in its corner. */
export function onFull(on: (full: boolean) => void) {
  if (!inApp || !mac) return;
  const w = getCurrentWindow(), see = () => void w.isFullscreen().then((f) => on(!!f), () => {});
  let later: number[] = [];
  // It's still growing or shrinking when the first of these come in, and the Mac takes its time.
  void w.onResized(() => { see(); later.forEach(clearTimeout); later = [300, 900, 2500].map((ms) => window.setTimeout(see, ms)); });
  see();
}

export async function pickFolder(title: string): Promise<string | null> {
  return inApp ? open({ directory: true, canCreateDirectories: true, title }) : prompt(title);
}
export const openLicenses = () => inApp ? invoke<void>("licenses") : Promise.reject(new Error("Only the app has these."));
export const openNotes = (project: string) => invoke<void>("open_notes", { project });
export async function openUrl(url: string) {
  if (!/^https?:\/\//.test(url)) return;
  if (inApp) await openInBrowser(url); else window.open(url, "_blank", "noopener");
}
