mod ax;
mod look;

use ax::El;
use block2::RcBlock;
use look::{Found, Reader};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSEvent, NSEventMask, NSEventModifierFlags, NSEventType, NSRunningApplication, NSScreen, NSWindow, NSWorkspace};
use objc2_core_foundation::{CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType, CGPoint};
use objc2_core_graphics::{CGEvent, CGEventField, CGEventFlags, CGEventType, CGMouseButton, CGPreflightScreenCaptureAccess, CGRequestScreenCaptureAccess, CGScrollEventUnit, CGWindowListCopyWindowInfo, CGWindowListOption};
use objc2_foundation::{NSBundle, NSPoint, NSString, NSURL};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

type Res<T> = Result<T, String>;
static OUT: OnceLock<Mutex<UnixStream>> = OnceLock::new();
/// What Orson itself does mustn't look like the user doing it.
static LISTENING: AtomicBool = AtomicBool::new(false);

fn say(v: &Value) { if let Some(o) = OUT.get() && writeln!(o.lock().unwrap(), "{v}").is_err() { std::process::exit(0); } }
fn nap(ms: u64) { std::thread::sleep(Duration::from_millis(ms)); }

pub fn main() {
    let me = std::env::current_exe().and_then(|p| p.canonicalize()).unwrap_or_default();
    // What agents start is in their sandbox, and stays there. The system starts the real one, outside.
    if sandboxed(std::process::id() as i32) { eprintln!("This doesn't work from inside a sandbox."); std::process::exit(1); }
    let Some(s) = std::env::args().nth(1).and_then(|p| UnixStream::connect(p).ok()) else {
        eprintln!("Orson Code starts this when agents use your apps. There's nothing to see here.");
        std::process::exit(1);
    };
    if !is_orson(&s, &me) { eprintln!("Only the Orson Code this came with can use it."); std::process::exit(1); }
    let from = s.try_clone().expect("a socket can be shared");
    let _ = OUT.set(Mutex::new(s));

    let mtm = MainThreadMarker::new().expect("this is the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    std::thread::spawn(move || {
        let mut hands = Hands::default();
        for line in BufReader::new(from).lines() {
            let Ok(v) = line.map_err(|_| ()).and_then(|l| serde_json::from_str::<Value>(&l).map_err(|_| ())) else { break };
            let r = objc2::rc::autoreleasepool(|_| hands.go(&v));
            say(&match r { Ok(a) => json!({ "id": v["id"], "ok": a }), Err(e) => json!({ "id": v["id"], "error": e }) });
        }
        // Orson has gone, or wants this to.
        hands.free(None);
        std::process::exit(0);
    });
    app.run();
}

/// macOS allows things to a program by what's in it, so a copy of this one may do the same. Nobody can
/// change what it does, though: it's signed for the hardened runtime. So it's up to this to be careful.
fn sandboxed(pid: i32) -> bool {
    unsafe extern "C" { fn sandbox_check(pid: i32, operation: *const std::ffi::c_char, kind: i32, ...) -> i32; }
    // SAFETY: without an operation it only says whether there's a sandbox at all.
    unsafe { sandbox_check(pid, std::ptr::null(), 0) != 0 }
}
/// The program at the other end has to be the Orson Code this came with, which has the same one inside,
/// and not in an agent's sandbox.
fn is_orson(s: &UnixStream, me: &Path) -> bool {
    unsafe extern "C" {
        fn getsockopt(fd: i32, level: i32, name: i32, value: *mut std::ffi::c_void, len: *mut u32) -> i32;
        fn proc_pidpath(pid: i32, buffer: *mut std::ffi::c_void, size: u32) -> i32;
    }
    // SOL_LOCAL and LOCAL_PEERPID.
    let (mut pid, mut len, mut path) = (0i32, 4u32, vec![0u8; 4096]);
    // SAFETY: both write no more than the sizes they're given.
    let n = unsafe { if getsockopt(s.as_raw_fd(), 0, 2, (&raw mut pid).cast(), &mut len) != 0 { return false; } proc_pidpath(pid, path.as_mut_ptr().cast(), 4096) };
    if sandboxed(pid) { return false; }
    let Ok(n) = usize::try_from(n) else { return false };
    let Some(other) = std::str::from_utf8(&path[..n]).ok().filter(|p| !p.is_empty()).and_then(|p| Path::new(p).canonicalize().ok()) else { return false };
    // Orson Code.app/Contents/MacOS/orson-code, next to Contents/Helpers/Orson Hands.app/Contents/MacOS/orson-hands
    let Some(contents) = other.ancestors().nth(2).filter(|c| other == c.join("MacOS/orson-code")) else { return false };
    std::fs::read(contents.join("Helpers/Orson Hands.app/Contents/MacOS/orson-hands")).is_ok_and(|theirs| std::fs::read(me).is_ok_and(|mine| mine == theirs))
}

// ---- What the user does

/// Hear when they click or type anywhere, for as long as this runs.
fn listen() {
    if LISTENING.swap(true, Ordering::SeqCst) { return; }
    dispatch(|| {
        thread_local! { static MONITOR: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) }; static ESC: RefCell<Option<Instant>> = const { RefCell::new(None) }; static TOLD: RefCell<Option<(String, Instant)>> = const { RefCell::new(None) }; }
        let block = RcBlock::new(|e: NonNull<NSEvent>| {
            // SAFETY: the system passes an event that lives through this call.
            let e = unsafe { e.as_ref() };
            if e.CGEvent().is_some_and(|c| ours(&c)) { return; }
            let mut app = None;
            let mut at = None;
            if e.r#type() == NSEventType::KeyDown {
                if e.keyCode() == 53 && !e.isARepeat() {
                    let twice = ESC.with_borrow_mut(|last| last.replace(Instant::now()).is_some_and(|t| t.elapsed() < Duration::from_millis(500)));
                    if twice { ESC.set(None); say(&json!({ "esc": true })); return; }
                }
                // Those are mostly for the system, like switching to another app.
                if !e.modifierFlags().contains(NSEventModifierFlags::Command) { app = NSWorkspace::sharedWorkspace().frontmostApplication().and_then(|a| a.bundleIdentifier()).map(|s| s.to_string()); }
            } else if let Some(p) = CGEvent::new(None).map(|c| CGEvent::location(Some(&c))) {
                at = Some([p.x, p.y]);
                // The menu bar is that of the app in front.
                app = under(p).and_then(|w| if w.layer == 24 { NSWorkspace::sharedWorkspace().frontmostApplication().and_then(|a| a.bundleIdentifier()).map(|s| s.to_string()) } else { id_of(w.pid) });
            }
            let Some(app) = app else { return };
            let again = TOLD.with_borrow(|t| t.as_ref().is_some_and(|(a, t)| *a == app && t.elapsed() < Duration::from_millis(300)));
            if again { return; }
            TOLD.set(Some((app.clone(), Instant::now())));
            say(&json!({ "touched": app, "at": at }));
        });
        MONITOR.set(NSEvent::addGlobalMonitorForEventsMatchingMask_handler(NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown | NSEventMask::KeyDown, &block));
    });
}
/// Do something on the main thread.
fn dispatch(f: impl FnOnce() + Send + 'static) {
    #[link(name = "System")]
    unsafe extern "C" { static _dispatch_main_q: std::ffi::c_void; fn dispatch_async_f(q: *const std::ffi::c_void, context: *mut std::ffi::c_void, work: extern "C" fn(*mut std::ffi::c_void)); }
    extern "C" fn run(c: *mut std::ffi::c_void) { let f: Box<Box<dyn FnOnce()>> = unsafe { Box::from_raw(c.cast()) }; f(); }
    let f: Box<Box<dyn FnOnce()>> = Box::new(Box::new(f));
    // SAFETY: `run` takes back exactly what's given here, once.
    unsafe { dispatch_async_f(&raw const _dispatch_main_q, Box::into_raw(f).cast(), run) }
}

struct Win { id: u32, pid: i32, layer: i64, at: [f64; 4] }
/// Every window, front to back.
fn windows(shown: bool) -> Vec<Win> {
    let which = CGWindowListOption::ExcludeDesktopElements | if shown { CGWindowListOption::OptionOnScreenOnly } else { CGWindowListOption::OptionAll };
    let Some(list) = CGWindowListCopyWindowInfo(which, 0) else { return vec![] };
    // SAFETY: that's what this list holds, going by its documentation.
    let list: CFRetained<CFArray<CFDictionary<CFString, CFType>>> = unsafe { CFRetained::cast_unchecked(list) };
    list.iter().filter_map(|w| {
        let n = |d: &CFDictionary<CFString, CFType>, k: &'static str| d.get(&CFString::from_static_str(k)).and_then(|v| v.downcast_ref::<CFNumber>().and_then(|n| n.as_f64()));
        let b = w.get(&CFString::from_static_str("kCGWindowBounds"))?;
        // SAFETY: the same.
        let b: &CFDictionary<CFString, CFType> = unsafe { &*(&raw const *b.downcast_ref::<CFDictionary>()?).cast() };
        Some(Win { id: n(&w, "kCGWindowNumber")? as u32, pid: n(&w, "kCGWindowOwnerPID")? as i32, layer: n(&w, "kCGWindowLayer")? as i64, at: [n(b, "X")?, n(b, "Y")?, n(b, "Width")?, n(b, "Height")?] })
    }).collect()
}
/// The window that gets a click there. Only macOS knows: its notifications, the Dock and Orson's own
/// cursors lie over the whole screen, invisibly, and let clicks through.
fn under(p: CGPoint) -> Option<Win> {
    let mtm = MainThreadMarker::new()?;
    let tall = NSScreen::screens(mtm).firstObject()?.frame().size.height;
    let n = NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(NSPoint::new(p.x, tall - p.y), 0, mtm);
    windows(true).into_iter().find(|w| w.id as isize == n)
}
/// Whether it's still there. Asking macOS for the running app instead now and then says no when it is.
fn runs(pid: i32) -> bool {
    unsafe extern "C" { fn kill(pid: i32, signal: i32) -> i32; }
    // SAFETY: 0 isn't a signal, it only asks.
    pid > 0 && unsafe { kill(pid, 0) == 0 }
}
fn id_of(pid: i32) -> Option<String> { NSRunningApplication::runningApplicationWithProcessIdentifier(pid).and_then(|a| a.bundleIdentifier()).map(|s| s.to_string()) }

// ---- Apps

fn info(a: &NSRunningApplication) -> Value { json!({ "id": a.bundleIdentifier().map(|s| s.to_string()).unwrap_or_default(), "name": a.localizedName().map(|s| s.to_string()).unwrap_or_default(), "path": a.bundleURL().and_then(|u| u.path()).map(|s| s.to_string()).unwrap_or_default(), "pid": a.processIdentifier() }) }
fn open_apps() -> Vec<Retained<NSRunningApplication>> { NSWorkspace::sharedWorkspace().runningApplications().iter().filter(|a| a.activationPolicy() == NSApplicationActivationPolicy::Regular && !a.isTerminated()).collect() }
fn at_path(p: &Path) -> Res<Value> {
    let id = NSBundle::bundleWithPath(&NSString::from_str(&p.to_string_lossy())).and_then(|b| b.bundleIdentifier()).map(|s| s.to_string()).unwrap_or_default();
    if let Some(a) = open_apps().iter().find(|a| !id.is_empty() && a.bundleIdentifier().is_some_and(|b| b.to_string() == id)) { return Ok(info(a)); }
    Ok(json!({ "id": id, "name": p.file_stem().unwrap_or_default().to_string_lossy(), "path": p, "pid": 0 }))
}
fn find(name: &str) -> Res<Value> {
    let name = name.trim().trim_end_matches(".app");
    if name.is_empty() || name.contains('/') { return Err("That isn't the name of an app.".into()); }
    if let Some(a) = open_apps().iter().find(|a| a.localizedName().is_some_and(|n| n.to_string().eq_ignore_ascii_case(name)) || a.bundleIdentifier().is_some_and(|b| b.to_string().eq_ignore_ascii_case(name))) { return Ok(info(a)); }
    let home = std::env::var("HOME").unwrap_or_default();
    for dir in ["/Applications", "/System/Applications", "/System/Applications/Utilities", "/Applications/Utilities", &format!("{home}/Applications"), "/System/Volumes/Preboot/Cryptexes/App/System/Applications", "/Applications/Xcode.app/Contents/Developer/Applications"] {
        let Ok(all) = std::fs::read_dir(dir) else { continue };
        if let Some(p) = all.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "app") && p.file_stem().is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case(name))) { return at_path(&p); }
    }
    Err(format!("There's no app called {name:?} here. These are open: {}.", open_apps().iter().filter_map(|a| a.localizedName()).map(|n| n.to_string()).collect::<Vec<_>>().join(", ")))
}
fn browser() -> Res<Value> {
    let p = NSURL::URLWithString(&NSString::from_str("https://example.com")).and_then(|u| NSWorkspace::sharedWorkspace().URLForApplicationToOpenURL(&u)).and_then(|u| u.path()).ok_or("There's no browser here.")?;
    at_path(&PathBuf::from(p.to_string()))
}
/// Start it, without bringing it to the front.
fn open(app: &str, path: &str, url: Option<&str>) -> Res<Value> {
    let mut c = Command::new("/usr/bin/open");
    c.arg("-g");
    // Not every app is one macOS knows by its id.
    if path.is_empty() { c.args(["-b", app]); } else { c.args(["-a", path]); }
    if let Some(u) = url { c.arg(u); }
    let o = c.output().map_err(|e| e.to_string())?;
    if !o.status.success() { return Err(String::from_utf8_lossy(&o.stderr).trim().to_string()); }
    let begun = Instant::now();
    while begun.elapsed() < Duration::from_secs(12) {
        if let Some(a) = open_apps().iter().find(|a| if app.is_empty() { a.bundleURL().and_then(|u| u.path()).is_some_and(|p| p.to_string() == path) } else { a.bundleIdentifier().is_some_and(|b| b.to_string() == app) }) {
            let pid = a.processIdentifier();
            if window(pid).is_ok() { nap(if url.is_some() { 1200 } else { 400 }); return Ok(json!({ "pid": pid })); }
        }
        nap(200);
    }
    Err("It didn't open a window.".into())
}

fn window(pid: i32) -> Res<(El, El)> {
    let app = El::app(pid).ok_or("It isn't open.")?;
    let real = |w: &El| w.text("AXRole") == "AXWindow" || w.text("AXRole") == "AXSheet";
    let w = app.el("AXFocusedWindow").filter(real).or_else(|| app.el("AXMainWindow").filter(real)).or_else(|| app.els("AXWindows").into_iter().find(|w| real(w) && !w.yes("AXMinimized")));
    w.map(|w| (app, w)).ok_or("It has no window open that Orson can see. It could be minimized or on another desktop. Try orson-apps open.".into())
}

// ---- Working in them

/// `woken` are the apps that were told someone is reading along, so they describe their pages.
#[derive(Default)]
struct Hands { found: HashMap<i32, Vec<Found>>, woken: HashMap<i32, bool> }

impl Hands {
    fn go(&mut self, v: &Value) -> Res<Value> {
        let s = |k: &str| v[k].as_str().unwrap_or_default();
        let pid = v["pid"].as_i64().unwrap_or(0) as i32;
        let what = s("do");
        if what == "able" {
            let ask = s("ask");
            let press = ax::trusted(ask == "press");
            if press { listen(); }
            return Ok(json!({ "possible": true, "press": press, "see": if ask == "see" { CGRequestScreenCaptureAccess() } else { CGPreflightScreenCaptureAccess() } }));
        }
        match what { "apps" => return Ok(open_apps().iter().map(|a| info(a)).collect()), "find" => return find(s("name")), "browser" => return browser(), _ => {} }
        if !ax::trusted(false) { return Err("macOS doesn't let Orson use other apps yet.".into()); }
        match what {
            "open" => open(s("app"), s("path"), v["url"].as_str()),
            "free" => { self.free(Some(pid)); Ok(Value::Null) }
            "look" => self.look(pid, s("app"), v["picture"].as_str()),
            "press" => self.press(pid, v),
            "type" => self.write(pid, v),
            "key" => self.key(pid, s("key")),
            "scroll" => self.scroll(pid, v["n"].as_u64().unwrap_or(0) as usize, s("way") == "up"),
            "menu" => menu(pid, &v["path"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>()).unwrap_or_default()),
            _ => Err("Orson's hands don't know that one. Update Orson Code.".into()),
        }
    }

    /// Browsers and Electron apps only say what's on a page once somebody asks.
    fn wake(&mut self, pid: i32, id: &str) {
        if self.woken.contains_key(&pid) { return; }
        let Some(app) = El::app(pid) else { return };
        let chrome = ["com.google.Chrome", "org.chromium", "com.brave", "com.microsoft.edgemac", "company.thebrowser", "com.vivaldi", "com.operasoftware"].iter().any(|p| id.starts_with(p));
        let on = app.turn("AXManualAccessibility", true) || (chrome && app.turn("AXEnhancedUserInterface", true));
        self.woken.insert(pid, on);
        if on { nap(700); }
    }
    fn free(&mut self, pid: Option<i32>) {
        let all: Vec<i32> = pid.map_or_else(|| self.woken.keys().copied().collect(), |p| vec![p]);
        for p in all {
            self.found.remove(&p);
            if self.woken.remove(&p) == Some(true) && let Some(a) = El::app(p) { a.turn("AXManualAccessibility", false); a.turn("AXEnhancedUserInterface", false); }
        }
    }
    fn look(&mut self, pid: i32, id: &str, picture: Option<&str>) -> Res<Value> {
        if !runs(pid) { return Err("It isn't open any more.".into()); }
        let first = !self.found.contains_key(&pid);
        self.wake(pid, id);
        let (app, w) = window(pid)?;
        let mut r = Reader::new();
        let mut view = r.window(&app, &w);
        // A web page only starts to describe itself once somebody asks, and that takes a moment.
        let begun = Instant::now();
        while first && begun.elapsed() < Duration::from_secs(3) {
            nap(250);
            let mut again = Reader::new();
            let now = again.window(&app, &w);
            let same = now == view;
            (r, view) = (again, now);
            if same && begun.elapsed() > Duration::from_millis(700) { break; }
        }
        self.found.insert(pid, r.found);
        if let Some(file) = picture && CGPreflightScreenCaptureAccess() { shoot(pid, w.at(), file); }
        Ok(view)
    }
    /// The one the agent means, if it still is what the agent and the user think it is.
    fn found(&self, pid: i32, v: &Value) -> Res<&Found> {
        let n = v["n"].as_u64().unwrap_or(0) as usize;
        let f = n.checked_sub(1).and_then(|i| self.found.get(&pid)?.get(i)).ok_or("That's gone. Look again.")?;
        let now = Reader::new().again(&f.el);
        let same = now.as_ref().is_some_and(|(role, name)| *role == f.role && *name == f.name) && v["role"] == f.role && v["name"] == f.name.as_str();
        if same { Ok(f) } else { Err("The window has changed since you last looked. Look again.".into()) }
    }

    fn press(&self, pid: i32, v: &Value) -> Res<Value> {
        let f = self.found(pid, v)?;
        f.el.act("AXScrollToVisible");
        let can = f.el.actions();
        let has = |a: &str| can.iter().any(|x| x == a);
        let done = match f.role {
            "text field" | "search field" | "text area" => f.el.turn("AXFocused", true),
            "row" => f.el.turn("AXSelected", true),
            _ => ["AXPress", "AXPick", "AXOpen", "AXConfirm"].iter().any(|a| has(a) && f.el.act(a)),
        };
        if done { return Ok(Value::Null); }
        let [x, y, w, h] = f.el.at();
        if w < 1.0 || h < 1.0 { return Err("It isn't on the screen.".into()); }
        click(pid, CGPoint { x: x + w / 2.0, y: y + h / 2.0 })?;
        Ok(json!({ "note": "It doesn't say it can be pressed, so Orson clicked on it. See whether that worked." }))
    }

    fn write(&self, pid: i32, v: &Value) -> Res<Value> {
        let (f, s) = (self.found(pid, v)?, v["text"].as_str().unwrap_or_default());
        if f.el.text("AXSubrole") == "AXSecureTextField" { return Err("Passwords are for the user to type.".into()); }
        f.el.act("AXScrollToVisible");
        f.el.turn("AXFocused", true);
        let before = f.el.text("AXValue");
        let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        // Some put a phone number or a date in their own way.
        let arrived = || { nap(120); let now = f.el.text("AXValue"); flat(&now) == flat(s) || (now != before && !now.trim().is_empty()) };
        if f.el.can_set("AXValue") && f.el.write("AXValue", s) && arrived() { return Ok(Value::Null); }
        f.el.select(0, before.encode_utf16().count() as isize);
        if f.el.can_set("AXSelectedText") && f.el.write("AXSelectedText", s) && arrived() { return Ok(Value::Null); }
        keys(pid, s)?;
        Ok(if arrived() { Value::Null } else { json!({ "note": "Orson typed it, but can't tell whether it arrived. See for yourself." }) })
    }

    fn key(&self, pid: i32, key: &str) -> Res<Value> {
        let app = El::app(pid).ok_or("It isn't open.")?;
        // A shortcut is nearly always something in the menu bar, and that works in the background.
        if let Some(rest) = key.strip_prefix("cmd+") {
            let (shift, k) = rest.strip_prefix("shift+").map_or((false, rest), |k| (true, k));
            if let Some(i) = shortcut(&app, k, shift) { return if i.act("AXPress") { Ok(Value::Null) } else { Err("That isn't possible right now.".into()) }; }
        }
        if let Some(e) = app.el("AXFocusedUIElement") {
            let does = match key { "return" | "enter" => "AXConfirm", "escape" => "AXCancel", _ => "" };
            if !does.is_empty() && e.actions().iter().any(|a| a == does) && e.act(does) { return Ok(Value::Null); }
        }
        if key == "escape" && let Ok((_, w)) = window(pid) && let Some(c) = w.el("AXCancelButton") && c.act("AXPress") { return Ok(Value::Null); }
        stroke(pid, key)?;
        let front = NSWorkspace::sharedWorkspace().frontmostApplication().is_some_and(|a| a.processIdentifier() == pid);
        Ok(if front { Value::Null } else { json!({ "note": "Some apps only listen to keys while they're in front, and this one isn't. If nothing changed, press a button instead." }) })
    }

    fn scroll(&self, pid: i32, n: usize, up: bool) -> Res<Value> {
        let (_, w) = window(pid)?;
        // The part it asked for, or else the biggest one that scrolls.
        let from = n.checked_sub(1).and_then(|i| self.found.get(&pid)?.get(i)).map(|f| f.el.clone());
        let area = match from { Some(e) => around(e), None => { let mut best = None; biggest(&w, 9, &mut best); best.map(|(_, e)| e) } }.ok_or("Nothing in this window scrolls.")?;
        let bar = area.el("AXVerticalScrollBar");
        let before = bar.as_ref().map(|b| b.text("AXValue"));
        let moved = || { nap(150); bar.as_ref().map(|b| b.text("AXValue")) != before };
        // How far a page is, going by how much of it shows.
        let [_, _, _, shown] = area.at();
        let whole = area.els("AXChildren").iter().map(|k| k.at()[3]).fold(0.0, f64::max);
        if let Some(b) = &bar && whole > shown && shown > 0.0 {
            let now = b.text("AXValue").parse::<f64>().unwrap_or(0.0);
            let next = (now + shown * 0.85 / (whole - shown) * if up { -1.0 } else { 1.0 }).clamp(0.0, 1.0);
            if b.set("AXValue", CFNumber::new_f64(next).as_ref()) && moved() { return Ok(Value::Null); }
        }
        if area.act(if up { "AXScrollUpByPage" } else { "AXScrollDownByPage" }) && moved() { return Ok(Value::Null); }
        if let Some(b) = &bar && let Some(k) = b.els("AXChildren").into_iter().find(|k| k.text("AXSubrole") == if up { "AXDecrementPage" } else { "AXIncrementPage" }) && k.act("AXPress") && moved() { return Ok(Value::Null); }
        let [x, y, wide, high] = area.at();
        let lines = (high * 0.8) as i32;
        let e = CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Pixel, 1, if up { lines } else { -lines }, 0, 0).ok_or("Couldn't scroll.")?;
        CGEvent::set_location(Some(&e), CGPoint { x: x + wide / 2.0, y: y + high / 2.0 });
        post(pid, &e);
        Ok(if bar.is_some() && !moved() { json!({ "note": "It didn't move. This may be the end of it." }) } else { Value::Null })
    }
}

fn around(e: El) -> Option<El> { let mut e = e; for _ in 0..30 { if e.text("AXRole") == "AXScrollArea" { return Some(e); } e = e.el("AXParent")?; } None }
fn biggest(e: &El, deep: usize, best: &mut Option<(f64, El)>) {
    for k in e.els("AXChildren").into_iter().take(60) {
        let [_, _, w, h] = k.at();
        if k.text("AXRole") == "AXScrollArea" { if best.as_ref().is_none_or(|b| w * h > b.0) { *best = Some((w * h, k.clone())); } }
        else if deep > 0 { biggest(&k, deep - 1, best); }
    }
}
/// The menu item with this shortcut.
fn shortcut(app: &El, k: &str, shift: bool) -> Option<El> {
    fn within(m: &El, k: &str, mods: i64, deep: usize) -> Option<El> {
        for i in m.els("AXChildren") {
            let (c, on) = (i.text("AXMenuItemCmdChar"), i.text("AXMenuItemCmdModifiers"));
            if !c.is_empty() && c.eq_ignore_ascii_case(k) && on.parse() == Ok(mods) { return Some(i).filter(|i| i.yes("AXEnabled")); }
            if deep > 0 && let Some(x) = within(&i, k, mods, deep - 1) { return Some(x); }
        }
        None
    }
    // The first menu is Apple's.
    app.el("AXMenuBar")?.els("AXChildren").iter().skip(1).find_map(|m| within(m, k, i64::from(shift), 3))
}
fn menu(pid: i32, path: &[&str]) -> Res<Value> {
    let app = El::app(pid).ok_or("It isn't open.")?;
    let clean = |s: &str| s.trim().trim_end_matches('…').trim_end_matches("...").to_lowercase();
    let mut at = app.el("AXMenuBar").ok_or("It has no menu bar.")?;
    let mut names = vec![];
    for (i, part) in path.iter().enumerate() {
        let mut kids: Vec<El> = at.els("AXChildren");
        // An item holds its menu, and the menu holds the items.
        if kids.len() == 1 && kids[0].text("AXRole") == "AXMenu" { kids = kids[0].els("AXChildren"); }
        if i == 0 { kids = kids.into_iter().skip(1).collect(); }
        names = kids.iter().map(|k| k.text("AXTitle")).filter(|t| !t.is_empty()).collect();
        at = kids.into_iter().find(|k| clean(&k.text("AXTitle")) == clean(part)).ok_or_else(|| format!("There's no {part:?}. There is: {}.", names.join(", ")))?;
    }
    if path.is_empty() { return Err("Say which one, like 'File > Save'.".into()); }
    let under = at.els("AXChildren");
    if let Some(m) = under.first() {
        names = m.els("AXChildren").iter().map(|k| k.text("AXTitle")).filter(|t| !t.is_empty()).collect();
        return Err(format!("{} is a menu. It has: {}.", path.last().unwrap_or(&""), names.join(", ")));
    }
    if !at.yes("AXEnabled") { return Err(format!("{} is greyed out.", path.last().unwrap_or(&""))); }
    if at.act("AXPress") { Ok(Value::Null) } else { Err("That didn't work.".into()) }
}

// ---- Where an app can't be asked, do what a mouse and a keyboard would. Only that app gets it, so the user's own aren't moved.

/// Marks what an agent does, or it would look like the user stepping in.
const MARK: i64 = 0x0A50_4E11;
fn mark(e: &CGEvent) { CGEvent::set_integer_value_field(Some(e), CGEventField::EventSourceUserData, MARK); }
fn ours(e: &CGEvent) -> bool { CGEvent::integer_value_field(Some(e), CGEventField::EventSourceUserData) == MARK }
fn post(pid: i32, e: &CGEvent) { mark(e); CGEvent::post_to_pid(pid, Some(e)); }
fn click(pid: i32, at: CGPoint) -> Res<()> {
    let id = windows(true).into_iter().find(|w| w.pid == pid && w.layer < 102 && at.x >= w.at[0] && at.x < w.at[0] + w.at[2] && at.y >= w.at[1] && at.y < w.at[1] + w.at[3]).map(|w| w.id);
    for kind in [CGEventType::MouseMoved, CGEventType::LeftMouseDown, CGEventType::LeftMouseUp] {
        let e = CGEvent::new_mouse_event(None, kind, at, CGMouseButton::Left).ok_or("Couldn't click.")?;
        CGEvent::set_integer_value_field(Some(&e), CGEventField::MouseEventClickState, 1);
        if let Some(id) = id { for f in [CGEventField::MouseEventWindowUnderMousePointer, CGEventField::MouseEventWindowUnderMousePointerThatCanHandleThisEvent] { CGEvent::set_integer_value_field(Some(&e), f, i64::from(id)); } }
        post(pid, &e);
        nap(40);
    }
    Ok(())
}
/// Type words, whatever keyboard the user has.
fn keys(pid: i32, s: &str) -> Res<()> {
    for part in s.encode_utf16().collect::<Vec<_>>().chunks(18) {
        for down in [true, false] {
            let e = CGEvent::new_keyboard_event(None, 0, down).ok_or("Couldn't type.")?;
            // SAFETY: the length is that of the text it points to.
            unsafe { CGEvent::keyboard_set_unicode_string(Some(&e), part.len() as _, part.as_ptr()) };
            post(pid, &e);
        }
        nap(12);
    }
    Ok(())
}
fn stroke(pid: i32, key: &str) -> Res<()> {
    let mut flags = CGEventFlags(0);
    let mut k = key;
    while let Some((m, rest)) = k.split_once('+').filter(|(_, r)| !r.is_empty()) { flags |= if m == "cmd" { CGEventFlags::MaskCommand } else { CGEventFlags::MaskShift }; k = rest; }
    let code = match k {
        "return" => 36, "enter" => 76, "escape" => 53, "tab" => 48, "space" => 49, "delete" => 51, "forwarddelete" => 117, "up" => 126, "down" => 125, "left" => 123, "right" => 124,
        "pageup" => 116, "pagedown" => 121, "home" => 115, "end" => 119, "a" => 0, "f" => 3, "l" => 37, "n" => 45, "o" => 31, "p" => 35, "q" => 12, "r" => 15, "s" => 1, "t" => 17, "w" => 13, "z" => 6,
        "[" => 33, "]" => 30, "=" => 24, "-" => 27, "0" => 29, "1" => 18, "2" => 19, "3" => 20, "4" => 21, "5" => 23, "6" => 22, "7" => 26, "8" => 28, "9" => 25,
        _ => return Err("There's no such key.".into()),
    };
    for down in [true, false] {
        let e = CGEvent::new_keyboard_event(None, code, down).ok_or("Couldn't press it.")?;
        CGEvent::set_flags(Some(&e), flags);
        post(pid, &e);
        nap(30);
    }
    Ok(())
}
/// A picture of one window, even if others are on top of it.
fn shoot(pid: i32, at: [f64; 4], file: &str) {
    let off = |w: &Win| w.at.iter().zip(at).map(|(a, b)| (a - b).abs()).sum::<f64>();
    let Some(w) = windows(false).into_iter().filter(|w| w.pid == pid && w.layer == 0).min_by(|a, b| off(a).total_cmp(&off(b))) else { return };
    let ok = Command::new("/usr/sbin/screencapture").args(["-x", "-o", "-l", &w.id.to_string(), file]).status().is_ok_and(|s| s.success());
    // Agents pay for every pixel, and don't need all of a Retina screen's.
    if ok { let _ = Command::new("/usr/bin/sips").args(["-Z", "1500", file]).output(); }
}

#[cfg(debug_assertions)]
#[allow(dead_code)]
/// For the test, which has a window of its own to practice on.
pub mod practice {
    use super::*;
    pub struct Practice(Hands);
    impl Practice {
        pub fn new() -> Practice { Practice(Hands::default()) }
        /// Without asking for permission, which nobody needs for their own windows.
        pub fn go(&mut self, v: &Value) -> Res<Value> {
            let pid = std::process::id() as i32;
            match v["do"].as_str().unwrap_or_default() {
                "look" => self.0.look(pid, "", None), "press" => self.0.press(pid, v), "type" => self.0.write(pid, v), "key" => self.0.key(pid, v["key"].as_str().unwrap_or_default()),
                "scroll" => self.0.scroll(pid, v["n"].as_u64().unwrap_or(0) as usize, v["way"] == "up"), "menu" => menu(pid, &v["path"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>()).unwrap_or_default()),
                _ => Err("no".into()),
            }
        }
        pub fn find(name: &str) -> Res<Value> { super::find(name) }
        pub fn windows() -> usize { super::windows(true).len() }
        pub fn id_of(pid: i32) -> Option<String> { super::id_of(pid) }
        /// Whose window gets a click there.
        pub fn under(x: f64, y: f64) -> Option<i32> { super::under(CGPoint { x, y }).map(|w| w.pid) }
        /// Whether a key counts as an agent's, before and after it's marked.
        pub fn marks() -> (bool, bool) { let e = CGEvent::new_keyboard_event(None, 53, true).unwrap(); let before = super::ours(&e); super::mark(&e); (before, super::ours(&e)) }
    }
}
