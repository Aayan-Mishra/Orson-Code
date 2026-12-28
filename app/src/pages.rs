//! Orson's own browser: websites next to a thread.
//!
//! Tauri gives every web view it makes a way to call into the app, and no website should have
//! one. So these are plain system web views, put straight into the window. They also keep
//! cookies and the like in a store of their own, apart from the interface.
//!
//! Everything here runs on the main thread, which is where Tauri runs commands that aren't async.

use serde::{Deserialize, Serialize};
use tauri::{Url, WebviewWindow};

/// Where in the window, in the interface's own pixels. A scale under 1 makes a page think it has more room.
#[derive(Clone, Copy, Deserialize)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub struct Place { x: f64, y: f64, width: f64, height: f64, scale: f64 }

#[derive(Default, Serialize)]
pub struct Now { url: String, title: String, loading: bool, back: bool, forward: bool, /** It never arrived. */ failed: bool }

/// Show an address in the thread's page.
#[tauri::command]
pub fn page_open(window: WebviewWindow, id: String, url: String, place: Place) -> Result<(), String> {
    let url = Url::parse(&url).ok().filter(|u| matches!(u.scheme(), "http" | "https") && u.has_host()).ok_or("That isn't a web address.")?;
    imp::open(&window, id, url.as_str(), place)
}
/// Put it somewhere, or out of sight.
#[tauri::command]
pub fn page_place(window: WebviewWindow, id: String, place: Option<Place>) -> Result<(), String> { imp::place(&window, &id, place) }
/// Back, forward, reload or stop.
#[tauri::command]
pub fn page_go(id: String, to: String) -> Result<(), String> { imp::go(&id, &to) }
/// What it shows now. None if there is no such page (anymore).
#[tauri::command]
pub fn page_now(id: String) -> Option<Now> { imp::now(&id) }
#[tauri::command]
pub fn page_close(id: String) { imp::close(Some(&id)); }
/// For when the interface starts over and no longer knows about any.
pub fn close_all() { imp::close(None); }

/// Where pages may go. The rest is for the system or for the app itself.
#[cfg(any(target_os = "macos", test))]
fn allowed(url: &str) -> bool { Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https" | "about" | "blob" | "data")) }

#[cfg(target_os = "macos")]
mod imp {
    use super::{Now, Place, allowed};
    use objc2::{msg_send, rc::Retained, runtime::AnyObject};
    use std::cell::RefCell;
    use std::rc::Rc;
    use tauri::{AppHandle, Manager, Webview, WebviewWindow};
    use wry::dpi::{LogicalPosition, LogicalSize};
    use wry::{BackgroundThrottlingPolicy, NewWindowResponse, PageLoadEvent, PermissionResponse, Rect, WebView, WebViewBuilder, WebViewBuilderExtDarwin, WebViewExtMacOS};

    /// Each is a whole browser tab's worth of memory.
    const MOST: usize = 3;
    struct Page { id: String, view: WebView, /** What was asked for, until it starts to arrive. */ asked: Rc<RefCell<Option<String>>> }
    // The last one was used last.
    thread_local! { static PAGES: RefCell<Vec<Page>> = const { RefCell::new(vec![]) }; }

    fn with<T>(id: &str, f: impl FnOnce(&Page) -> T) -> Option<T> { PAGES.with_borrow(|all| all.iter().find(|p| p.id == id).map(f)) }
    fn bounds(p: Place) -> Rect { Rect { position: LogicalPosition::new(p.x, p.y).into(), size: LogicalSize::new(p.width.max(1.0), p.height.max(1.0)).into() } }
    fn load(p: &Page, url: &str) -> Result<(), String> {
        *p.asked.borrow_mut() = Some(url.into());
        p.view.load_url(url).map_err(|e| e.to_string())
    }

    pub fn open(w: &WebviewWindow, id: String, url: &str, at: Place) -> Result<(), String> {
        if with(&id, |_| ()).is_none() {
            let page = make(w, id.clone(), at)?;
            // Dropped once nothing is borrowed, because a page that goes can still call back.
            let old = PAGES.with_borrow_mut(|all| { all.push(page); (all.len() > MOST).then(|| all.remove(0)) });
            drop(old);
        }
        with(&id, |p| load(p, url)).unwrap_or(Ok(()))?;
        place(w, &id, Some(at))
    }
    fn make(w: &WebviewWindow, id: String, at: Place) -> Result<Page, String> {
        let asked = Rc::new(RefCell::new(None));
        let (arrived, died) = (asked.clone(), asked.clone());
        let (app, me) = (w.app_handle().clone(), id.clone());
        let view = WebViewBuilder::new()
            .with_bounds(bounds(at)).with_focused(false).with_data_store_identifier(*b"orson-code-pages")
            .with_navigation_handler(|url| allowed(&url))
            // One page per thread, so what would open in a new tab opens here.
            .with_new_window_req_handler(move |url, _| { if allowed(&url) { later(&app, me.clone(), url); } NewWindowResponse::Deny })
            .with_on_page_load_handler(move |e, _| if matches!(e, PageLoadEvent::Started) { arrived.borrow_mut().take(); })
            .with_on_web_content_process_terminate_handler(move || { died.borrow_mut().get_or_insert_with(String::new); })
            .with_permission_handler(|_| PermissionResponse::Deny)
            // Anything worth keeping can be downloaded in the user's own browser.
            .with_download_started_handler(|_, _| false)
            // Like the main window: lets tests click without bringing it to the front.
            .with_accept_first_mouse(cfg!(debug_assertions))
            .with_back_forward_navigation_gestures(true).with_devtools(true).with_background_throttling(BackgroundThrottlingPolicy::Throttle)
            .build_as_child(w).map_err(|e| format!("Couldn't open a page: {e}"))?;
        let v = view.webview();
        v.setWantsLayer(true);
        // SAFETY: a view that wants a layer has one, and these are plain properties of every CALayer and WKPreferences.
        unsafe {
            // Only what someone clicked may open something, or an ad could replace the page.
            let config: Retained<AnyObject> = msg_send![&*v, configuration];
            let prefs: Retained<AnyObject> = msg_send![&*config, preferences];
            let _: () = msg_send![&*prefs, setJavaScriptCanOpenWindowsAutomatically: false];
            let layer: *mut AnyObject = msg_send![&*v, layer];
            if !layer.is_null() { let _: () = msg_send![layer, setCornerRadius: 8.0f64]; let _: () = msg_send![layer, setMasksToBounds: true]; }
        }
        Ok(Page { id, view, asked })
    }
    /// Not from inside the page's own call, which it's still busy with.
    fn later(app: &AppHandle, id: String, url: String) {
        let app2 = app.clone();
        tauri::async_runtime::spawn(async move { let _ = app2.run_on_main_thread(move || { with(&id, |p| load(p, &url)); }); });
    }

    pub fn place(w: &WebviewWindow, id: &str, at: Option<Place>) -> Result<(), String> {
        let e = |e: wry::Error| e.to_string();
        let Some(at) = at else {
            // The keyboard shouldn't stay with something nobody can see.
            if with(id, |p| p.view.set_visible(false)).is_some() { let _ = AsRef::<Webview>::as_ref(w).set_focus(); }
            return Ok(());
        };
        PAGES.with_borrow_mut(|all| {
            let Some(i) = all.iter().position(|p| p.id == id) else { return Ok(()) };
            let p = all.remove(i);
            all.push(p);
            let (now, rest) = all.split_last().expect("one was just added");
            for p in rest { let _ = p.view.set_visible(false); }
            now.view.set_bounds(bounds(at)).map_err(e)?;
            now.view.zoom(at.scale.clamp(0.2, 1.0)).map_err(e)?;
            now.view.set_visible(true).map_err(e)
        })
    }
    pub fn go(id: &str, to: &str) -> Result<(), String> {
        with(id, |p| {
            let missed = p.asked.borrow().clone();
            match (to, missed) {
                // The page before what never arrived is still there.
                ("back", Some(_)) => { p.asked.borrow_mut().take(); Ok(()) }
                ("back", _) => p.view.go_back(),
                ("forward", _) => p.view.go_forward(),
                ("stop", _) => { unsafe { p.view.webview().stopLoading() }; Ok(()) }
                // What never arrived has to be asked for again.
                (_, Some(url)) if !url.is_empty() => p.view.load_url(&url),
                _ => p.view.reload(),
            }.map_err(|e| e.to_string())
        }).unwrap_or(Ok(()))
    }
    pub fn now(id: &str) -> Option<Now> {
        with(id, |p| {
            let v = p.view.webview();
            // SAFETY: read on the main thread, like all of this.
            let (loading, title) = unsafe { (v.isLoading(), v.title().map(|t| t.to_string()).unwrap_or_default()) };
            let asked = p.asked.borrow().clone();
            let (failed, here) = (!loading && asked.is_some(), p.view.url().unwrap_or_default());
            let back = if failed { !here.is_empty() && asked.as_deref() != Some("") } else { p.view.can_go_back().unwrap_or(false) };
            Now { url: asked.filter(|u| !u.is_empty()).unwrap_or(here), title, loading, back, forward: p.view.can_go_forward().unwrap_or(false), failed }
        })
    }
    pub fn close(id: Option<&str>) {
        let gone: Vec<Page> = PAGES.with_borrow_mut(|all| all.extract_if(.., |p| id.is_none_or(|id| p.id == id)).collect());
        drop(gone);
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::{Now, Place};
    use tauri::WebviewWindow;
    const NOT_YET: &str = "Orson's browser only works on a Mac so far.";
    pub fn open(_: &WebviewWindow, _: String, _: &str, _: Place) -> Result<(), String> { Err(NOT_YET.into()) }
    pub fn place(_: &WebviewWindow, _: &str, _: Option<Place>) -> Result<(), String> { Ok(()) }
    pub fn go(_: &str, _: &str) -> Result<(), String> { Err(NOT_YET.into()) }
    pub fn now(_: &str) -> Option<Now> { None }
    pub fn close(_: Option<&str>) {}
}

#[cfg(test)]
mod tests {
    #[test]
    fn pages_stay_on_the_web() {
        for ok in ["http://localhost:3000/", "https://example.com/a?b#c", "about:blank", "blob:https://example.com/1", "data:text/html,hi"] { assert!(super::allowed(ok), "{ok}"); }
        for no in ["tauri://localhost/", "ipc://localhost/call", "file:///etc/passwd", "mailto:a@example.com", "javascript:alert(1)", "vscode://file/x", ""] { assert!(!super::allowed(no), "{no}"); }
    }
}
