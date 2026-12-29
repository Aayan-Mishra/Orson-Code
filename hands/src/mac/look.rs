//! Reading a window the way a screen reader does.

use super::ax::{self, El, Value, names, place, text, yes};
use objc2_core_foundation::{CFArray, CFRetained};
use serde_json::{Value as Json, json};
use std::time::{Duration, Instant};

/// More than this and an agent can't make sense of it anyway.
const MOST: usize = 260;
const VISITS: usize = 4000;
const TIME: Duration = Duration::from_secs(5);

const WANT: &[&str] = &["AXRole", "AXSubrole", "AXTitle", "AXDescription", "AXValue", "AXPosition", "AXSize", "AXEnabled", "AXFocused", "AXChildren", "AXHelp", "AXPlaceholderValue", "AXURL", "AXIdentifier"];
struct Facts(Vec<Option<Value>>);
impl Facts {
    fn of(e: &El, want: &CFArray) -> Facts { Facts(e.all(want)) }
    fn v(&self, i: usize) -> Option<&Value> { self.0.get(i).and_then(|v| v.as_ref()) }
    fn s(&self, i: usize) -> String { self.v(i).map(|v| text(v)).unwrap_or_default() }
    fn role(&self) -> String { self.s(0) }
    fn sub(&self) -> String { self.s(1) }
    fn at(&self) -> [f64; 4] { place(self.v(5).map(|v| &**v), self.v(6).map(|v| &**v)) }
    fn kids(&self) -> Vec<El> { self.v(9).map(|v| ax::els(v)).unwrap_or_default() }
}

/// Something an agent can press or fill in, to find again by its number.
pub struct Found { pub el: El, pub role: &'static str, pub name: String }
pub struct Reader { want: CFRetained<CFArray>, items: Vec<Json>, pub found: Vec<Found>, frame: [f64; 4], more: bool, url: String, visits: usize, begun: Instant }

/// The words for a role that agents get to see. None is for what only holds other things.
fn role_of(role: &str, sub: &str) -> Option<&'static str> {
    Some(match (role, sub) {
        (_, "AXSecureTextField") | ("AXTextField", _) => if sub == "AXSearchField" { "search field" } else { "text field" },
        ("AXTextArea", _) => "text area",
        ("AXComboBox", _) => "combo box",
        (_, "AXTabButton") => "tab",
        (_, "AXSwitch") => "switch",
        (_, "AXToggle") | ("AXCheckBox", _) => "checkbox",
        ("AXButton", _) => "button",
        ("AXLink", _) => "link",
        ("AXRadioButton", _) => "radio button",
        ("AXPopUpButton", _) => "pop-up button",
        ("AXMenuButton", _) => "menu button",
        ("AXMenuItem", _) => "menu item",
        ("AXDisclosureTriangle", _) => "disclosure",
        ("AXSlider", _) => "slider",
        ("AXIncrementor", _) => "stepper",
        ("AXColorWell", _) => "color",
        ("AXRow", _) => "row",
        ("AXCell", _) => "cell",
        _ => return None,
    })
}
fn writes(role: &str) -> bool { matches!(role, "text field" | "search field" | "text area" | "combo box") }
fn cut(s: &str, most: usize) -> String { let s = s.split_whitespace().collect::<Vec<_>>().join(" "); if s.chars().count() > most { s.chars().take(most).chain(['…']).collect() } else { s } }

impl Reader {
    pub fn new() -> Reader { Reader { want: names(WANT), items: vec![], found: vec![], frame: [0.0; 4], more: false, url: String::new(), visits: 0, begun: Instant::now() } }

    /// What to call it: its own label, or else the words inside it.
    fn name(&self, e: &El, f: &Facts, role: &str) -> String {
        let own = [2, 3].iter().map(|&i| f.s(i)).chain(writes(role).then(|| f.s(11))).find(|s| !s.trim().is_empty());
        let inside = || if writes(role) { String::new() } else { let (mut out, mut left) = (vec![], 40); self.words(e, &mut out, &mut left, 6); out.join(" ") };
        let s = own.unwrap_or_else(inside);
        cut(if s.trim().is_empty() { f.s(10) } else { s }.as_str(), 160)
    }
    fn words(&self, e: &El, out: &mut Vec<String>, left: &mut usize, deep: usize) {
        for k in e.els("AXChildren") {
            if *left == 0 || deep == 0 { return; }
            *left -= 1;
            let f = Facts::of(&k, &self.want);
            let role = f.role();
            let s = if role == "AXStaticText" { f.s(4) } else if role == "AXImage" { f.s(3) } else { String::new() };
            if !s.trim().is_empty() { out.push(s); } else { self.words(&k, out, left, deep - 1); }
        }
    }
    /// What it's called now. It may have changed since someone looked.
    pub fn again(&self, e: &El) -> Option<(&'static str, String)> {
        let f = Facts::of(e, &self.want);
        let role = kind(e, &f)?;
        Some((role, self.name(e, &f, role)))
    }

    fn outside(&self, at: [f64; 4]) -> bool {
        let ([x, y, w, h], [l, t, fw, fh]) = (at, self.frame);
        w > 0.0 && h > 0.0 && fw > 0.0 && (x >= l + fw || y >= t + fh || x + w <= l || y + h <= t)
    }
    fn read(&mut self, e: &El, depth: u8, named: bool, menu: bool) {
        if self.visits >= VISITS || self.items.len() >= MOST || self.begun.elapsed() > TIME { self.more = true; return; }
        self.visits += 1;
        let f = Facts::of(e, &self.want);
        let (role, at) = (f.role(), f.at());
        if role.is_empty() || matches!(role.as_str(), "AXScrollBar" | "AXGrowArea" | "AXSplitter" | "AXRuler") || matches!(f.sub().as_str(), "AXCloseButton" | "AXMinimizeButton" | "AXZoomButton" | "AXFullScreenButton") { return; }
        // An open menu hangs over the edge of its window.
        let menu = menu || role == "AXMenu";
        if !menu && self.outside(at) { self.more = true; return; }
        if role == "AXWebArea" && self.url.is_empty() { self.url = f.s(12); }
        let mut deeper = depth;
        let mut named = named;
        if let Some(kind) = kind(e, &f) {
            let name = self.name(e, &f, kind);
            let secret = f.sub() == "AXSecureTextField";
            let value = if secret { String::new() } else { value(&f, kind) };
            // Lists have a cell in every row that says the same again.
            if !(kind == "cell" && named) && !(kind == "row" && name.is_empty()) {
                self.found.push(Found { el: e.clone(), role: kind, name: name.clone() });
                self.items.push(json!({ "n": self.found.len(), "role": kind, "name": name, "value": cut(&value, 1200), "at": at, "depth": depth, "off": f.v(7).is_some_and(|v| !yes(v)) && !(writes(kind) && e.can_set("AXValue")), "focused": f.v(8).is_some_and(|v| yes(v)), "secret": secret }));
                deeper = depth.saturating_add(1);
                named = !name.is_empty();
            }
            // What's written in a field is its value already.
            if writes(kind) { return; }
        } else if !named {
            let (kind, s) = match role.as_str() {
                "AXStaticText" => ("text", if f.s(4).trim().is_empty() { f.s(3) } else { f.s(4) }),
                "AXHeading" => ("heading", [f.s(2), f.s(3)].into_iter().find(|s| !s.trim().is_empty()).unwrap_or_else(|| { let (mut out, mut left) = (vec![], 20); self.words(e, &mut out, &mut left, 4); out.join(" ") })),
                "AXImage" => ("image", f.s(3)),
                "AXProgressIndicator" | "AXBusyIndicator" => ("progress", if f.s(4).is_empty() { "working".into() } else { f.s(4) }),
                _ => ("", String::new()),
            };
            if !s.trim().is_empty() { self.items.push(json!({ "n": 0, "role": kind, "name": cut(&s, 600), "at": at, "depth": depth })); if kind != "heading" { return; } named = true; deeper = depth.saturating_add(1); }
        }
        for k in f.kids() { self.read(&k, deeper, named, menu); }
    }

    /// Everything in a window, and in a menu that's open on top of it.
    pub fn window(&mut self, app: &El, window: &El) -> Json {
        self.frame = window.at();
        let f = Facts::of(window, &self.want);
        let title = cut(&f.s(2), 200);
        for k in f.kids() { self.read(&k, 0, false, false); }
        for k in app.els("AXChildren") { if k.text("AXRole") == "AXMenu" { self.read(&k, 0, false, true); } }
        let panel = |id: &str| id.contains("open-panel") || id.contains("save-panel") || id.contains("OpenPanel") || id.contains("SavePanel");
        let files = panel(&f.s(13)) || window.els("AXChildren").iter().any(|k| panel(&k.text("AXIdentifier")));
        json!({ "title": title, "url": self.url, "items": self.items, "more": self.more, "files": files })
    }
}

/// What it is, if an agent can do anything with it.
fn kind(e: &El, f: &Facts) -> Option<&'static str> {
    let role = f.role();
    role_of(&role, &f.sub()).or_else(|| {
        // Pages make buttons out of anything. Asking each one takes time, so only those with a name are asked.
        let maybe = matches!(role.as_str(), "AXImage" | "AXGroup") && !(f.s(2) + &f.s(3)).trim().is_empty();
        (maybe && e.actions().iter().any(|a| a == "AXPress")).then_some("button")
    })
}
fn value(f: &Facts, role: &str) -> String {
    let v = f.s(4);
    match role {
        "checkbox" | "switch" | "radio button" | "tab" => match v.as_str() { "1" => "on", "0" => "off", "2" => "partly", _ => "" }.into(),
        "link" | "button" | "row" | "cell" | "menu item" => String::new(),
        _ => v,
    }
}
