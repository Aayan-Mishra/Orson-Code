//! The window around the engine. Everything that matters happens in the engine: this carries
//! calls and news between it and the interface, and does what only a desktop app can.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(target_os = "macos")]
mod desk;
mod island;
mod pages;

use orson::types::{Look, Notice, Push, Settings, Theme};
use orson::{Call, Engine, link};
use serde_json::Value;
use std::sync::{Arc, Mutex};
use tauri::ipc::Channel;
use tauri::window::Color;
use tauri::{AppHandle, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;

/// Where the interface listens. It asks for everything there is once it does, so what comes before can go.
#[derive(Default)]
struct Listener(Mutex<Option<Channel<Push>>>);

#[tauri::command]
fn subscribe(on: Channel<Push>, listener: State<'_, Listener>) { pages::close_all(); *listener.0.lock().unwrap() = Some(on); }

/// Off the main thread, since some calls wait for git or a download.
#[tauri::command]
async fn call(call: Value, engine: State<'_, Arc<Engine>>) -> Result<Value, String> {
    let engine = engine.inner().clone();
    let work = move || engine.call(serde_json::from_value::<Call>(call).map_err(|e| format!("Orson's window and engine don't understand each other: {e}"))?);
    tauri::async_runtime::spawn_blocking(work).await.map_err(|_| "Orson ran into a bug of its own.".to_string())?
}

/// What Orson is built from, and the thanks its makers are owed.
#[tauri::command]
fn licenses(app: AppHandle) -> Result<(), String> {
    let name = "THIRD-PARTY.txt";
    // On Linux it's next to the program, unless it came as a package.
    let beside = std::env::current_exe().ok().map(|p| p.with_file_name(name)).filter(|p| p.is_file());
    let file = match beside { Some(f) => f, None => app.path().resource_dir().map_err(|e| e.to_string())?.join(name) };
    app.opener().open_path(file.to_string_lossy(), None::<&str>).map_err(|e| e.to_string())
}

/// What agents know about a project, where the user can change it. That's their editor for plain
/// text: .md itself can belong to an app that takes a copy instead, like Notion.
#[tauri::command]
fn open_notes(app: AppHandle, engine: State<'_, Arc<Engine>>, project: String) -> Result<(), String> {
    let file = engine.open_notes(&project)?;
    #[cfg(target_os = "macos")]
    let open = |f: &std::path::Path| std::process::Command::new("/usr/bin/open").arg("-t").arg(f).status().is_ok_and(|s| s.success());
    #[cfg(windows)]
    let open = |f: &std::path::Path| app.opener().open_path(f.to_string_lossy(), Some("notepad")).is_ok();
    #[cfg(not(any(target_os = "macos", windows)))]
    let open = |f: &std::path::Path| app.opener().open_path(f.to_string_lossy(), None::<&str>).is_ok();
    if open(&file) { return Ok(()); }
    app.opener().reveal_item_in_dir(&file).map_err(|e| e.to_string())
}

fn tell(app: &AppHandle, n: &Notice) {
    let _ = app.notification().builder().title(&n.title).body(&n.body).show();
}
fn show(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") { let _ = w.show().and_then(|_| w.unminimize()).and_then(|_| w.set_focus()); }
}
/// The interface has drawn itself. Only the first time counts: later the user may have hidden the window.
#[tauri::command]
fn ready(app: AppHandle) { static ONCE: std::sync::Once = std::sync::Once::new(); ONCE.call_once(|| if let Some(w) = app.get_webview_window("main") { let _ = w.show(); }); }
/// Quit, unless that would cut something short and the user would rather not.
fn quit(app: &AppHandle) {
    let busy = app.state::<Arc<Engine>>().busy();
    if busy == 0 { return app.exit(0); }
    show(app);
    let what = if busy == 1 { "Something is still running".to_string() } else { format!("{busy} things are still running") };
    let app2 = app.clone();
    let mut ask = app.dialog().message("Agents stop where they are. What they changed so far is kept.").title(format!("{what}. Quit anyway?")).kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom("Quit".into(), "Keep Working".into()));
    if let Some(w) = app.get_webview_window("main") { ask = ask.parent(&w); }
    ask.show(move |yes| if yes { app2.exit(0) });
}

/// On a Mac shortcuts belong in the menu bar. Elsewhere the interface listens for them itself.
#[cfg(target_os = "macos")]
fn menu(app: &AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{AboutMetadata, MenuBuilder, MenuItemBuilder, SubmenuBuilder};
    let item = |id: &str, name: &str, key: &str| MenuItemBuilder::with_id(id, name).accelerator(key).build(app);
    let about = AboutMetadata { name: Some("Orson Code".into()), version: Some(app.package_info().version.to_string()), ..Default::default() };
    MenuBuilder::new(app).items(&[
        &SubmenuBuilder::new(app, "Orson Code").about(Some(about)).separator().item(&item("settings", "Settings…", "Cmd+,")?).separator().services().separator().hide().hide_others().show_all().separator().item(&item("quit", "Quit Orson Code", "Cmd+Q")?).build()?,
        &SubmenuBuilder::new(app, "File").item(&item("new", "New Thread", "Cmd+N")?).item(&item("open", "Open Project…", "Cmd+O")?).separator().close_window().build()?,
        &SubmenuBuilder::new(app, "Edit").undo().redo().separator().cut().copy().paste().select_all().build()?,
        &SubmenuBuilder::new(app, "View").item(&item("search", "Search", "Cmd+K")?).separator().item(&item("sidebar", "Show or Hide Sidebar", "Cmd+B")?).item(&item("changes", "Show or Hide Changes", "Cmd+D")?).item(&item("terminal", "Show or Hide Terminal", "Cmd+J")?).separator().item(&item("browser", "Open Browser", "Cmd+L")?).item(&item("reload", "Reload Page", "Cmd+R")?).separator().fullscreen().build()?,
        &SubmenuBuilder::new(app, "Window").minimize().maximize().build()?,
    ]).build()
}

fn theme_of(t: Theme) -> Option<tauri::Theme> { match t { Theme::System => None, Theme::Dark => Some(tauri::Theme::Dark), Theme::Light => Some(tauri::Theme::Light) } }
/// What shows until the interface does, and at the edges while the window grows.
fn backdrop(w: &tauri::WebviewWindow, look: Look) {
    let (dark, light) = match look {
        // From scripts/themes.py.
        Look::Graphite => (0x0b0b0b, 0xededed),
        Look::Midnight => (0x070b12, 0xeaedf3),
        Look::Pine => (0x050d09, 0xe7efeb),
        Look::Ember => (0x0f0905, 0xf1ece6),
        Look::Dusk => (0x0c0910, 0xeeebf2),
        Look::Contrast => (0x000000, 0xffffff),
    };
    let c: u32 = if w.theme().is_ok_and(|t| t == tauri::Theme::Light) { light } else { dark };
    let _ = w.set_background_color(Some(Color((c >> 16) as u8, (c >> 8) as u8, c as u8, 255)));
    // The sidebar lets a little of the desktop through, like other Mac apps. The interface tints it to match (see data-clear). High contrast stays solid.
    #[cfg(target_os = "macos")]
    {
        use std::sync::atomic::{AtomicBool, Ordering};
        use tauri::window::{Effect, EffectState, EffectsBuilder};
        static CLEAR: AtomicBool = AtomicBool::new(false);
        let clear = look != Look::Contrast;
        // Putting it in again would flicker, and this runs on every change of settings.
        if CLEAR.swap(clear, Ordering::Relaxed) != clear {
            let _ = w.set_effects(clear.then(|| EffectsBuilder::new().effect(Effect::Sidebar).state(EffectState::FollowsWindowActiveState).build()));
        }
    }
}
fn open_window(app: &AppHandle, theme: Theme, look: Look) -> tauri::Result<()> {
    let mut w = WebviewWindowBuilder::new(app, "main", WebviewUrl::default()).title("Orson Code").inner_size(1280.0, 820.0).min_inner_size(640.0, 480.0)
        // The interface never leaves the app. Links open in the browser.
        .on_navigation(|url| matches!(url.scheme(), "tauri") || matches!(url.host_str(), Some("tauri.localhost" | "localhost")))
        .disable_drag_drop_handler()
        // An empty window for a moment looks broken. See ready.
        .visible(false)
        // By default macOS suspends a window nobody sees, and it comes back blank and behind.
        .background_throttling(tauri::utils::config::BackgroundThrottlingPolicy::Throttle)
        // Lets tests click without bringing the window to the front.
        .accept_first_mouse(cfg!(debug_assertions));
    #[cfg(target_os = "macos")]
    { w = w.title_bar_style(tauri::TitleBarStyle::Overlay).hidden_title(true).traffic_light_position(tauri::LogicalPosition::new(19.0, 32.0)); }
    w = w.theme(theme_of(theme));
    let w = w.build()?;
    // WebKit stops drawing what nobody can see. Tests look at it from another desktop.
    #[cfg(all(debug_assertions, target_os = "macos"))]
    let _ = w.with_webview(|v| unsafe {
        use objc2::{msg_send, runtime::{AnyObject, Bool}, sel};
        let v = &*v.inner().cast::<AnyObject>();
        let can: Bool = msg_send![v, respondsToSelector: sel!(_setWindowOcclusionDetectionEnabled:)];
        if can.as_bool() { let _: () = msg_send![v, _setWindowOcclusionDetectionEnabled: Bool::NO]; }
    });
    backdrop(&w, look);
    Ok(())
}

/// What the engine starts for work of its own. This program can do it all, except that on Windows
/// one with a window can't be talked to from a terminal. The `orson` command next to it can.
fn helper() -> std::io::Result<std::path::PathBuf> {
    let me = std::env::current_exe()?;
    Ok(Some(me.with_file_name("orson.exe")).filter(|p| cfg!(windows) && p.is_file()).unwrap_or(me))
}

/// WebKit draws with the graphics card, and some versions show nothing at all where that doesn't
/// work: without one, as in many virtual machines, and with NVIDIA's own driver. It has a simpler way.
#[cfg(target_os = "linux")]
fn draw_simply_if_needed() {
    let chosen = ["WEBKIT_DISABLE_DMABUF_RENDERER", "WEBKIT_DISABLE_COMPOSITING_MODE"].iter().any(|k| std::env::var_os(k).is_some());
    let card = std::fs::read_dir("/dev/dri").is_ok_and(|d| d.flatten().any(|f| f.file_name().to_string_lossy().starts_with("renderD")));
    // SAFETY: called once at startup, before any other thread exists.
    if !chosen && (!card || std::path::Path::new("/proc/driver/nvidia/version").exists()) { unsafe { std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1") }; }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = orson::helper(&args) { std::process::exit(code); }
    // Both have to come before anything starts a thread.
    orson::proc::load_shell_env();
    #[cfg(target_os = "linux")]
    draw_simply_if_needed();

    let builder = tauri::Builder::default();
    // macOS may end the page's process to free memory. The engine still has everything, so just load it again.
    #[cfg(target_os = "macos")]
    let builder = builder.on_web_content_process_terminate(|w| { let _ = w.reload(); });
    let app = builder
        .plugin(tauri_plugin_dialog::init()).plugin(tauri_plugin_notification::init()).plugin(tauri_plugin_opener::init())
        .manage(Listener::default())
        .invoke_handler(tauri::generate_handler![ready, subscribe, call, licenses, open_notes, pages::page_open, pages::page_place, pages::page_go, pages::page_now, pages::page_close])
        .setup(|app| {
            let handle = app.handle().clone();
            let data = match std::env::var_os("ORSON_DATA") { Some(d) => d.into(), None => app.path().data_dir()?.join("Orson Code") };
            // The `orson` command may have an engine running. There can only be one, and this one stays longer.
            if link::make_room(&data, false) > 0 {
                let yes = app.dialog().message("Opening Orson Code stops them where they are. What they changed so far is kept.").title("Agents are working for a terminal").kind(MessageDialogKind::Warning)
                    .buttons(MessageDialogButtons::OkCancelCustom("Stop Them and Open".into(), "Not Now".into())).blocking_show();
                if !yes { std::process::exit(0); }
                link::make_room(&data, true);
            }
            let guests = link::Guests::default();
            let (push, too) = (push_to(handle.clone()), guests.clone());
            let started = helper().map_err(|e| e.to_string()).and_then(|me| Engine::start(data.clone(), me, Arc::new(move |p| { too.tell(&p); push(p); })));
            let engine = match started {
                Ok(e) => e,
                Err(why) => { app.dialog().message(why).title("Orson Code can't open").kind(MessageDialogKind::Error).blocking_show(); std::process::exit(1); }
            };
            #[cfg(target_os = "macos")]
            if let Some(hands) = desk::Mac::find(&data) { hands.serve(&engine); engine.give_hands(hands); }
            let Settings { theme, look, .. } = engine.settings();
            // Without it only the command is missing out.
            match link::open(&engine, &data, &guests, true, || {}) { Ok(door) => { app.manage(door); } Err(e) => eprintln!("{e}") }
            // Tests can have a list of their own.
            engine.look_for_newer(&std::env::var("ORSON_RELEASES").ok().filter(|_| cfg!(debug_assertions)).unwrap_or(orson::engine::RELEASES.into()));
            app.manage(engine);
            #[cfg(target_os = "macos")]
            {
                app.set_menu(menu(&handle)?)?;
                app.on_menu_event(|app, e| match e.id().as_ref() { "quit" => quit(app), id => { use tauri::Emitter; show(app); let _ = app.emit("do", id); } });
            }
            open_window(&handle, theme, look)?;
            // If the interface never says so, an empty window is still better than none.
            std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_secs(4)); ready(handle); });
            Ok(())
        })
        .on_window_event(|w, e| if let WindowEvent::CloseRequested { api, .. } = e {
            api.prevent_close();
            // A Mac app keeps going without a window, so agents can finish.
            if cfg!(target_os = "macos") { let _ = w.hide(); } else { quit(w.app_handle()); }
        })
        .build(tauri::generate_context!())
        .expect("the app can start");
    app.run(|app, e| match e {
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => show(app),
        RunEvent::Exit => app.state::<Arc<Engine>>().shutdown(),
        _ => {}
    });
}

fn push_to(app: AppHandle) -> impl Fn(Push) + Send + Sync {
    move |p| {
        match &p {
            Push::Notice { notice } => tell(&app, notice),
            Push::Desk { desk } => island::show(&app, desk),
            Push::Settings { settings } => if let Some(w) = app.get_webview_window("main") { let _ = w.set_theme(theme_of(settings.theme)); backdrop(&w, settings.look); },
            _ => {}
        }
        if let Some(c) = app.state::<Listener>().0.lock().unwrap().as_ref() { let _ = c.send(p); }
    }
}
