//! Auto: who gets a message when the user leaves that to Orson.
//!
//! It goes by results, not by reputation. Every message is a kind of task, and Orson already knows
//! which agents got the tests to pass on earlier ones. The user's own rules come first, and an agent
//! that's doing fine keeps its thread, since it knows what was said.

use super::*;

/// What the interface sends in place of an agent.
pub const AUTO: &str = "auto";
/// How long to leave an agent alone after it couldn't go on, for instance because of a usage limit.
const REST: Duration = Duration::from_secs(30 * 60);
/// How many results it takes to outweigh what's assumed about an agent nobody has tried.
const DOUBT: f64 = 2.0;
/// Agents and models change, so an old result counts for less: half after this long.
const FADE_DAYS: f64 = 45.0;

const QUESTIONS: &[&str] = &["why", "what", "whats", "what's", "how", "hows", "how's", "where", "who", "which", "when", "is", "are", "does", "do", "did", "should", "explain", "describe", "summarize", "summarise", "compare", "tell", "show"];
const CHANGES: &[&str] = &["add", "fix", "make", "build", "create", "write", "implement", "change", "update", "remove", "delete", "rename", "refactor", "move", "replace", "support", "allow", "let", "turn", "use", "set", "convert", "migrate", "improve", "clean", "simplify", "split", "extract", "upgrade", "style", "redesign", "solve", "repair", "cover", "document"];
/// Words that point to a kind of task, and how strongly.
const SIGNS: &[(Task, i32, &[&str])] = &[
    (Task::Fix, 3, &["fix", "bug", "bugs", "broken", "breaks", "crash", "crashes", "crashing", "failing", "fails", "regression", "debug"]),
    (Task::Fix, 2, &["error", "errors", "exception", "wrong", "incorrect", "loses", "leak", "leaks", "hangs", "stuck", "doesn't", "doesnt", "won't", "wont", "can't", "cant", "issue", "twice"]),
    (Task::Tests, 3, &["coverage", "e2e", "unittest", "unittests"]),
    (Task::Tests, 2, &["test", "tests", "spec", "specs"]),
    (Task::Docs, 4, &["readme", "docs", "documentation", "changelog", "docstring", "docstrings", "typo", "typos"]),
    (Task::Docs, 2, &["document", "comments", "guide"]),
    (Task::Refactor, 4, &["refactor", "refactoring", "restructure", "deduplicate"]),
    (Task::Refactor, 3, &["simplify", "extract", "rename", "tidy", "cleanup", "split", "modularize", "migrate"]),
    (Task::Interface, 2, &["css", "style", "styles", "styling", "layout", "responsive", "ui", "ux", "design", "redesign", "animation", "animate", "theme", "themes", "font", "fonts", "color", "colors", "colour", "colours", "padding", "margin", "align", "hover", "modal", "dialog", "tooltip", "icon", "icons", "navbar", "sidebar", "dropdown", "mobile"]),
    (Task::Interface, 1, &["button", "buttons", "page", "screen", "menu", "form", "header", "footer", "component", "dark", "light", "tab", "tabs", "landing"]),
];

/// What kind of task a message is, going by its words. A guess, but the same words always get the same one.
pub fn kind_of(text: &str, access: Access) -> Task {
    let lower = text.to_lowercase().replace('’', "'");
    let words = |s: &str| s.split(|c: char| !(c.is_alphanumeric() || c == '\'')).filter(|w| !w.is_empty()).map(String::from).collect::<Vec<_>>();
    let starts = |s: &str| words(s).into_iter().find(|w| !["please", "can", "could", "would", "you", "and", "then", "also", "ok", "okay", "hey", "hi", "so", "now", "just"].contains(&w.as_str()));
    let (mut asks, mut wants) = (false, false);
    for s in lower.split_inclusive(['.', '?', '!', '\n', ';', ',']) {
        let Some(first) = starts(s) else { continue };
        if CHANGES.contains(&first.as_str()) { wants = true; } else if QUESTIONS.contains(&first.as_str()) || s.ends_with('?') { asks = true; }
        // "Find out why and fix it"
        if words(s).windows(2).any(|w| w[0] == "and" && CHANGES.contains(&w[1].as_str())) { wants = true; }
    }
    if access == Access::Read || (asks && !wants) { return Task::Question; }

    let all = words(&lower);
    let mut points: BTreeMap<Task, i32> = BTreeMap::new();
    for (task, n, signs) in SIGNS { *points.entry(*task).or_default() += n * all.iter().filter(|w| signs.contains(&w.as_str())).count() as i32; }
    // Tests that fail are something to fix. Tests that aren't there yet are something to write.
    let has = |list: &[&str]| all.iter().any(|w| list.contains(&w.as_str()));
    if has(&["test", "tests", "coverage"]) && has(&["add", "write", "cover", "missing", "more"]) && !has(&["failing", "fails", "fail", "broken"]) { *points.entry(Task::Tests).or_default() += 4; }
    // One weak sign is no sign: a login page is about logging in. The first one wins a tie, so the order of the tasks matters.
    points.into_iter().filter(|p| p.1 > 1).max_by_key(|p| (p.1, std::cmp::Reverse(p.0))).map_or(Task::Feature, |p| p.0)
}

/// What one earlier message says about whoever worked on it: how well it went, from 0 to 1, and how much that tells.
fn lesson(t: &Turn) -> Option<(f64, f64)> {
    // A team's result isn't one agent's, and stopping says more about the user's plans than the agent.
    if !t.parts.is_empty() || t.ended_at.is_none() { return None; }
    if t.undone { return Some((0.0, 1.0)); }
    match (t.outcome?, t.passed) {
        (Outcome::Stopped, _) => None,
        (Outcome::Error, _) => Some((0.0, 0.5)),
        (Outcome::Done, Some(true)) => Some((if t.attempts <= 1 { 1.0 } else { 0.7 }, 1.0)),
        (Outcome::Done, Some(false)) => Some((0.0, 1.0)),
        // Nothing checked it, but the user kept it.
        (Outcome::Done, None) => Some((0.8, 0.3)),
    }
}

/// How an agent has done, as far as it matters for the task at hand.
#[derive(Clone, Default)]
struct Record { good: f64, weight: f64, /** Passed first try and checked: on this kind of task here, then on anything here. */ alike: (u32, u32), here: (u32, u32), times: Vec<i64> }

/// Someone Auto could pick.
struct Choice { who: Member, name: String, score: f64, record: Record }

impl Engine {
    /// Who should do this. `without` are agents that have already failed at it.
    pub(super) fn pick(&self, project: &str, task: Task, without: &[String]) -> Res<Picked> {
        let rule = self.settings.hold().auto.get(&task).cloned();
        let s = self.state.hold();
        let machine = s.machine.as_ref().ok_or("Orson is still looking for agents. Try again in a moment.")?;
        let ready: Vec<&AgentInfo> = machine.agents.iter().filter(|a| a.ready).collect();
        if ready.is_empty() { return Err("No agent is ready yet. Set one up under Agents.".into()); }
        let named = |m: &Member, why: String, rule: bool| Picked { task, agent: m.agent.clone(), agent_name: ready.iter().find(|a| a.id == m.agent).map_or(m.agent.clone(), |a| a.name.clone()), model: m.model.clone(), why, rule };
        if let Some(m) = rule.filter(|m| !without.contains(&m.agent) && ready.iter().any(|a| a.id == m.agent)) { return Ok(named(&m, "your choice for this".into(), true)); }

        let resting = self.resting.hold();
        let open: Vec<&&AgentInfo> = {
            let left: Vec<_> = ready.iter().filter(|a| !without.contains(&a.id)).collect();
            let awake: Vec<_> = left.iter().copied().filter(|a| resting.get(&a.id).is_none_or(|t| t.elapsed() > REST)).collect();
            if awake.is_empty() { left } else { awake }
        };
        if open.is_empty() { return Err("No other agent is ready to take over.".into()); }

        // What everyone has done so far, by agent and model.
        let mut records: HashMap<Member, Record> = HashMap::new();
        let mut latest: HashMap<&str, (i64, &str)> = HashMap::new();
        let mut worked: HashSet<&str> = HashSet::new();
        for (t, x) in s.threads.values().flat_map(|t| t.turns.iter().map(move |x| (t, x))) {
            if t.part_of.is_none() && latest.get(x.agent.as_str()).is_none_or(|l| l.0 < x.started_at) { latest.insert(&x.agent, (x.started_at, &x.model)); }
            if x.outcome == Some(Outcome::Done) { worked.insert(&x.agent); }
            let Some((value, tells)) = lesson(x) else { continue };
            let (alike, here) = (kind_of(&x.prompt, x.access) == task, t.project_id == project);
            let days = (now() - x.started_at).max(0) as f64 / 86_400_000.0;
            let weight = tells * if alike { 1.0 } else { 0.35 } * if here { 1.0 } else { 0.5 } * 0.5f64.powf(days / FADE_DAYS);
            let model = ready.iter().find(|a| a.id == x.agent).map_or(x.model.as_str(), |a| a.real(&x.model)).to_string();
            let r = records.entry(Member { agent: x.agent.clone(), model }).or_default();
            r.good += value * weight;
            r.weight += weight;
            if let Some(passed) = x.passed.filter(|_| here && !x.undone) {
                let first = (passed && x.attempts <= 1) as u32;
                (r.here.0, r.here.1) = (r.here.0 + first, r.here.1 + 1);
                if alike { (r.alike.0, r.alike.1) = (r.alike.0 + first, r.alike.1 + 1); }
            }
            if alike && x.outcome == Some(Outcome::Done) { r.times.push(x.segments.iter().filter(|s| s.phase == Phase::Work).filter_map(|s| s.end.map(|e| e - s.start)).sum()); }
        }
        let recent = latest.iter().filter(|(a, _)| open.iter().any(|o| o.id == **a)).max_by_key(|(_, l)| l.0).map(|(a, _)| a.to_string());

        let mut choices: Vec<Choice> = vec![];
        for a in &open {
            let usual = latest.get(a.id.as_str()).map(|l| a.real(l.1)).filter(|m| a.models.iter().any(|x| x == m)).or(a.models.first().map(String::as_str)).unwrap_or("default");
            let mut models: Vec<&str> = records.keys().filter(|m| m.agent == a.id && a.models.contains(&m.model)).map(|m| m.model.as_str()).collect();
            models.sort();
            if !models.contains(&usual) { models.insert(0, usual); }
            // Some can't say whether they're signed in. Until one has worked, it's a last resort.
            let unproven = Agent::find(&a.id, &self.data_dir).is_ok_and(|x| x.keeps_quiet()) && !worked.contains(a.id.as_str());
            // A model that fits on this computer is a small one. Fine for a question, a gamble for more.
            let assumed = if unproven { 0.1 } else if a.id == "local" { if task == Task::Question { 0.5 } else { 0.35 } } else { 0.75 };
            for model in models {
                let who = Member { agent: a.id.clone(), model: model.into() };
                let record = records.get(&who).cloned().unwrap_or_default();
                let mut score = (assumed * DOUBT + record.good) / (DOUBT + record.weight);
                // All else being equal, stay with what the user already uses.
                if model == usual { score += 0.01; }
                if recent.as_deref() == Some(a.id.as_str()) { score += 0.02; }
                choices.push(Choice { who, name: a.name.clone(), score, record });
            }
        }
        // There's nothing to pass on a question, so an agent that answers sooner has the edge.
        if task == Task::Question {
            let typical = |c: &Choice| { let mut t = c.record.times.clone(); t.sort(); (t.len() >= 2).then(|| t[t.len() / 2].max(1)) };
            if let Some(best) = choices.iter().filter_map(typical).min() {
                for c in &mut choices { if let Some(t) = typical(c) { c.score -= (0.04 * (t as f64 / best as f64 - 1.0)).min(0.12); } }
            }
        }
        // The first one wins a tie, so the same question gets the same answer.
        let best = choices.iter().enumerate().max_by(|a, b| a.1.score.total_cmp(&b.1.score).then(b.0.cmp(&a.0))).map(|c| c.1).ok_or("No agent is ready yet. Set one up under Agents.")?;
        let r = &best.record;
        let why = if ready.len() == 1 { "the only agent that’s ready".into() }
            else if r.alike.1 > 0 { format!("passed {} of {} first try on {} here", r.alike.0, r.alike.1, task.plural()) }
            else if r.here.1 > 0 { format!("passed {} of {} first try in this project", r.here.0, r.here.1) }
            else if r.weight > 0.0 { "did well for you before".into() }
            else if recent.as_deref() == Some(best.who.agent.as_str()) { "the one you use most lately".into() }
            else { format!("no results yet, so {} goes first", best.name) };
        Ok(named(&best.who, why, false))
    }

    /// What Auto would do right now, for each kind of task.
    pub(super) fn picks(&self, project: &str) -> Res<Vec<Picked>> { Task::ALL.iter().map(|t| self.pick(project, *t, &[])).collect() }

    /// Decide who gets a message that was left to Auto, and write that down.
    pub(super) fn assign(&self, id: &str, n: u32, m: &Message, cancel: &Cancel) -> Res<Message> {
        if m.agent != AUTO { return Ok(m.clone()); }
        // Right after Orson opens it's still finding out who is here.
        for _ in 0..600 {
            if self.state.hold().machine.is_some() || cancel.cancelled() { break; }
            std::thread::sleep(Duration::from_millis(50));
        }
        let t = self.thread(id)?;
        let task = kind_of(&m.text, m.access);
        let last = t.turns.iter().rev().find(|x| x.n < n && !x.undone && x.agent != AUTO);
        let failed = last.filter(|x| x.passed == Some(false) || x.outcome == Some(Outcome::Error));
        let without: Vec<String> = failed.map(|x| x.agent.clone()).into_iter().collect();
        let mut to = match self.pick(&t.project_id, task, &without) {
            // Nobody else is there, so whoever failed gets another go.
            Err(_) if failed.is_some() => self.pick(&t.project_id, task, &[])?,
            r => r?,
        };
        if let Some(x) = failed.filter(|x| x.agent != to.agent) { to.why = format!("{} didn’t get there", x.agent_name); }
        // It knows what was said so far, which is worth more than a slightly better record.
        else if let Some(x) = last.filter(|x| !to.rule && x.outcome == Some(Outcome::Done) && self.is_ready(&x.agent)) {
            (to.agent, to.agent_name, to.model, to.why) = (x.agent.clone(), x.agent_name.clone(), x.model.clone(), "carries on".into());
        }
        self.hand_to(id, n, &to)?;
        Ok(Message { agent: to.agent, model: to.model, ..m.clone() })
    }
    /// Someone to take over from an agent that couldn't go on.
    pub(super) fn next_after(&self, id: &str, n: u32, m: &Message, gone: &mut Vec<String>, why: &str) -> Res<Option<Message>> {
        gone.push(m.agent.clone());
        self.resting.hold().insert(m.agent.clone(), std::time::Instant::now());
        let (t, from) = (self.thread(id)?, Agent::find(&m.agent, &self.data_dir)?.name().to_string());
        let Ok(mut to) = self.pick(&t.project_id, kind_of(&m.text, m.access), gone) else { return Ok(None) };
        self.log(id, n, Kind::Note, None, &format!("{from} couldn't go on: {}\n{} is taking over.", proc::head(why, 500), to.agent_name), Some(false));
        to.why = format!("took over from {from}");
        self.hand_to(id, n, &to)?;
        Ok(Some(Message { agent: to.agent, model: to.model, ..m.clone() }))
    }
    fn is_ready(&self, agent: &str) -> bool { self.state.hold().machine.as_ref().is_some_and(|m| m.agents.iter().any(|a| a.id == agent && a.ready)) && self.resting.hold().get(agent).is_none_or(|t| t.elapsed() > REST) }
    fn hand_to(&self, id: &str, n: u32, to: &Picked) -> Res<()> {
        self.edit(id, |t| {
            (t.agent, t.agent_name, t.model) = (to.agent.clone(), to.agent_name.clone(), to.model.clone());
            if let Some(x) = t.turns.iter_mut().find(|x| x.n == n) { (x.agent, x.agent_name, x.model, x.auto) = (to.agent.clone(), to.agent_name.clone(), to.model.clone(), Some(Auto { task: to.task, why: to.why.clone() })); }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn messages_are_sorted_into_kinds_of_tasks() {
        for (text, task) in [
            ("Splitting $10 between three people loses a cent. Find out why and fix it.", Task::Fix),
            ("Fix the login page. It breaks on Safari.", Task::Fix),
            ("npm test is failing after the last commit, can you fix it?", Task::Fix),
            ("Why is the build so slow?", Task::Question),
            ("How do I add a new route?", Task::Question),
            ("Explain what retry.js does", Task::Question),
            ("Can you explain how sessions work?", Task::Question),
            ("Can you add a login page with GitHub?", Task::Feature),
            ("Add an endpoint that exports notes as CSV", Task::Feature),
            ("Let people share a note with a link", Task::Feature),
            ("Fix the padding on the button in the mobile layout", Task::Interface),
            ("Make the sidebar collapsible and add a hover style", Task::Interface),
            ("Add a dark theme", Task::Interface),
            ("Write tests for the parser", Task::Tests),
            ("Add more coverage for the retry code", Task::Tests),
            ("Fix the failing tests", Task::Fix),
            ("Refactor the payment module into smaller files", Task::Refactor),
            ("Update the README with install steps", Task::Docs),
            ("Fix a typo in the docs", Task::Docs),
            ("", Task::Feature),
            ("日本語のメッセージ", Task::Feature),
        ] { assert_eq!(kind_of(text, Access::Write), task, "{text}"); }
        assert_eq!(kind_of("Fix the login page", Access::Read), Task::Question);
    }
}
