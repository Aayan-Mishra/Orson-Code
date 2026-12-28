//! The terminal: keys coming in, and a small part at the bottom that's drawn over and over.
//! What's finished goes above that part for good, so scrolling, searching and copying work as they always do.

use crate::text::{Line, cut, paint, width_of};
use std::io::{IsTerminal, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub enum Key { Char(char), Paste(String), Enter, NewLine, Tab, BackTab, Esc, Back, Delete, Left, Right, Up, Down, Home, End, WordLeft, WordRight, WordBack, ToStart, ToEnd, Ctrl(char) }

static RAW: AtomicBool = AtomicBool::new(false);
/// Whoever reads keys holds the lock. While another program has the terminal, nobody should.
static KEYS: Mutex<()> = Mutex::new(());
static AWAY: AtomicBool = AtomicBool::new(false);
/// Set when the computer or the user's shell wants this to end.
pub static END: AtomicBool = AtomicBool::new(false);

pub fn both() -> bool { std::io::stdin().is_terminal() && std::io::stdout().is_terminal() }
pub fn plain() -> bool { std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()) || std::env::var("TERM").is_ok_and(|t| t == "dumb") || !std::io::stdout().is_terminal() }
/// Columns and rows.
pub fn size() -> (usize, usize) { let (c, r) = sys::size(); (if c == 0 { 80 } else { c }, if r == 0 { 24 } else { r }) }
fn out(s: &str) { let mut o = std::io::stdout().lock(); let _ = o.write_all(s.as_bytes()).and_then(|_| o.flush()); }

/// Get every key as it's pressed, instead of whole lines.
pub fn raw(on: bool) {
    if RAW.swap(on, Ordering::SeqCst) == on { return; }
    sys::raw(on);
    // Pasted text comes marked, so a line break in it doesn't send anything.
    out(if on { "\x1b[?2004h" } else { "\x1b[?2004l\x1b[?25h" });
}
/// Whatever happens, leave the terminal the way it was.
pub fn tidy_up() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| { raw(false); out("\r\n"); usual(p); }));
    sys::watch(false);
}
/// Set `END` when someone wants this to stop, ctrl-c included.
pub fn end_on_ctrl_c() { sys::watch(true); }
/// Let another program have the terminal until it's done.
pub fn lend<T>(f: impl FnOnce() -> T) -> T {
    AWAY.store(true, Ordering::SeqCst);
    let _mine = KEYS.lock().unwrap_or_else(|e| e.into_inner());
    raw(false);
    let out = sys::hushed(f);
    raw(true);
    AWAY.store(false, Ordering::SeqCst);
    out
}
/// Go to the background, the way ctrl-z does everywhere.
pub fn suspend() { raw(false); sys::suspend(); raw(true); }

/// Reads until the terminal is gone.
pub fn read_keys(mut give: impl FnMut(Key) -> bool) {
    let mut buf: Vec<u8> = vec![];
    loop {
        if AWAY.load(Ordering::SeqCst) { std::thread::sleep(Duration::from_millis(20)); continue; }
        {
            let _mine = KEYS.lock().unwrap_or_else(|e| e.into_inner());
            if AWAY.load(Ordering::SeqCst) { continue; }
            let Some(typed) = sys::typed(if buf.is_empty() { 250 } else { 40 }) else { END.store(true, Ordering::SeqCst); return };
            if !typed.is_empty() { buf.extend(typed); }
            else if buf.is_empty() { continue; }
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

#[cfg(unix)]
mod sys {
    use super::END;
    use std::sync::OnceLock;
    use std::sync::atomic::Ordering;
    static BEFORE: OnceLock<libc::termios> = OnceLock::new();
    pub fn size() -> (usize, usize) {
        // SAFETY: the call fills in a struct that all zeros is fine for.
        let w = unsafe { let mut w: libc::winsize = std::mem::zeroed(); libc::ioctl(1, libc::TIOCGWINSZ, &mut w); w };
        (w.ws_col as usize, w.ws_row as usize)
    }
    pub fn raw(on: bool) {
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
    }
    /// What was typed within this time, or None if the terminal is gone.
    pub fn typed(ms: i32) -> Option<Vec<u8>> {
        let (mut p, mut b) = (libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 }, [0u8; 4096]);
        // SAFETY: `b` is as big as it says.
        let n = unsafe { if libc::poll(&mut p, 1, ms) <= 0 { return Some(vec![]); } libc::read(0, b.as_mut_ptr().cast(), b.len()) };
        (n > 0).then(|| b[..n as usize].to_vec())
    }
    extern "C" fn ended(_: libc::c_int) { END.store(true, Ordering::SeqCst); }
    pub fn watch(ctrl_c: bool) {
        // SAFETY: the handler only sets a flag.
        for s in [libc::SIGTERM, libc::SIGHUP].into_iter().chain(ctrl_c.then_some(libc::SIGINT)) { unsafe { libc::signal(s, ended as *const () as libc::sighandler_t); } }
    }
    /// Ctrl-c is for the program that has the terminal. If this ignored it, that would be passed on, so it does nothing instead.
    pub fn hushed<T>(f: impl FnOnce() -> T) -> T {
        extern "C" fn nothing(_: libc::c_int) {}
        // SAFETY: changing how a signal is handled is a plain call, and the handler does nothing.
        let was = unsafe { libc::signal(libc::SIGINT, nothing as *const () as libc::sighandler_t) };
        let out = f();
        unsafe { libc::signal(libc::SIGINT, was); }
        out
    }
    pub fn suspend() { unsafe { libc::kill(0, libc::SIGTSTP); } }
}
#[cfg(windows)]
mod sys {
    use super::END;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, OnceLock};
    use windows_sys::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Console::*;
    use windows_sys::Win32::System::Threading::WaitForSingleObject;
    static BEFORE: OnceLock<(u32, u32, u32)> = OnceLock::new();
    static WATCHING: AtomicBool = AtomicBool::new(false);
    static HUSHED: AtomicBool = AtomicBool::new(false);
    fn ends() -> (HANDLE, HANDLE) { unsafe { (GetStdHandle(STD_INPUT_HANDLE), GetStdHandle(STD_OUTPUT_HANDLE)) } }
    pub fn size() -> (usize, usize) {
        // SAFETY: the call fills in a struct that all zeros is fine for.
        let w = unsafe { let mut b: CONSOLE_SCREEN_BUFFER_INFO = std::mem::zeroed(); if GetConsoleScreenBufferInfo(ends().1, &mut b) == 0 { return (0, 0); } b.srWindow };
        ((w.Right - w.Left + 1).max(0) as usize, (w.Bottom - w.Top + 1).max(0) as usize)
    }
    /// Consoles from before Windows Terminal only take colors and the like when asked to.
    pub fn colors() {
        let (_, out) = ends();
        // SAFETY: plain calls on the console this runs in.
        unsafe { let mut m = 0; if GetConsoleMode(out, &mut m) != 0 { SetConsoleOutputCP(65001); SetConsoleMode(out, m | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING); } }
    }
    pub fn raw(on: bool) {
        let (from, to) = ends();
        // SAFETY: plain calls on the console this runs in.
        unsafe {
            let (i, o, page) = *BEFORE.get_or_init(|| { let (mut i, mut o) = (0, 0); GetConsoleMode(from, &mut i); GetConsoleMode(to, &mut o); (i, o, GetConsoleOutputCP()) });
            if on {
                SetConsoleOutputCP(65001);
                SetConsoleMode(from, (i & !(ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT | ENABLE_MOUSE_INPUT | ENABLE_WINDOW_INPUT)) | ENABLE_VIRTUAL_TERMINAL_INPUT);
                SetConsoleMode(to, o | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING | DISABLE_NEWLINE_AUTO_RETURN);
            } else {
                SetConsoleMode(from, i);
                SetConsoleMode(to, o);
                SetConsoleOutputCP(page);
            }
        }
    }
    /// What was typed within this time, or None if the console is gone.
    pub fn typed(ms: i32) -> Option<Vec<u8>> {
        // The first half of a character that takes two.
        static HALF: Mutex<Option<u16>> = Mutex::new(None);
        let (from, _) = ends();
        // SAFETY: `b` has room for as many as it says, and only keys are read as keys.
        let units: Vec<u16> = unsafe {
            match WaitForSingleObject(from, ms as u32) { WAIT_OBJECT_0 => {} WAIT_TIMEOUT => return Some(vec![]), _ => return None }
            let (mut b, mut n) = ([std::mem::zeroed::<INPUT_RECORD>(); 512], 0);
            if ReadConsoleInputW(from, b.as_mut_ptr(), b.len() as u32, &mut n) == 0 { return None; }
            b[..n as usize].iter().filter(|r| r.EventType == KEY_EVENT as u16).map(|r| r.Event.KeyEvent).filter(|k| k.uChar.UnicodeChar != 0 && (k.bKeyDown != 0 || k.wVirtualKeyCode == 0x12))
                .flat_map(|k| std::iter::repeat_n(k.uChar.UnicodeChar, k.wRepeatCount.max(1) as usize)).collect()
        };
        let mut half = HALF.lock().unwrap_or_else(|e| e.into_inner());
        let mut units: Vec<u16> = half.take().into_iter().chain(units).collect();
        if units.last().is_some_and(|u| (0xd800..0xdc00).contains(u)) { *half = units.pop(); }
        Some(String::from_utf16_lossy(&units).into_bytes())
    }
    unsafe extern "system" fn ended(what: u32) -> i32 {
        if what == CTRL_C_EVENT || what == CTRL_BREAK_EVENT {
            if HUSHED.load(Ordering::SeqCst) { return 1; }
            if !WATCHING.load(Ordering::SeqCst) { return 0; }
        }
        END.store(true, Ordering::SeqCst);
        // Windows ends this program when the handler is done, so give it a moment to tidy up.
        if what != CTRL_C_EVENT && what != CTRL_BREAK_EVENT { std::thread::sleep(std::time::Duration::from_secs(2)); }
        1
    }
    pub fn watch(ctrl_c: bool) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        if ctrl_c { WATCHING.store(true, Ordering::SeqCst); }
        // SAFETY: the handler only sets a flag and waits.
        ONCE.call_once(|| unsafe { SetConsoleCtrlHandler(Some(ended), 1); });
    }
    pub fn hushed<T>(f: impl FnOnce() -> T) -> T { watch(false); HUSHED.store(true, Ordering::SeqCst); let out = f(); HUSHED.store(false, Ordering::SeqCst); out }
    /// There's no such thing here.
    pub fn suspend() {}
}
/// Get the terminal ready for text with colors.
pub fn colors() { #[cfg(windows)] sys::colors(); }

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
