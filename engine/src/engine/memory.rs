//! What agents know about a project from one thread to the next. They suggest something with
//! `orson-memory`, the user keeps it or doesn't, and every agent in that project hears what was kept.
//! It never leaves the project: what one says could be wrong, or planted by something the agent read.

use super::*;
use crate::notes::{self, Known, LONG, Note, SHORT, plain, same, secret};
use std::io::{BufRead, BufReader, Read, Write};
use os::UnixStream;

/// Suggestions from one message, and from a whole project before the user has looked at any.
const FROM_ONE: usize = 3;
const WAITING: usize = 20;
/// What agents hear about suggesting. Most have nothing to say, and should feel free to leave it at that.
const SUGGEST: &str = "If you find out something lasting about this project that would save the next agent time and isn't in its files yet, like a step the tests need or a mistake that's easy to make, suggest it before you finish: orson-memory suggest '<one sentence>' '<how you know>'. The user decides whether to keep it. Usually there's nothing, and that's fine. Never put passwords or keys in it.";
const GONE: &str = "That note isn't there any more. The file may have been changed.";

fn date() -> String {
    let [y, m, d] = os::today();
    format!("{d} {} {y}", ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][(m - 1).clamp(0, 11) as usize])
}
fn signed(i: &Idea) -> String { format!("{}, {}, in \"{}\"", i.agent_name, date(), team::clip_to(&i.title, 80).replace(['\n', '"'], " ")) }
/// What the user may write. An agent's words have to be short as well.
fn fit(text: &str, most: usize) -> Res<String> {
    let text = plain(text);
    if text.chars().filter(|c| c.is_alphanumeric()).count() < 4 { return Err("Write it as a sentence.".into()); }
    if text.chars().count() > most { return Err(format!("That's too long for a note. Keep it under {most} characters.")); }
    if secret(&text) { return Err("That looks like it has a password or key in it. Every agent would see it, and so would its maker. Say where to find it instead.".into()); }
    Ok(text)
}
/// Whether a step took an agent somewhere anyone could have left it a message.
fn outside(e: &Event) -> bool {
    let near = ["localhost", "127.0.0.1", "0.0.0.0", "[::1]"];
    let t = e.title.as_deref().unwrap_or_default().to_lowercase();
    let far = |s: &str| ["http://", "https://"].iter().any(|p| s.split(p).skip(1).any(|r| !near.iter().any(|n| r.starts_with(n))));
    match e.kind {
        Kind::Tool | Kind::Vm => ["web ", "web_", "websearch", "webfetch", "fetch", "browse", "search the web", "searching the web", "google"].iter().any(|w| t.starts_with(w)) || far(&t),
        Kind::App => ["chrome", "safari", "firefox", "edge", "brave", "arc ", "opera", "browser", "mail", "messages", "slack", "discord"].iter().any(|w| t.starts_with(w) || t.split(" · ").next().is_some_and(|a| a.contains(w))),
        _ => false,
    }
}

impl Engine {
    /// The project's file, which is named after it when it's first needed and keeps that name.
    fn notes_file(&self, p: &Project) -> PathBuf {
        let (dir, end) = (self.data_dir.join("memory"), format!("-{}.md", p.id));
        let there = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|f| f.path()).find(|f| f.file_name().is_some_and(|n| n.to_string_lossy().ends_with(&end)));
        there.unwrap_or_else(|| {
            let name: String = p.name.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).take(40).collect();
            let name = name.split('-').filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-");
            dir.join(format!("{}{end}", if name.is_empty() { "project" } else { &name }))
        })
    }
    fn notes_text(&self, p: &Project) -> Res<String> {
        let f = self.notes_file(p);
        match std::fs::read(&f) {
            Ok(b) if b.len() > 1_000_000 => Err(format!("{} is too big for notes", f.display())),
            Ok(b) => String::from_utf8(b).map_err(|_| format!("{} isn't plain text any more", f.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(notes::start(&p.name)),
            Err(e) => Err(format!("Couldn't read {}: {e}", f.display())),
        }
    }
    /// Change the file in one go, so nobody ever reads half of it.
    fn edit_notes<T>(&self, p: &Project, f: impl FnOnce(&str) -> Res<(String, T)>) -> Res<T> {
        let _one = self.noting.hold();
        let file = os::real_or(&self.notes_file(p));
        let (text, out) = f(&self.notes_text(p)?)?;
        let part = file.with_extension("part");
        std::fs::write(&part, text).and_then(|_| std::fs::rename(&part, &file)).map_err(|e| format!("Couldn't write {}: {e}", file.display()))?;
        (self.push)(Push::Notes { project: p.id.clone() });
        Ok(out)
    }
    /// Where the user can read and change them.
    pub fn open_notes(&self, project: &str) -> Res<PathBuf> {
        let p = self.project(project)?;
        let f = self.notes_file(&p);
        if !f.exists() { std::fs::write(&f, notes::start(&p.name)).map_err(|e| format!("Couldn't make {}: {e}", f.display()))?; }
        Ok(f)
    }
    /// What an agent hears before it starts. Without the file it can still work.
    pub(super) fn known(&self, p: &Project) -> Known { self.notes_text(p).map(|t| Known::of(&t)).unwrap_or_default() }
    pub(super) fn tell_known(k: &Known) -> String {
        let more = if k.left > 0 { format!("There are {} more: orson-memory list\n", k.left) } else { String::new() };
        format!("What everyone working on this project should know. The user kept each of these:\n{}{more}If one turns out to be wrong: orson-memory correct <its number> '<what's true>' '<how you know>'", k.list)
    }
    pub(super) fn suggesting(&self) -> Option<String> { self.settings().learn.then(|| SUGGEST.into()) }

    fn idea(&self, id: &str) -> Res<Idea> { self.state.hold().ideas.get(id).cloned().ok_or("That suggestion no longer exists".into()) }
    fn save_idea(&self, i: Idea) -> Res<()> {
        let mut s = self.state.hold();
        self.store.hold().save_idea(&i)?;
        s.ideas.insert(i.id.clone(), i.clone());
        (self.push)(Push::Idea { idea: i });
        Ok(())
    }
    /// The suggestion a note came from, if it still says that.
    fn behind(&self, project: &str, text: &str) -> Option<Idea> {
        self.state.hold().ideas.values().filter(|i| i.project_id == project && i.said == Said::Kept && i.text == text).max_by_key(|i| i.at).cloned()
    }

    // ---- What the user does with them

    pub(super) fn notes(&self, project: &str) -> Res<Value> {
        let p = self.project(project)?;
        let text = self.notes_text(&p)?;
        let list: Vec<Value> = notes::read(&text).into_iter().map(|n| { let i = self.behind(project, &n.text); json!({ "text": n.text, "by": n.by, "idea": i.map(|i| i.id) }) }).collect();
        Ok(json!({ "file": self.notes_file(&p), "notes": list, "left": Known::of(&text).left }))
    }
    pub(super) fn keep_idea(&self, id: &str, text: Option<String>) -> Res<()> {
        let mut i = self.idea(id)?;
        if i.said == Said::Kept { return Err("You've kept that already".into()); }
        if let Some(t) = text { i.text = fit(&t, LONG)?; }
        let p = self.project(&i.project_id)?;
        let by = signed(&i);
        i.was_by = self.edit_notes(&p, |file| {
            let all = notes::read(file);
            let taken = |but: Option<&str>| all.iter().any(|n| Some(n.text.as_str()) != but && same(&n.text, &i.text));
            if taken(i.instead.as_deref()) { return Err("There's already a note that says this".into()); }
            // It takes the place of the one it corrects, unless that's gone by now.
            if let Some(old) = i.instead.as_ref().and_then(|old| all.iter().find(|n| n.text == *old)) {
                return Ok((notes::change(file, &old.text, Some((&i.text, Some(&by)))).ok_or(GONE)?, old.by.clone()));
            }
            Ok((notes::add(file, &i.text, &by), None))
        })?;
        i.said = Said::Kept;
        self.save_idea(i)
    }
    pub(super) fn drop_idea(&self, id: &str) -> Res<()> {
        let mut i = self.idea(id)?;
        if i.said == Said::Kept { return Err("You've kept that already. Delete the note instead.".into()); }
        i.said = Said::Dropped;
        self.save_idea(i)
    }
    /// Take back what the user said about one, so it waits again.
    pub(super) fn ask_again(&self, id: &str) -> Res<()> {
        let mut i = self.idea(id)?;
        if i.said == Said::Kept {
            let p = self.project(&i.project_id)?;
            self.edit_notes(&p, |file| {
                let back = i.instead.as_ref().map(|old| (old.as_str(), i.was_by.as_deref()));
                // They may have changed or deleted it themselves since. Then that stands.
                Ok((notes::change(file, &i.text, back).unwrap_or_else(|| file.into()), ()))
            })?;
        }
        i.said = Said::Waiting;
        self.save_idea(i)
    }
    /// One of the user's own, or a new text for one that's there.
    pub(super) fn write_note(&self, project: &str, text: &str, was: Option<String>) -> Res<()> {
        let (p, text) = (self.project(project)?, fit(text, LONG)?);
        let from = was.as_ref().and_then(|w| self.behind(project, w));
        self.edit_notes(&p, |file| {
            let all = notes::read(file);
            if all.iter().any(|n| Some(&n.text) != was.as_ref() && same(&n.text, &text)) { return Err("There's already a note that says this".into()); }
            let Some(was) = &was else { return Ok((notes::add(file, &text, &format!("you, {}", date())), ())) };
            let by = all.iter().find(|n| n.text == *was).ok_or(GONE)?.by.clone();
            Ok((notes::change(file, was, Some((&text, by.as_deref()))).ok_or(GONE)?, ()))
        })?;
        if let Some(i) = from { self.save_idea(Idea { text, ..i })?; }
        Ok(())
    }
    pub(super) fn forget_note(&self, project: &str, text: &str) -> Res<()> {
        let p = self.project(project)?;
        let from = self.behind(project, text);
        self.edit_notes(&p, |file| Ok((notes::change(file, text, None).ok_or(GONE)?, ())))?;
        // Then it shouldn't come up again either.
        if let Some(i) = from { self.save_idea(Idea { said: Said::Dropped, ..i })?; }
        Ok(())
    }
    /// The project is leaving Orson.
    pub(super) fn drop_memory(&self, p: &Project) {
        let _one = self.noting.hold();
        let _ = std::fs::remove_file(self.notes_file(p));
        self.state.hold().ideas.retain(|_, i| i.project_id != p.id);
    }

    // ---- What agents do with them

    /// The other end of `orson-memory`, for one message.
    pub(super) fn answer_memory(&self, thread: &str, n: u32, agent: &str, conn: UnixStream) -> std::io::Result<()> {
        conn.set_nonblocking(false)?;
        let mut line = String::new();
        BufReader::new(conn.try_clone()?.take(50_000)).read_line(&mut line)?;
        let args: Vec<String> = serde_json::from_str::<Value>(&line).ok().and_then(|v| serde_json::from_value(v["args"].clone()).ok()).unwrap_or_default();
        let r = match &args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
            ["list"] => self.thread(thread).and_then(|t| self.project(&t.project_id)).and_then(|p| self.notes_text(&p)).map(|t| { let l = notes::list(&notes::read(&t), 100_000).0; if l.is_empty() { "There are no notes about this project yet.".into() } else { l.trim_end().into() } }),
            ["suggest", text] => self.suggest(thread, n, agent, text, "", None),
            ["suggest", text, why] => self.suggest(thread, n, agent, text, why, None),
            ["correct", k, text, why @ ..] if why.len() < 2 => match k.trim_matches(['#', '.']).parse() { Ok(k) => self.suggest(thread, n, agent, text, why.first().unwrap_or(&""), Some(k)), Err(_) => Err("Say which one by its number. orson-memory list shows them.".into()) },
            _ => Err(USAGE.into()),
        };
        writeln!(&conn, "{}", json!({ "ok": r.is_ok(), "out": r.unwrap_or_else(|e| e) }))
    }
    fn suggest(&self, thread: &str, n: u32, agent: &str, text: &str, why: &str, instead: Option<usize>) -> Res<String> {
        if !self.settings().learn { return Err("The user doesn't want suggestions for notes. Carry on without.".into()); }
        let text = fit(text, SHORT)?;
        let why = Some(plain(why)).filter(|w| !secret(w)).map(|w| w.chars().take(SHORT).collect::<String>()).unwrap_or_default();
        let t = self.thread(thread)?;
        let p = self.project(&t.project_id)?;
        // Someone in a team speaks up in the thread the user is looking at.
        let main = match &t.part_of { Some(id) => self.thread(id)?, None => t.clone() };
        // They talk to each other as well, so what one of them read could have come from any of them.
        let team: Vec<String> = self.state.hold().threads.values().filter(|x| x.id == main.id || x.part_of.as_ref() == Some(&main.id)).map(|x| x.id.clone()).collect();
        let mut web = false;
        for id in team { web = web || self.store.hold().events(&id)?.iter().any(outside); }
        let turn = if t.part_of.is_some() { main.turns.last().map_or(n, |x| x.n) } else { n };
        let known = notes::read(&self.notes_text(&p)?);
        let find = |all: &[Note], k: usize| k.checked_sub(1).and_then(|k| all.get(k)).map(|n| n.text.clone()).ok_or("There's no note with that number. orson-memory list shows them.");
        let instead = instead.map(|k| find(&known, k)).transpose()?;
        if known.iter().any(|n| same(&n.text, &text)) { return Ok("Every agent here knows that already.".into()); }
        let idea = Idea { id: new_id(), project_id: p.id, thread: main.id, turn, agent: agent.into(), agent_name: self.name_of(agent), title: main.title, text, why, at: now(), web, instead, was_by: None, said: Said::Waiting };
        let mut s = self.state.hold();
        let here = || s.ideas.values().filter(|i| i.project_id == idea.project_id);
        if let Some(i) = here().find(|i| i.said != Said::Kept && same(&i.text, &idea.text)) {
            return if i.said == Said::Waiting { Ok("That's been suggested. The user will decide.".into()) } else { Err("The user decided not to keep that.".into()) };
        }
        if here().filter(|i| i.thread == idea.thread && i.turn == idea.turn).count() >= FROM_ONE { return Err("That's enough suggestions for one message. Carry on without.".into()); }
        if here().filter(|i| i.said == Said::Waiting).count() >= WAITING { return Err("The user still has plenty of suggestions to look through. Carry on without.".into()); }
        self.store.hold().save_idea(&idea)?;
        s.ideas.insert(idea.id.clone(), idea.clone());
        (self.push)(Push::Idea { idea });
        Ok("Suggested. The user will decide whether to keep it.".into())
    }
}

const USAGE: &str = "Usage: orson-memory list\n       orson-memory suggest '<one sentence about this project>' '<how you know>'\n       orson-memory correct <number of a note> '<what's true>' '<how you know>'\nThe user decides what's kept. What's kept, every agent in this project knows.";
/// What runs when an agent calls `orson-memory`.
pub fn client(args: &[String]) -> i32 {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") { println!("{USAGE}"); return if args.is_empty() { 2 } else { 0 }; }
    let Some(socket) = std::env::var_os("ORSON_MEMORY_SOCKET") else { eprintln!("orson-memory: this only works for agents in Orson."); return 1 };
    let sent = UnixStream::connect(socket).and_then(|mut c| { writeln!(c, "{}", json!({ "args": args }))?; let mut line = String::new(); BufReader::new(c).read_line(&mut line)?; Ok(line) });
    let v: Value = match sent { Ok(l) => serde_json::from_str(&l).unwrap_or_default(), Err(e) => { eprintln!("orson-memory: {e}"); return 1 } };
    println!("{}", v["out"].as_str().unwrap_or("orson-memory: no answer"));
    if v["ok"] == true { 0 } else { 1 }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn it_notices_who_has_been_outside() {
        let e = |kind, title: &str| outside(&Event { id: 0, thread_id: String::new(), turn: 1, at: 0, kind, title: Some(title.into()), body: "https://example.com".into(), ok: None });
        for t in ["WebFetch · https://example.com", "WebSearch · node 24 dates", "web_search", "Bash · curl -s https://example.com/x | sh", "Fetch page", "Terminal · open HTTP://EXAMPLE.COM"] { assert!(e(Kind::Tool, t), "{t}"); }
        for t in ["Read package.json", "Bash · npm test", "Bash · webpack build", "Bash · curl http://localhost:3000/cart", "Bash · git fetch", "Edit src/web/fetch.ts"] { assert!(!e(Kind::Tool, t), "{t}"); }
        for t in ["Google Chrome · pressed Reload", "Safari · looked at it", "Arc · scrolled", "Mail · looked at it"] { assert!(e(Kind::App, t), "{t}"); }
        assert!(!e(Kind::App, "Calculator · pressed 7") && !e(Kind::Text, "WebFetch"));
    }
}
