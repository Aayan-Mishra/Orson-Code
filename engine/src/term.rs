//! Terminals: the user's own, the ones that set something up, and the ones that serve a thread's
//! project. Only the last are confined, because they run what an agent wrote.

use crate::proc::{self, strip_ansi, tail};
use crate::types::Push;
use crate::{Hold, setup};
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

struct Term { master: Box<dyn MasterPty + Send>, input: mpsc::Sender<Vec<u8>>, killer: Box<dyn ChildKiller + Send + Sync>, group: Option<i32>, closed: bool }
#[derive(Clone, Default)]
pub struct Terms(Arc<Mutex<HashMap<String, Term>>>);

pub enum What<'a> {
    /// The user's own.
    Shell,
    /// For the user, who sees it run.
    Command(&'a str),
    /// Just this, with these variables added and those taken away.
    Exactly { argv: Vec<String>, env: Vec<(String, String)>, unset: Vec<String> },
}
pub struct Open<'a> { pub id: &'a str, pub cwd: &'a Path, pub what: What<'a>, pub cols: u16, pub rows: u16 }
/// How a terminal ended: whether someone closed it, and the last thing it showed.
pub struct End { pub ok: bool, pub closed: bool, pub words: String }

/// The last few lines, the way they'd be read on a screen.
fn last_words(text: &str) -> String {
    let text = strip_ansi(text).replace('\r', "\n");
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    tail(&lines[lines.len().saturating_sub(3)..].join("\n"), 600).to_string()
}

impl Terms {
    pub fn open(&self, o: Open, push: Arc<dyn Fn(Push) + Send + Sync>, done: impl FnOnce(End) + Send + 'static) -> Result<(), String> {
        if self.0.hold().contains_key(o.id) { return if matches!(o.what, What::Command(_)) { Err("That terminal is already in use".into()) } else { Ok(()) }; }
        let e = |e: String| format!("Couldn't open a terminal: {e}");
        let pair = native_pty_system().openpty(PtySize { rows: o.rows, cols: o.cols, pixel_width: 0, pixel_height: 0 }).map_err(|x| e(x.to_string()))?;
        let own_shell = matches!(o.what, What::Shell);
        let mut cmd = match o.what {
            // A download that fails has to count, even if the shell it's piped to is happy with nothing.
            What::Command(c) => { let mut b = CommandBuilder::new("bash"); b.args(["-o", "pipefail", "-c", c]); for (k, v) in setup::QUIET { b.env(k, v); } b }
            What::Exactly { argv, env, unset } => { let mut b = CommandBuilder::from_argv(argv.into_iter().map(Into::into).collect()); for k in unset { b.env_remove(k); } for (k, v) in env { b.env(k, v); } b }
            What::Shell => { let mut b = CommandBuilder::new(std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into())); b.arg("-l"); b }
        };
        cmd.cwd(o.cwd);
        for k in proc::HIDDEN_ENV { cmd.env_remove(k); }
        cmd.env("PATH", proc::path());
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("TERM_PROGRAM", "Orson");
        let mut child = pair.slave.spawn_command(cmd).map_err(|x| e(x.to_string()))?;
        drop(pair.slave);
        let mut output = pair.master.try_clone_reader().map_err(|x| e(x.to_string()))?;
        let mut writer = pair.master.take_writer().map_err(|x| e(x.to_string()))?;
        // From its own thread, because a program that isn't reading would hold up every terminal.
        let (input, typed) = mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || for text in typed { if writer.write_all(&text).and_then(|_| writer.flush()).is_err() { break; } });
        // A terminal's first program leads a group of its own. A shell sees to its own jobs.
        let group = child.process_id().map(|p| p as i32).filter(|_| !own_shell);
        self.0.hold().insert(o.id.into(), Term { master: pair.master, input, killer: child.clone_killer(), group, closed: false });

        let (all, id) = (self.clone(), o.id.to_string());
        // What it showed, for as long as it's open.
        let screen = Arc::new(Mutex::new(Some(String::new())));
        let (reading, read_all) = mpsc::channel::<()>();
        let (to, shown, name) = (push.clone(), screen.clone(), id.clone());
        std::thread::spawn(move || {
            let _reading = reading;
            let (mut buf, mut held) = ([0u8; 16_384], vec![]);
            while let Ok(n) = output.read(&mut buf) {
                if n == 0 { break; }
                held.extend_from_slice(&buf[..n]);
                // A read can end halfway through a character. Keep that part for next time.
                let whole = match std::str::from_utf8(&held) { Err(e) if e.error_len().is_none() => e.valid_up_to(), _ => held.len() };
                let rest = held.split_off(whole);
                let text = String::from_utf8_lossy(&held).into_owned();
                held = rest;
                let mut screen = shown.hold();
                let Some(s) = screen.as_mut() else { break };
                s.push_str(&text);
                if s.len() > 16_000 { *s = tail(s, 8_000).to_string(); }
                to(Push::Term { id: name.clone(), data: text });
            }
        });
        std::thread::spawn(move || {
            let ok = child.wait().is_ok_and(|s| s.success());
            // Something left in the background can hold a terminal open forever.
            let _ = read_all.recv_timeout(Duration::from_secs(1));
            let words = last_words(&screen.hold().take().unwrap_or_default());
            let closed = all.0.hold().remove(&id).is_some_and(|t| t.closed);
            push(Push::TermClosed { id });
            done(End { ok, closed, words });
        });
        Ok(())
    }
    pub fn write(&self, id: &str, data: &str) {
        if let Some(t) = self.0.hold().get(id) { let _ = t.input.send(data.as_bytes().to_vec()); }
    }
    pub fn resize(&self, id: &str, cols: u16, rows: u16) {
        if let Some(t) = self.0.hold().get(id) { let _ = t.master.resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 }); }
    }
    pub fn has(&self, id: &str) -> bool { self.0.hold().contains_key(id) }
    pub fn close(&self, id: &str) { self.close_where(|x| x == id); }
    /// Every terminal belonging to a thread. Their ids start with the thread's.
    pub fn close_under(&self, prefix: &str) { self.close_where(|x| x.starts_with(prefix)); }
    fn close_where(&self, which: impl Fn(&str) -> bool) {
        for (id, t) in self.0.hold().iter_mut().filter(|(id, _)| which(id)) {
            t.closed = true;
            let _ = t.killer.kill();
            let Some(group) = t.group else { continue };
            proc::signal(group, libc::SIGHUP);
            let (all, id) = (self.clone(), id.clone());
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(3));
                if all.0.hold().get(&id).is_some_and(|t| t.group == Some(group)) { proc::signal(group, libc::SIGKILL); }
            });
        }
    }
}
