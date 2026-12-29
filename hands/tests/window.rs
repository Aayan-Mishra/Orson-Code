//! A window with a bit of everything in it, which nobody can see, for Orson's hands to work in.
//! No permission is needed for a program's own window, so this runs anywhere. Web pages are run by
//! another program, and menus wait for the app to be in front, so those can only be tried for real.

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
#[path = "../src/mac/mod.rs"]
#[allow(dead_code)]
mod mac;

#[cfg(target_os = "macos")]
fn main() { try_it::main() }

#[cfg(target_os = "macos")]
mod try_it {
    use super::mac::practice::Practice;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, NSObject, Sel};
    use objc2::{ClassType, class, define_class, msg_send, sel};
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
    use serde_json::{Value, json};
    use std::sync::atomic::{AtomicU32, Ordering};

    static HITS: AtomicU32 = AtomicU32::new(0);
    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "OrsonPractice"]
        struct Target;
        impl Target {
            #[unsafe(method(hit:))]
            fn hit(&self, who: &AnyObject) { HITS.fetch_add(1, Ordering::SeqCst); let _: () = unsafe { msg_send![who, setTitle: &*s("Pressed")] }; }
            #[unsafe(method(count:))]
            fn count(&self, _: &AnyObject) { HITS.fetch_add(10, Ordering::SeqCst); }
        }
    );
    fn s(t: &str) -> Retained<NSString> { NSString::from_str(t) }
    fn at(x: f64, y: f64, w: f64, h: f64) -> NSRect { NSRect::new(NSPoint::new(x, y), NSSize::new(w, h)) }
    const NONE: *const AnyObject = std::ptr::null();

    pub fn main() {
        // SAFETY: plain AppKit on the first thread. Each selector and its types are from Apple's documentation.
        let app: Retained<AnyObject> = unsafe {
            let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
            let _: bool = msg_send![&*app, setActivationPolicy: 1isize];
            let make = |c: &AnyClass, f: NSRect| -> Retained<AnyObject> { let a: *mut AnyObject = msg_send![c, alloc]; Retained::from_raw(msg_send![a, initWithFrame: f]).unwrap() };
            let target: Retained<AnyObject> = msg_send![Target::class(), new];
            let w: *mut AnyObject = msg_send![class!(NSWindow), alloc];
            let w: Retained<AnyObject> = Retained::from_raw(msg_send![w, initWithContentRect: at(100.0, 200.0, 700.0, 520.0), styleMask: 3usize, backing: 2usize, defer: false]).unwrap();
            let _: () = msg_send![&*w, setTitle: &*s("Practice")];
            let _: () = msg_send![&*w, setAlphaValue: 0.0f64];
            let _: () = msg_send![&*w, setIgnoresMouseEvents: true];
            let content: Retained<AnyObject> = msg_send![&*w, contentView];
            let button: Retained<AnyObject> = msg_send![class!(NSButton), buttonWithTitle: &*s("Add to cart"), target: &*target, action: sel!(hit:)];
            let off: Retained<AnyObject> = msg_send![class!(NSButton), buttonWithTitle: &*s("Sold out"), target: &*target, action: sel!(count:)];
            let _: () = msg_send![&*off, setEnabled: false];
            let check: Retained<AnyObject> = msg_send![class!(NSButton), checkboxWithTitle: &*s("Remember"), target: NONE, action: None::<Sel>];
            for (v, x) in [(&button, 10.0), (&off, 140.0), (&check, 270.0)] { let _: () = msg_send![&**v, setFrame: at(x, 10.0, 120.0, 30.0)]; }
            let field = make(class!(NSTextField), at(400.0, 10.0, 130.0, 24.0));
            let _: () = msg_send![&*field, setPlaceholderString: &*s("Gift note")];
            let secret = make(class!(NSSecureTextField), at(540.0, 10.0, 130.0, 24.0));
            let _: () = msg_send![&*secret, setStringValue: &*s("hunter2")];
            let long: Retained<AnyObject> = msg_send![class!(NSTextView), scrollableTextView];
            let _: () = msg_send![&*long, setFrame: at(0.0, 60.0, 700.0, 400.0)];
            let text: Retained<AnyObject> = msg_send![&*long, documentView];
            let _: () = msg_send![&*text, setString: &*s(&(1..200).map(|n| format!("Line {n}\n")).collect::<String>())];
            for v in [&button, &off, &check, &field, &secret, &long] { let _: () = msg_send![&*content, addSubview: &**v]; }
            let _: () = msg_send![&*w, orderBack: NONE];
            std::mem::forget((w, target));
            app
        };
        unsafe { let _: () = msg_send![&*app, finishLaunching]; }
        // All on this thread. macOS answers a program's questions about itself on whichever thread asks, and
        // from another one that would be in the middle of drawing. Other apps always answer on their own.
        wait(600);
        check();
        println!("Orson's hands work");
        std::process::exit(0);
    }

    /// Let the window do what it has to.
    fn wait(ms: u32) { unsafe { let until: Retained<AnyObject> = msg_send![class!(NSDate), dateWithTimeIntervalSinceNow: f64::from(ms) / 1000.0]; let now: Retained<AnyObject> = msg_send![class!(NSRunLoop), currentRunLoop]; let _: () = msg_send![&*now, runUntilDate: &*until]; } }
    fn look(h: &mut Practice) -> Value { h.go(&json!({ "do": "look" })).expect("it can read its own window") }
    fn item(v: &Value, role: &str, name: &str) -> Value { v["items"].as_array().unwrap().iter().find(|i| i["role"] == role && i["name"] == name).unwrap_or_else(|| panic!("no {role} {name:?} in {v:#}")).clone() }
    fn on(what: &str, i: &Value) -> Value { json!({ "do": what, "n": i["n"], "role": i["role"], "name": i["name"] }) }

    fn check() {
        let mut h = Practice::new();
        let v = look(&mut h);
        assert_eq!((v["title"].as_str(), v["files"].as_bool()), (Some("Practice"), Some(false)));
        assert_eq!((item(&v, "button", "Sold out")["off"].clone(), item(&v, "checkbox", "Remember")["value"].clone()), (json!(true), json!("off")));
        let secret = v["items"].as_array().unwrap().iter().find(|i| i["secret"] == true).expect("it knows a password when it sees one").clone();
        assert!(!v.to_string().contains("hunter2") && !v.to_string().contains('•'), "and says nothing about it: {v}");

        let text = v["items"].as_array().unwrap().iter().find(|i| i["role"] == "text area").expect("the long text");
        assert_eq!(text["off"], false, "one that can be written in isn't greyed out");

        // A click belongs to the window that gets it, whatever invisible ones lie over the screen.
        // SAFETY: as above.
        unsafe {
            let p: *mut AnyObject = msg_send![class!(NSPanel), alloc];
            let p: Retained<AnyObject> = Retained::from_raw(msg_send![p, initWithContentRect: at(300.0, 300.0, 60.0, 60.0), styleMask: 128usize, backing: 2usize, defer: false]).unwrap();
            let _: () = msg_send![&*p, setLevel: 3isize];
            let _: () = msg_send![&*p, setCollectionBehavior: 257usize];
            let _: () = msg_send![&*p, orderFrontRegardless];
            wait(300);
            let screens: Retained<AnyObject> = msg_send![class!(NSScreen), screens];
            let first: Retained<AnyObject> = msg_send![&*screens, firstObject];
            let whole: NSRect = msg_send![&*first, frame];
            let there = Practice::under(330.0, whole.size.height - 330.0);
            let _: () = msg_send![&*p, orderOut: NONE];
            assert_eq!(there, Some(std::process::id() as i32));
            std::mem::forget(p);
        }
        assert_eq!(Practice::marks(), (false, true), "the user's keys count, also while an agent types");

        // Pressing, and what that changes.
        let buy = item(&v, "button", "Add to cart");
        h.go(&on("press", &buy)).unwrap();
        h.go(&on("press", &item(&v, "checkbox", "Remember"))).unwrap();
        wait(200);
        assert_eq!(HITS.load(Ordering::SeqCst), 1);
        assert!(h.go(&on("press", &buy)).unwrap_err().contains("has changed"), "a button that became another one isn't pressed");
        assert_eq!(HITS.load(Ordering::SeqCst), 1);
        let v = look(&mut h);
        assert_eq!(item(&v, "checkbox", "Remember")["value"], "on");
        item(&v, "button", "Pressed");

        // Typing, but never a password.
        let mut note = on("type", &item(&v, "text field", "Gift note"));
        note["text"] = json!("Für Mia 🎁");
        h.go(&note).unwrap();
        assert_eq!(item(&look(&mut h), "text field", "Gift note")["value"], "Für Mia 🎁");
        let mut no = on("type", &secret);
        no["text"] = json!("x");
        assert!(h.go(&no).unwrap_err().contains("for the user"));

        // Long text moves.
        let _ = look(&mut h);
        assert_eq!(h.go(&json!({ "do": "scroll", "way": "down" })).unwrap(), Value::Null);
        assert_eq!(h.go(&json!({ "do": "scroll", "way": "up" })).unwrap(), Value::Null);

        assert_eq!(Practice::find("textedit").unwrap()["id"], "com.apple.TextEdit");
        assert!(Practice::find("No Such App").is_err() && Practice::find("../../bin/sh").is_err());
        assert!(Practice::windows() > 0 && Practice::id_of(-1).is_none());
    }
}
