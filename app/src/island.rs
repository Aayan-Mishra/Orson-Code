//! The island at the top of the screen and the agents' cursors, above every other app.
//!
//! It's one see-through panel for each screen, there only while agents are in the user's apps. A
//! panel never takes the keyboard or brings Orson to the front. Every click goes through it to
//! what's below, except on the island itself.
//!
//! What it shows is a page of Orson's own, in a plain system web view like the ones in `pages.rs`.
//! It gets none of Tauri's ways into the app, only the few words `said` knows.

use orson::types::Desk;
use tauri::AppHandle;

/// Show where agents are now. From any thread.
pub fn show(app: &AppHandle, desk: &Desk) { imp::show(app, desk); }
/// Whether the island is there, counted from the top left of the main screen.
#[cfg(target_os = "macos")]
pub fn covers(at: [f64; 2]) -> bool { imp::ISLAND.lock().unwrap().is_some_and(|[l, t, w, h]| at[0] >= l && at[0] < l + w && at[1] >= t && at[1] < t + h) }

#[cfg(not(target_os = "macos"))]
mod imp { pub fn show(_: &tauri::AppHandle, _: &orson::types::Desk) {} }

#[cfg(target_os = "macos")]
mod imp {
    use objc2::rc::Retained;
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{NSBackingStoreType, NSColor, NSEvent, NSPanel, NSRunningApplication, NSScreen, NSWindow, NSWindowCollectionBehavior, NSWindowStyleMask};
    use objc2_core_foundation::{CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType};
    use objc2_core_graphics::{CGWindowListCopyWindowInfo, CGWindowListOption};
    use objc2_foundation::{NSPoint, NSRect};
    use orson::types::Desk;
    use orson::{Call, Engine};
    use serde::Deserialize;
    use serde_json::{Value, json};
    use std::cell::RefCell;
    use std::ptr::NonNull;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tauri::{AppHandle, Emitter, Manager};
    use wry::http::Response;
    use wry::raw_window_handle::{AppKitWindowHandle, HandleError, HasWindowHandle, WindowHandle};
    use wry::{WebView, WebViewBuilder};

    /// Above the menu bar and open menus, or a cursor would slip under them.
    const LEVEL: isize = 102;
    /// How long it stays ready after the last agent, since loading it again takes a moment.
    const LINGER: Duration = Duration::from_secs(45);

    /// `island` is where that is on this screen, as left, top, width and height.
    struct Panel { view: WebView, window: Retained<NSPanel>, frame: NSRect, island: Option<[f64; 4]> }
    thread_local! { static PANELS: RefCell<Vec<Panel>> = const { RefCell::new(vec![]) }; }
    pub static ISLAND: Mutex<Option<[f64; 4]>> = Mutex::new(None);
    static NOW: Mutex<Option<Desk>> = Mutex::new(None);
    /// Goes up with everything there is to show, so what was planned before knows it's outdated.
    static TURN: AtomicU64 = AtomicU64::new(0);
    static WATCHING: AtomicBool = AtomicBool::new(false);
    /// What the page was last told about which cursors to show.
    static SEEN: Mutex<String> = Mutex::new(String::new());

    #[derive(Deserialize)]
    #[serde(tag = "do", rename_all = "camelCase")]
    enum Said { Ready, Rect { at: Option<[f64; 4]> }, Answer { id: u64, yes: bool, always: bool }, Stop, CarryOn, Quiet, Open { thread: String } }

    pub fn show(app: &AppHandle, desk: &Desk) {
        let quiet = desk.hands.is_empty() && desk.ask.is_none() && desk.end.is_none();
        let turn = TURN.fetch_add(1, Ordering::SeqCst) + 1;
        *NOW.lock().unwrap() = Some(desk.clone());
        let app2 = app.clone();
        let _ = app.run_on_main_thread(move || {
            if !quiet { raise(&app2); }
            send();
        });
        if quiet {
            let app = app.clone();
            std::thread::spawn(move || {
                // It slides away first.
                for (after, gone) in [(Duration::from_millis(700), false), (LINGER, true)] {
                    std::thread::sleep(after);
                    if TURN.load(Ordering::SeqCst) != turn { return; }
                    let _ = app.run_on_main_thread(move || if TURN.load(Ordering::SeqCst) == turn { away(gone) });
                }
            });
        }
    }
    /// An agent can work in an app that's behind others or on another desktop. Its cursor would seem to
    /// click on whatever is there instead, so it only shows where the app does.
    fn seen(again: bool) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        let hands: Vec<_> = NOW.lock().unwrap().as_ref().map(|d| d.hands.iter().filter_map(|h| Some((h.thread.clone(), h.at?, h.app_id.clone()?))).collect()).unwrap_or_default();
        if hands.is_empty() && !again { return; }
        let ours = PANELS.with_borrow(|all| all.first().map_or(0, |p| p.window.windowNumber()));
        let tall = NSScreen::screens(mtm).firstObject().map_or(0.0, |s| s.frame().size.height);
        let see: serde_json::Map<String, Value> = hands.into_iter().map(|(thread, [x, y], id)| {
            let n = NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(NSPoint::new(x, tall - y), ours, mtm);
            (thread, json!(app_of(n) == Some(id)))
        }).collect();
        let see = Value::Object(see).to_string();
        let mut last = SEEN.lock().unwrap();
        if !again && *last == see { return; }
        last.clone_from(&see);
        drop(last);
        PANELS.with_borrow(|all| for p in all { let _ = p.view.evaluate_script(&format!("window.seen && window.seen({see})")); });
    }
    /// The app a window is from.
    fn app_of(window: isize) -> Option<String> {
        let list = CGWindowListCopyWindowInfo(CGWindowListOption::OptionIncludingWindow, u32::try_from(window).ok().filter(|n| *n > 0)?)?;
        // SAFETY: that's what this list holds, going by its documentation.
        let list: CFRetained<CFArray<CFDictionary<CFString, CFType>>> = unsafe { CFRetained::cast_unchecked(list) };
        let pid = list.iter().next()?.get(&CFString::from_static_str("kCGWindowOwnerPID"))?.downcast_ref::<CFNumber>()?.as_i32()?;
        NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?.bundleIdentifier().map(|s| s.to_string())
    }
    fn send() {
        seen(true);
        let Some(json) = NOW.lock().unwrap().as_ref().and_then(|d| serde_json::to_string(d).ok()) else { return };
        PANELS.with_borrow(|all| for p in all { let _ = p.view.evaluate_script(&format!("window.desk && window.desk({json})")); });
    }
    fn away(gone: bool) {
        // Dropped once nothing is borrowed, because a page that goes can still call back.
        let old = PANELS.with_borrow_mut(|all| { for p in all.iter() { p.window.orderOut(None); } if gone { std::mem::take(all) } else { vec![] } });
        for p in &old { p.window.close(); }
    }
    fn raise(app: &AppHandle) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        let frames: Vec<NSRect> = NSScreen::screens(mtm).iter().map(|s| s.frame()).collect();
        let same = PANELS.with_borrow(|all| all.len() == frames.len() && all.iter().zip(&frames).all(|(p, f)| p.frame == *f));
        if !same {
            away(true);
            // The first screen has the menu bar, and everything is counted from its top left.
            let made: Vec<Panel> = frames.iter().enumerate().filter_map(|(i, f)| make(app, mtm, *f, frames[0].size.height, i == 0).map_err(|e| eprintln!("The island couldn't open: {e}")).ok()).collect();
            PANELS.with_borrow_mut(|all| *all = made);
        }
        PANELS.with_borrow(|all| for p in all { p.window.orderFrontRegardless(); });
        watch(app);
    }

    struct Inside(NonNull<std::ffi::c_void>);
    impl HasWindowHandle for Inside {
        // SAFETY: it's only used while `make` holds on to the panel this view is in.
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> { Ok(unsafe { WindowHandle::borrow_raw(AppKitWindowHandle::new(self.0).into()) }) }
    }
    fn make(app: &AppHandle, mtm: MainThreadMarker, frame: NSRect, tall: f64, main: bool) -> Result<Panel, String> {
        let window = NSPanel::initWithContentRect_styleMask_backing_defer(NSPanel::alloc(mtm), frame, NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel, NSBackingStoreType::Buffered, false);
        // SAFETY: it's kept here for as long as it's open, so it mustn't also free itself.
        unsafe { window.setReleasedWhenClosed(false) };
        window.setOpaque(false);
        window.setBackgroundColor(Some(&NSColor::clearColor()));
        window.setHasShadow(false);
        window.setIgnoresMouseEvents(true);
        window.setFloatingPanel(true);
        window.setBecomesKeyOnlyIfNeeded(true);
        window.setHidesOnDeactivate(false);
        window.setLevel(LEVEL);
        window.setCollectionBehavior(NSWindowCollectionBehavior::CanJoinAllSpaces | NSWindowCollectionBehavior::FullScreenAuxiliary | NSWindowCollectionBehavior::Stationary | NSWindowCollectionBehavior::IgnoresCycle);
        // Placing it by its content keeps it from being pushed below the menu bar.
        window.setFrame_display(frame, false);
        let inside = Inside(NonNull::from(&*window.contentView().ok_or("no content")?).cast());
        let (files, said_app) = (app.clone(), app.clone());
        let top = tall - frame.origin.y - frame.size.height;
        let page = format!("island.html?x={}&y={top}&main={}", frame.origin.x, u8::from(main));
        // While Orson is being worked on, its pages come from the tool that builds them.
        let url = if cfg!(dev) { format!("http://localhost:5199/{page}") } else { format!("orson-island://app/{page}") };
        let view = WebViewBuilder::new()
            .with_transparent(true).with_focused(false).with_accept_first_mouse(true).with_incognito(true)
            .with_custom_protocol("orson-island".into(), move |_, r| {
                let file = files.asset_resolver().get(r.uri().path().trim_start_matches('/').to_string());
                let head = Response::builder().header("Content-Security-Policy", "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'none'; object-src 'none'; frame-src 'none'; form-action 'none'");
                match file { Some(f) => head.header("Content-Type", f.mime_type).body(f.bytes.into()), None => head.status(404).body(vec![].into()) }.expect("the headers are fine")
            })
            .with_navigation_handler(|url| url.starts_with("orson-island://app/") || (cfg!(dev) && url.starts_with("http://localhost:5199/")))
            .with_ipc_handler(move |r| if let Ok(s) = serde_json::from_str::<Said>(r.body()) { said(&said_app, s); })
            .with_url(url)
            .build(&inside).map_err(|e| e.to_string())?;
        Ok(Panel { view, window, frame, island: None })
    }

    fn said(app: &AppHandle, s: Said) {
        let call = |v: Value| {
            let engine = app.state::<Arc<Engine>>().inner().clone();
            std::thread::spawn(move || if let Ok(c) = serde_json::from_value::<Call>(v) && let Err(e) = engine.call(c) { eprintln!("{e}"); });
        };
        match s {
            Said::Ready => { let app = app.clone(); tauri::async_runtime::spawn(async move { let _ = app.run_on_main_thread(send); }); }
            Said::Rect { at } => { *ISLAND.lock().unwrap() = at; let app = app.clone(); tauri::async_runtime::spawn(async move { let _ = app.run_on_main_thread(move || PANELS.with_borrow_mut(|all| if let Some(p) = all.first_mut() { p.island = at; })); }); }
            Said::Answer { id, yes, always } => call(json!({ "method": "answerDesk", "args": { "id": id, "yes": yes, "always": always } })),
            Said::Stop => call(json!({ "method": "stopDesk", "args": {} })),
            Said::CarryOn => call(json!({ "method": "carryOn", "args": {} })),
            Said::Quiet => call(json!({ "method": "quietDesk", "args": {} })),
            Said::Open { thread } => { crate::show(app); let _ = app.emit("thread", thread); }
        }
    }

    /// The panel only takes clicks while the mouse is on the island. The system has no say in what's
    /// see-through in a web page, so this looks where the mouse is.
    fn watch(app: &AppHandle) {
        if WATCHING.swap(true, Ordering::SeqCst) { return; }
        let app = app.clone();
        std::thread::spawn(move || for turn in 0u64.. {
            std::thread::sleep(Duration::from_millis(40));
            let _ = app.run_on_main_thread(move || {
                if turn % 3 == 0 { seen(false); }
                let at = NSEvent::mouseLocation();
                let on = PANELS.with_borrow(|all| {
                    for p in all {
                        let NSPoint { x, y } = at;
                        let on = p.window.isVisible() && p.island.is_some_and(|[l, t, w, h]| { let (x, y) = (x - p.frame.origin.x, p.frame.origin.y + p.frame.size.height - y); x >= l && x < l + w && y >= t && y < t + h });
                        if p.window.ignoresMouseEvents() == on { p.window.setIgnoresMouseEvents(!on); }
                    }
                    all.iter().any(|p| p.window.isVisible())
                });
                if !on { WATCHING.store(false, Ordering::SeqCst); }
            });
            if !WATCHING.load(Ordering::SeqCst) { return; }
        });
    }
}
