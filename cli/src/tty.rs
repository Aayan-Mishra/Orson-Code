//! The terminal: keys coming in, and a small part at the bottom that's drawn over and over.
//! What's finished goes above that part for good, so scrolling, searching and copying work as they always do.

use crate::text::{Line, cut, paint, width_of};
use std::io::{IsTerminal, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub enum Key { Char(char), Paste(String), Enter, NewLine, Tab, BackTab, Esc, Back, Delete, Left, Right, Up, Down, Home, End, WordLeft, WordRight, WordBack, ToStart, ToEnd, Ctrl(char) }

static BEFORE: OnceLock<libc::termios> = OnceLock::new();
static RAW: AtomicBool = AtomicBool::new(false);
/// Whoever reads keys holds the lock. While another program has the terminal, nobody should.
static KEYS: Mutex<()> = Mutex::new(());
static AWAY: AtomicBool = AtomicBool::new(false);
/// Set when the computer or the user's shell wants this to end.
pub static END: AtomicBool = AtomicBool::new(false);

pub fn both() -> bool { std::io::stdin().is_terminal() && std::io::stdout().is_terminal() }
pub fn plain() -> bool { std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()) || std::env::var("TERM").is_ok_and(|t| t == "dumb") || !std::io::stdout().is_terminal() }
/// Columns and rows.
pub fn size() -> (usize, usize) {
    // SAFETY: the call fills in a struct that all zeros is fine for.
    let w = unsafe { let mut w: libc::winsize = std::mem::zeroed(); libc::ioctl(1, libc::TIOCGWINSZ, &mut w); w };
    (if w.ws_col == 0 { 80 } else { w.ws_col as usize }, if w.ws_row == 0 { 24 } else { w.ws_row as usize })
}
fn out(s: &str) { let mut o = std::io::stdout().lock(); let _ = o.write_all(s.as_bytes()).and_then(|_| o.flush()); }

/// Get every key as it's pressed, instead of whole lines.
pub fn raw(on: bool) {
    if RAW.swap(on, Ordering::SeqCst) == on { return; }
    // SAFETY: plain calls on the terminal this runs in.
    unsafe {
        let was = BEFORE.get_or_init(|| { let mut t = std::mem::zeroed(); libc::tcgetattr(0, &mut t); t });
        let mut t = *was;
        if on {
            t.c_lflag &= !(libc::ICANON | libc::ECHO | libc::ISIG | libc::IEXTEN);
            t.c_iflag &= !(libc::IXON | libc::ICRNL | libc::INLCR);
            (t.c_cc[libc::VMIN], t.c_cc[libc::VTIME]) = (1, 0);
        }
        libc::tcsetattr(0, libc::TCSADRAIN, &t);
    }
    // Pasted text comes marked, so a line break in it doesn't send anything.
    out(if on { "\x1b[?2004h" } else { "\x1b[?2004l\x1b[?25h" });
}
pub extern "C" fn ended(_: libc::c_int) { END.store(true, Ordering::SeqCst); }
/// Whatever happens, leave the terminal the way it was.
pub fn tidy_up() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| { raw(false); out("\r\n"); usual(p); }));
    // SAFETY: the handler only sets a flag.
    for s in [libc::SIGTERM, libc::SIGHUP] { unsafe { libc::signal(s, ended as *const () as libc::sighandler_t); } }
}
/// Let another program have the terminal until it's done.
pub fn lend<T>(f: impl FnOnce() -> T) -> T {
    AWAY.store(true, Ordering::SeqCst);
    let _mine = KEYS.lock().unwrap_or_else(|e| e.into_inner());
    raw(false);
    // Ctrl-c is for that program. If this ignored it, that would be passed on, so it does nothing instead.
    extern "C" fn nothing(_: libc::c_int) {}
    // SAFETY: changing how a signal is handled is a plain call, and the handler does nothing.
    let was = unsafe { libc::signal(libc::SIGINT, nothing as *const () as libc::sighandler_t) };
    let out = f();
    unsafe { libc::signal(libc::SIGINT, was); }
    raw(true);
    AWAY.store(false, Ordering::SeqCst);
    out
}
/// Go to the background, the way ctrl-z does everywhere.
pub fn suspend() { raw(false); unsafe { libc::kill(0, libc::SIGTSTP); } raw(true); }

fn ready(ms: i32) -> bool { let mut p = libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 }; unsafe { libc::poll(&mut p, 1, ms) > 0 } }
/// Reads until the terminal is gone.
pub fn read_keys(mut give: impl FnMut(Key) -> bool) {
    let mut buf: Vec<u8> = vec![];
    loop {
        if AWAY.load(Ordering::SeqCst) { std::thread::sleep(Duration::from_millis(20)); continue; }
        {
            let _mine = KEYS.lock().unwrap_or_else(|e| e.into_inner());
            if AWAY.load(Ordering::SeqCst) { continue; }
            if ready(if buf.is_empty() { 250 } else { 40 }) {
                let mut b = [0u8; 4096];
                // SAFETY: `b` is as big as it says.
                let n = unsafe { libc::read(0, b.as_mut_ptr().cast(), b.len()) };
                if n <= 0 { END.store(true, Ordering::SeqCst); return; }
                buf.extend(&b[..n as usize]);
            } else if buf.is_empty() { continue; }
            // An escape with nothing after it was the key. The rest of a code comes along right away.
            else if buf == [0x1b] { buf.clear(); if !give(Key::Esc) { return; } continue; }
        }
        while let Some((key, used)) = parse(&buf) { buf.drain(..used); if let Some(k) = key && !give(k) { return; } }
    }
}
/// The first key in there and how long it was, or nothing if there's more to come.
fn parse(b: &[u8]) -> Option<(Option<Key>, usize)> {
    let one = |k| Some((Some(k), 1));
    match *b.first()? {
        0x1b => {
            let second = *b.get(1)?;
            let two = |k| Some((k, 2));
            match second {
                b'[' | b'O' => {
                    let end = 2 + b[2..].iter().position(|c| (0x40..=0x7e).contains(c))?;
                    let (args, last) = (std::str::from_utf8(&b[2..end]).unwrap_or(""), b[end]);
                    if args == "200" && last == b'~' {
                        let rest = &b[end + 1..];
                        let stop = rest.windows(6).position(|w| w == b"\x1b[201~")?;
                        let text = String::from_utf8_lossy(&rest[..stop]).replace("\r\n", "\n").replace('\r', "\n");
                        return Some((Some(Key::Paste(text)), end + 1 + stop + 6));
                    }
                    // With option, control or command held.
                    let far = args.contains(';') && !args.ends_with(";1") && !args.ends_with(";2");
                    let k = match (last, args) {
                        (b'A', _) => Key::Up, (b'B', _) => Key::Down,
                        (b'C', _) => if far { Key::WordRight } else { Key::Right }, (b'D', _) => if far { Key::WordLeft } else { Key::Left },
                        (b'H', _) | (b'~', "1" | "7") => Key::Home, (b'F', _) | (b'~', "4" | "8") => Key::End,
                        (b'~', "3") => Key::Delete, (b'Z', _) => Key::BackTab, (b'M', "") => Key::Enter,
                        (b'u', "13;2" | "13;3") | (b'~', "27;2;13") => Key::NewLine,
                        _ => return Some((None, end + 1)),
                    };
                    Some((Some(k), end + 1))
                }
                b'\r' | b'\n' => two(Some(Key::NewLine)), 0x7f | 8 => two(Some(Key::WordBack)),
                b'b' => two(Some(Key::WordLeft)), b'f' => two(Some(Key::WordRight)),
                0x1b => one(Key::Esc),
                _ => two(None),
            }
        }
        b'\r' => one(Key::Enter), b'\n' => one(Key::NewLine), b'\t' => one(Key::Tab), 0x7f | 8 => one(Key::Back),
        1 => one(Key::Home), 5 => one(Key::End), 2 => one(Key::Left), 6 => one(Key::Right), 16 => one(Key::Up), 14 => one(Key::Down),
        11 => one(Key::ToEnd), 21 => one(Key::ToStart), 23 => one(Key::WordBack),
        c @ 1..=26 => one(Key::Ctrl((c + b'a' - 1) as char)),
        c if c < 0x20 => Some((None, 1)),
        c => {
            let long = match c { 0..=0x7f => 1, 0xc0..=0xdf => 2, 0xe0..=0xef => 3, 0xf0..=0xf7 => 4, _ => return Some((None, 1)) };
            if b.len() < long { return None; }
            Some((std::str::from_utf8(&b[..long]).ok().and_then(|s| s.chars().next()).map(Key::Char), long))
        }
    }
}

/// How long a window has to keep its size before it's drawn again.
const STILL: Duration = Duration::from_millis(120);
/// The part at the bottom, as it was drawn last, and enough of what's above it to fill a window.
pub struct Screen {
    shown: Vec<Line>, at: (usize, usize), plain: bool,
    past: Vec<Line>,
    /// Printed next, once the window stops changing.
    waiting: Vec<Line>,
    cols: usize, changing: Option<((usize, usize), Instant)>,
    /// Nothing in the window is from before this started.
    own: bool,
}
impl Screen {
    pub fn new() -> Screen { Screen { plain: plain(), shown: vec![], at: (0, 0), past: vec![], waiting: vec![], cols: size().0, changing: None, own: false } }
    pub fn changing(&self) -> bool { self.changing.is_some() }
    /// Back to the top of the bottom part, with everything from there on cleared.
    fn back(&self) -> String { format!("\r{}\x1b[J", if self.at.0 > 0 { format!("\x1b[{}A", self.at.0) } else { String::new() }) }
    /// Print `above` for good, and `below` until the next time. `at` is the row and column of the cursor in it.
    pub fn draw(&mut self, above: Vec<Line>, below: Vec<Line>, at: (usize, usize)) {
        self.waiting.extend(above);
        let (cols, rows) = size();
        // Lines that don't fit anymore are broken by the terminal, each in its own way, so there's
        // no telling where anything is. Once the window is still, all that's in it is drawn again.
        let anew = cols != self.cols;
        if anew {
            match self.changing { Some((s, t)) if s == (cols, rows) => if t.elapsed() < STILL { return; }, _ => { self.changing = Some(((cols, rows), Instant::now())); return; } }
        }
        self.changing = None;
        let mut below: Vec<Line> = below.iter().map(|l| cut(l, cols - 1)).collect();
        // It has to fit, or it couldn't be drawn over. The end matters most.
        let extra = below.len().saturating_sub(rows.saturating_sub(1).max(1));
        below.drain(..extra);
        let at = (at.0.saturating_sub(extra), at.1.min(cols - 1));
        if !anew && self.waiting.is_empty() && below == self.shown && at == self.at { return; }
        let mut print = std::mem::take(&mut self.waiting);
        self.past.extend(print.iter().cloned());
        let old = self.past.len().saturating_sub(600);
        self.past.drain(..old);
        // Terminals that know the first code show all of this at once. The others ignore it.
        let mut s = String::from("\x1b[?2026h\x1b[?25l");
        if anew {
            let tall = |l: &Line| width_of(l).max(1).div_ceil(cols);
            let mut left = rows.saturating_sub(1 + below.len());
            let fits = self.past.iter().rev().take_while(|l| { let t = tall(l); let ok = t <= left; left = left.saturating_sub(t); ok }).count();
            // What was there before Orson moves up out of sight instead of being erased.
            if !self.own && fits == self.past.len() { s += &format!("\x1b[{rows};1H{}", "\n".repeat(rows)); }
            s += "\x1b[H\x1b[J";
            print = self.past[self.past.len() - fits..].to_vec();
            self.own = true;
        } else { s += &self.back(); }
        for l in &print { s += &paint(l, self.plain); s += "\r\n"; }
        s += &below.iter().map(|l| paint(l, self.plain)).collect::<Vec<_>>().join("\r\n");
        let up = below.len().saturating_sub(1 + at.0);
        if up > 0 { s += &format!("\x1b[{up}A"); }
        s += "\r"; if at.1 > 0 { s += &format!("\x1b[{}C", at.1); }
        out(&(s + "\x1b[?25h\x1b[?2026l"));
        (self.shown, self.at, self.cols) = (below, at, cols);
    }
    /// Take the bottom part away, for something else to use the terminal.
    pub fn clear(&mut self) { out(&self.back()); self.forget(false); }
    pub fn wipe(&mut self) { out("\x1b[H\x1b[2J"); self.forget(true); }
    fn forget(&mut self, own: bool) { (self.shown, self.at, self.past, self.own) = (vec![], (0, 0), vec![], own); }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn all(mut b: &[u8]) -> Vec<Key> { let mut out = vec![]; while let Some((k, n)) = parse(b) { out.extend(k); b = &b[n..]; } out }
    #[test]
    fn keys_are_told_apart() {
        assert_eq!(all("é\r\x1b\r\x7f\x1b[A\x1b[1;3D\x1b[3~\x1b[Z\x03".as_bytes()), [Key::Char('é'), Key::Enter, Key::NewLine, Key::Back, Key::Up, Key::WordLeft, Key::Delete, Key::BackTab, Key::Ctrl('c')]);
        assert_eq!(all(b"\x1b[200~a\r\nb\x1b[201~c"), [Key::Paste("a\nb".into()), Key::Char('c')]);
        // Codes nobody knows are skipped whole, and half of one waits for the rest.
        assert_eq!(all(b"\x1b[?1;2cx"), [Key::Char('x')]);
        assert_eq!(parse(b"\x1b[1"), None);
        assert_eq!(parse(b"\x1b[200~half"), None);
        assert_eq!(parse(&"é".as_bytes()[..1]), None);
    }
}
