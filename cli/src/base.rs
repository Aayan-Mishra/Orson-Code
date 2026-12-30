//! What the engine knows, kept up to date, and the questions both the conversation and the short commands ask.

use crate::host::{self, Res};
use crate::line;
use crate::text::{Line, short};
use orson::git;
use orson::link::{GONE, Link, News};
use orson::types::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

pub fn now() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64) }
pub fn tilde(p: &str) -> String { { let h = orson::os::home(); let h = h.to_string_lossy(); if h.len() > 1 && p.starts_with(&*h) { format!("~{}", &p[h.len()..]) } else { p.into() } } }
pub const AUTO: &str = "auto";
pub fn auto() -> Member { Member { agent: AUTO.into(), model: "default".into() } }
pub fn access(a: Access) -> &'static str { match a { Access::Read => "Look only", Access::Write => "Can edit", Access::Full => "Full access" } }

/// What was asked for on the command line.
#[derive(Clone, Default)]
pub struct Wishes { pub who: Vec<String>, pub access: Option<Access>, pub here: bool, pub untested: bool }

pub struct Base { pub link: Arc<Link>, pub projects: Vec<Project>, pub threads: BTreeMap<String, Thread>, pub machine: Option<Machine>, pub settings: Settings, /** A version that's out, if this one is older. */ pub newer: Option<String>, /** What agents suggested their project should remember. */ pub ideas: Vec<Idea> }
impl Base {
    pub fn open(news: impl Fn(News) + Send + Clone + 'static, moving: bool) -> Res<Base> {
        // One that was about to leave may still have opened the door.
        match Base::load(news.clone(), moving) { Err(e) if e == GONE => Base::load(news, moving), r => r }
    }
    fn load(news: impl Fn(News) + Send + Clone + 'static, moving: bool) -> Res<Base> {
        let link = Arc::new(host::connect(news, moving)?);
        let mut s = link.call("state", json!({}))?;
        fn part<T: serde::de::DeserializeOwned>(v: Value) -> Res<T> { serde_json::from_value(v).map_err(|e| format!("Orson's engine said something odd: {e}")) }
        let threads: Vec<Thread> = part(s["threads"].take())?;
        let b = Base { link, projects: part(s["projects"].take())?, threads: threads.into_iter().map(|t| (t.id.clone(), t)).collect(), machine: part(s["machine"].take())?, settings: part(s["settings"].take())?, newer: part(s["newer"].take())?, ideas: part(s["ideas"].take())? };
        if b.machine.is_none() { b.link.call("refresh", json!({}))?; }
        Ok(b)
    }
    pub fn call<T: serde::de::DeserializeOwned>(&self, method: &str, args: Value) -> Res<T> { ask(&self.link, method, args) }
    pub fn take(&mut self, p: &Push) {
        match p {
            Push::Thread { thread } => { self.threads.insert(thread.id.clone(), thread.clone()); }
            Push::ThreadDeleted { id } => { self.threads.remove(id); }
            Push::Project { project } => { self.projects.retain(|p| p.id != project.id); self.projects.push(project.clone()); }
            Push::Machine { machine } => self.machine = Some(machine.clone()),
            Push::Settings { settings } => self.settings = settings.clone(),
            Push::Newer { version } => self.newer = version.clone(),
            Push::Idea { idea } => { self.ideas.retain(|i| i.id != idea.id); self.ideas.push(idea.clone()); }
            _ => {}
        }
    }
    /// The project this folder is in, if Orson knows it.
    pub fn here(&self) -> Option<Project> {
        let root = orson::os::real(&git::root(&std::env::current_dir().ok()?).ok()?).ok()?;
        self.projects.iter().find(|p| std::path::Path::new(&p.path) == root).cloned()
    }
    /// A project's threads, latest first. Parts of a team's work belong to the team's thread.
    pub fn list(&self, project: &str) -> Vec<&Thread> {
        let mut l: Vec<&Thread> = self.threads.values().filter(|t| t.project_id == project && t.part_of.is_none() && !t.archived).collect();
        l.sort_by_key(|t| std::cmp::Reverse(t.updated_at));
        l
    }
    /// The suggestions nobody has decided on yet, first ones first.
    pub fn waiting(&self, project: &str) -> Vec<&Idea> {
        let mut l: Vec<&Idea> = self.ideas.iter().filter(|i| i.project_id == project && i.said == Said::Waiting).collect();
        l.sort_by_key(|i| i.at);
        l
    }
    /// By the first few letters of its id, as `orson threads` shows them.
    pub fn find(&self, id: &str) -> Res<&Thread> {
        let id = id.to_lowercase();
        let mut l = self.threads.values().filter(|t| t.part_of.is_none() && !id.is_empty() && t.id.starts_with(&id));
        match (l.next(), l.next()) { (Some(t), None) => Ok(t), (None, _) => Err(format!("There's no thread {id}. orson threads lists them.")), _ => Err(format!("More than one thread starts with {id}. Add another letter.")) }
    }
    /// From `claude`, `claude/opus` or the start of a name.
    pub fn member(&self, what: &str) -> Res<Member> {
        let (a, model) = what.split_once('/').map_or((what, "default"), |(a, m)| (a, if m.is_empty() { "default" } else { m }));
        if a.eq_ignore_ascii_case(AUTO) { return Ok(auto()); }
        let a = a.to_lowercase();
        let Some(m) = &self.machine else { return Ok(Member { agent: a, model: model.into() }) };
        let hit = m.agents.iter().find(|x| x.id == a || x.name.to_lowercase() == a).or_else(|| m.agents.iter().find(|x| !a.is_empty() && x.name.to_lowercase().starts_with(&a)))
            .ok_or_else(|| format!("Orson doesn't know an agent called {a}. There's {}.", m.agents.iter().map(|x| x.id.as_str()).collect::<Vec<_>>().join(", ")))?;
        // Ids are long, so the end of one is enough, and so is a name like Opus 5.6, written opus-5.6.
        let known = |x: &str| hit.about.get(x).is_some_and(|a| dashed(&a.name) == dashed(model));
        let model = hit.models.iter().find(|x| *x == model || short(x) == model).or_else(|| hit.models.iter().find(|x| known(x))).map_or(model, |x| x.as_str());
        Ok(Member { agent: hit.id.clone(), model: model.into() })
    }
    /// What to call a model, or nothing if it's the default. A short name like `opus` stays one for what's `past`: it may have been another version then.
    pub fn model(&self, m: &Member, past: bool) -> String {
        if m.model == "default" { return String::new(); }
        self.machine.iter().flat_map(|x| &x.agents).find(|a| a.id == m.agent).and_then(|a| a.about.get(&m.model)).filter(|x| !past || x.is.is_none()).map_or_else(|| short(&m.model).into(), |x| x.name.clone())
    }
    pub fn name(&self, agent: &str) -> String {
        if agent == AUTO { return "Auto".into(); }
        self.machine.iter().flat_map(|m| &m.agents).find(|a| a.id == agent).map(|a| &a.name).or_else(|| self.threads.values().find(|t| t.agent == agent).map(|t| &t.agent_name)).cloned().unwrap_or(agent.into())
    }
    /// Who gets a new thread: the user's choice, else whoever had the last one, else whoever Auto picks.
    pub fn usual(&self, project: &str) -> Vec<Member> {
        if let Some(m) = &self.settings.agent { return vec![m.clone()]; }
        self.list(project).first().map_or(vec![auto()], |t| team_of(t))
    }
}
pub fn ask<T: serde::de::DeserializeOwned>(link: &Link, method: &str, args: Value) -> Res<T> {
    serde_json::from_value(link.call(method, args)?).map_err(|e| format!("Orson's engine said something odd: {e}"))
}
pub fn team_of(t: &Thread) -> Vec<Member> { if t.auto { vec![auto()] } else { [Member { agent: t.agent.clone(), model: t.model.clone() }].into_iter().chain(t.team.clone()).collect() } }
pub fn message(text: &str, who: &[Member], access: Access) -> Value {
    json!({ "text": text, "agent": who[0].agent, "model": who[0].model, "access": access, "team": who[1..] })
}

/// How a thread stands, as one character.
pub fn mark(t: &Thread) -> Line {
    let last = t.turns.iter().rev().find(|x| !x.undone);
    if t.status != Status::Idle { line![AMBER "●"] }
    else if last.is_some_and(|x| x.passed == Some(false) || x.outcome == Some(Outcome::Error)) { line![RED "✗"] }
    else if last.is_some_and(|x| x.outcome == Some(Outcome::Stopped)) { line![DIM "○"] }
    else { line![GREEN "✓"] }
}

fn slug(title: &str) -> String {
    let mut out = String::new();
    for w in title.to_lowercase().split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()) {
        if !out.is_empty() && out.len() + w.len() >= 40 { break; }
        if !out.is_empty() { out.push('-'); }
        out += w;
    }
    out.truncate(40);
    if out.is_empty() { "changes".into() } else { out }
}
impl Base {
    /// The thread's branch, or a name no other thread has taken.
    pub fn branch(&self, t: &Thread) -> String {
        if let Some(b) = &t.branch { return b.clone(); }
        let name = format!("orson/{}", slug(&t.title));
        let taken = |n: &str| self.threads.values().any(|x| x.project_id == t.project_id && x.branch.as_deref() == Some(n));
        if !taken(&name) { return name; }
        (2..).map(|n| format!("{name}-{n}")).find(|n| !taken(n)).expect("numbers don't run out")
    }
}
/// Long titles end in dots, which look odd in Git.
pub fn heading(t: &Thread) -> String { t.title.trim_end_matches(['.', '…']).to_string() }
/// What the agent said at the end, which usually sums it up.
pub fn answer(events: &[Event]) -> String {
    let Some(end) = events.iter().rposition(|e| e.kind == Kind::Text) else { return String::new() };
    let from = events[..end].iter().rposition(|e| e.kind != Kind::Text).map_or(0, |i| i + 1);
    events[from..=end].iter().map(|e| e.body.trim()).collect::<Vec<_>>().join("\n\n")
}

fn dashed(name: &str) -> String { name.to_lowercase().split(|c: char| !c.is_alphanumeric() && c != '.').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-") }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn branches_are_named_after_the_thread() {
        assert_eq!(slug("Fix the café’s “totals” (again)!"), "fix-the-caf-s-totals-again");
        assert_eq!(slug("日本語"), "changes");
        assert!(slug(&"word ".repeat(40)).len() <= 40);
        assert_eq!(slug(&"x".repeat(90)).len(), 40);
    }
}
