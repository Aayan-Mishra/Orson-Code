//! Several agents on one job.
//!
//! The lead splits the job into parts. Each part is a thread of its own, in its own copy of the
//! project, so the agents can work at the same time without getting in each other's way. A
//! finished part is merged into the lead's copy, and parts that need it start from there. At the
//! end the lead makes sure it all fits together, and the check runs on the whole.

use super::*;
use crate::git::Merged;
use std::io::{BufRead, BufReader, Read, Write};
use crate::os::UnixStream;

const MOST_PARTS: usize = 8;
/// So that two agents can't keep each other busy forever.
const MESSAGES_PER_PART: u32 = 5;
const MOST_CLASHES: u32 = 2;

/// Messages within a team that is at work.
#[derive(Default)]
pub(super) struct Mail { sent: u32, for_lead: Vec<String>, closed: bool }

pub(super) struct Draft { job: String, brief: String, member: Member, needs: Vec<u32> }
struct Seat { key: String, name: String, member: Member }
struct Work<'a> { j: &'a Job<'a>, b: &'a Bounds, snaps: &'a Snapshots, base: &'a str }
enum Joined { Yes, Nothing, Clash { files: Vec<String>, notes: String, tree: String, ours: String }, Marked(Vec<String>) }

const FORM: &str = r#"End your reply with the plan in exactly this form, and nothing after it:
```json
{"parts": [{"job": "Share links in the API", "agent": "<name from the list>", "brief": "<everything its agent needs to know>", "needs": []}]}
```"#;

fn new_ref(id: &str, n: u32) -> String { format!("refs/orson/{id}/{n}-{}", new_id()) }

/// A message as the agent should read it.
pub(super) fn framed(from: &Sender, text: &str) -> String {
    if from.thread.is_none() { return text.into(); }
    format!("{}, who is on another part of the team's work, {}:\n\n{text}{}", from.name, if from.wants_answer { "asks" } else { "says" }, if from.wants_answer { "\n\nYour reply goes back to them." } else { "" })
}

/// Find the plan in what the lead said. Returns the words around it too, for the user.
fn read_plan(said: &[String], seats: &[Seat]) -> Res<(String, Vec<Draft>)> {
    #[derive(Deserialize)]
    struct Plan { parts: Vec<Raw> }
    #[derive(Deserialize)]
    struct Raw { #[serde(default)] job: String, #[serde(default)] agent: String, #[serde(default)] brief: String, #[serde(default)] needs: Vec<u32> }
    let find = |s: &str| s.match_indices('{').find_map(|(i, _)| {
        let v = serde_json::Deserializer::from_str(&s[i..]).into_iter::<Value>().next()?.ok()?;
        v["parts"].is_array().then(|| (s[..i].trim_end().trim_end_matches("json").trim_end_matches('`').trim().to_string(), v))
    });
    // Usually it's in the last thing it said. Some agents hand over their reply line by line.
    let (words, v) = said.last().and_then(|s| find(s)).filter(|p| !p.0.is_empty()).or_else(|| find(&said.join("\n"))).ok_or("there was no JSON with a list of parts in it.")?;
    let plan: Plan = serde_json::from_value(v).map_err(|e| format!("{e}."))?;
    if plan.parts.len() > MOST_PARTS { return Err(format!("{} parts are too many. Use {MOST_PARTS} at most.", plan.parts.len())); }
    let count = plan.parts.len() as u32;
    let mut out = vec![];
    for (i, r) in plan.parts.into_iter().enumerate() {
        let k = i as u32 + 1;
        let seat = seats.iter().find(|s| s.key.eq_ignore_ascii_case(r.agent.trim())).or_else(|| seats.iter().find(|s| s.name.eq_ignore_ascii_case(r.agent.trim())))
            .ok_or_else(|| format!("part {k} is for \"{}\", who isn't on the team. Use one of: {}.", r.agent, seats.iter().map(|s| s.key.as_str()).collect::<Vec<_>>().join(", ")))?;
        if r.brief.trim().is_empty() { return Err(format!("part {k} has no brief.")); }
        if let Some(x) = r.needs.iter().find(|x| **x == k || !(1..=count).contains(*x)) { return Err(format!("part {k} needs part {x}, which can't be.")); }
        let job = if r.job.trim().is_empty() { r.brief.trim().lines().next().unwrap_or_default() } else { r.job.trim() };
        out.push(Draft { job: proc::head(job, 80).into(), brief: r.brief.trim().into(), member: seat.member.clone(), needs: r.needs });
    }
    // Every part has to be able to start at some point.
    let mut ready: Vec<u32> = vec![];
    while let Some(k) = (1..=count).find(|k| !ready.contains(k) && out[*k as usize - 1].needs.iter().all(|x| ready.contains(x))) { ready.push(k); }
    if ready.len() < out.len() { return Err("some parts wait for each other, so none of them could start.".into()); }
    Ok((words, out))
}

impl Engine {
    /// The lead first, then the rest. Two of the same agent get different names.
    fn seats(&self, m: &Message) -> Res<Vec<Seat>> {
        let mut out: Vec<Seat> = vec![];
        for member in std::iter::once(Member { agent: m.agent.clone(), model: m.model.clone() }).chain(m.team.iter().cloned()) {
            let same = out.iter().filter(|s| s.member.agent == member.agent).count();
            let key = if same == 0 { member.agent.clone() } else { format!("{}-{}", member.agent, same + 1) };
            out.push(Seat { key, name: Agent::find(&member.agent, &self.data_dir)?.name().into(), member });
        }
        Ok(out)
    }
    pub(super) fn valid_team(&self, m: &Message, place: Place) -> Res<()> {
        if m.team.is_empty() { return Ok(()); }
        if m.agent == AUTO { return Err("Auto picks one agent. To have several work together, choose who leads.".into()); }
        if m.team.len() >= MOST_PARTS { return Err(format!("A team can have {MOST_PARTS} agents at most")); }
        if place == Place::Here { return Err("A team can't work in your own folder. Start a thread with its own copy of the project.".into()); }
        if !git::can_merge() { return Err("Teams need Git 2.40 or newer to put their work together".into()); }
        self.seats(m).map(|_| ())
    }
    fn parts(&self, id: &str, n: u32) -> Res<Vec<Part>> { self.thread(id)?.turns.into_iter().find(|t| t.n == n).map(|t| t.parts).ok_or("That message no longer exists".into()) }
    fn edit_part(&self, id: &str, n: u32, part: &str, f: impl FnOnce(&mut Part)) -> Res<()> {
        self.edit_turn(id, n, |t| if let Some(p) = t.parts.iter_mut().find(|p| p.id == part) { f(p) })
    }

    // ---- Splitting the job

    /// Ask the lead who should do what. None means it does the job on its own.
    pub(super) fn plan(&self, j: &Job, b: &mut Bounds) -> Res<Option<Vec<Draft>>> {
        let seats = self.seats(j.m)?;
        let team: Vec<String> = seats.iter().enumerate().map(|(i, s)| format!("- {}: {}{}{}", s.key, s.name, if s.member.model == "default" { String::new() } else { format!(" with {}", s.member.model) }, if i == 0 { " (you)" } else { "" })).collect();
        let mut ask = format!("{}\n\n---\n\
            You lead a team on this. Before anyone starts, decide who does what. Read what you need to, but don't change any files yet.\n\n\
            The team:\n{}\n\n\
            Each part goes to one agent, who gets a copy of the project and works at the same time as the others. Finished parts are merged for you.\n\
            - Give each part files of its own where you can. Two parts changing the same lines will clash.\n\
            - An agent sees its brief, the user's message above and the list of parts, but not this conversation. Put the rest in the brief: where to look, what to change, and the exact names, paths and formats the parts have to agree on.\n\
            - \"needs\" lists the numbers of parts that have to be finished first, counting from 1. Leave it empty whenever a part can start from what was agreed.\n\
            - A few solid parts are better than many small ones. Not everyone has to get one, and an agent can get several. You can take parts too.\n\
            - If this is a question, or so small that one agent would be quicker, give an empty list and say why. You then do it yourself.\n\n\
            First tell the user in a sentence or two how you're splitting it and why. {FORM}", j.m.text, team.join("\n"));
        b.can_write = false;
        for attempt in 1..=2 {
            let r = self.timed(j.id, j.n, Phase::Plan, Status::Planning, attempt, || self.consult(j, b, &ask, attempt > 1, true), |r| r.as_ref().is_ok_and(|r| r.error.is_none()))??;
            if j.cancel.cancelled() { return Ok(None); }
            if let Some(e) = r.error { return Err(e); }
            match read_plan(&r.said, &seats) {
                // One part for the lead is the same as no parts.
                Ok((words, d)) if d.is_empty() || (d.len() == 1 && d[0].member == seats[0].member) => {
                    // The user picked a team, so they should hear why there isn't one.
                    let (kind, text) = if words.is_empty() { (Kind::Note, format!("{} decided this is quicker on its own.", seats[0].name)) } else { (Kind::Text, words) };
                    self.log(j.id, j.n, kind, None, &text, None);
                    return Ok(None);
                }
                Ok((words, drafts)) => {
                    if !words.is_empty() { self.log(j.id, j.n, Kind::Text, None, &words, None); }
                    return Ok(Some(drafts));
                }
                Err(e) => ask = format!("Orson couldn't use your plan: {e} Try once more. The team is: {}. {FORM}", seats.iter().map(|s| s.key.as_str()).collect::<Vec<_>>().join(", ")),
            }
        }
        self.log(j.id, j.n, Kind::Note, None, &format!("{} didn't come up with a plan Orson could follow, so it's doing this on its own.", seats[0].name), None);
        Ok(None)
    }

    // ---- Doing the parts

    /// The parts of a team that was stopped, if all the user says now is to go on. The rest of them
    /// would otherwise never be done, and the lead would have to answer without them.
    pub(super) fn left_over(&self, t: &Thread, n: u32, m: &Message) -> Vec<Part> {
        if m.from.is_some() || !goes_on(&m.text) { return vec![]; }
        t.turns.iter().rev().find(|x| x.n < n && !x.undone).filter(|x| x.outcome == Some(Outcome::Stopped) && x.parts.iter().any(|p| p.state == PartState::Stopped)).map(|x| x.parts.clone()).unwrap_or_default()
    }
    /// Everyone but the lead who had a part.
    pub(super) fn members_of(&self, parts: &[Part], lead: &str) -> Vec<Member> {
        let mut all: Vec<Member> = vec![];
        for t in parts.iter().filter_map(|p| self.thread(&p.id).ok()) { if t.agent != lead && all.iter().all(|m| m.agent != t.agent) { all.push(Member { agent: t.agent, model: t.model }); } }
        all
    }
    /// Get a stopped part going again, with its own files and conversation. What's finished stays that way.
    fn pick_up(&self, j: &Job, p: Part, lead: &str) -> Res<Part> {
        if p.state != PartState::Stopped { return Ok(p); }
        let t = self.thread(&p.id)?;
        let done = t.turns.last().map_or(0, |x| x.n);
        let p = Part { error: None, clashes: 0, clashing: vec![], ..p };
        // It was finished, only nobody had looked at it yet.
        if t.turns.last().is_some_and(|x| x.outcome == Some(Outcome::Done)) { return Ok(Part { state: PartState::Working, handled: done - 1, ..p }); }
        let text = if done > 0 { CARRY_ON } else if p.brief.is_empty() { &p.job } else { &p.brief };
        let m = Message { text: text.into(), agent: t.agent.clone(), model: t.model.clone(), access: j.m.access, team: vec![], from: Some(Sender { name: lead.into(), thread: None, wants_answer: false }) };
        let there = self.data_dir.join("worktrees").join(&t.id).exists();
        self.edit(&t.id, |t| { t.queue = vec![m]; t.ready &= there; })?;
        Ok(Part { state: PartState::Waiting, handled: done, ..p })
    }

    /// See the parts through, and return what to tell the lead afterwards.
    pub(super) fn teamwork(&self, j: &Job, b: &Bounds, snaps: &Snapshots, base: &str, plan: Plan) -> Res<String> {
        let lead = Agent::find(&j.m.agent, &self.data_dir)?.name().to_string();
        let start = snaps.take(base, &new_ref(j.id, j.n), &j.m.text)?;
        self.keep(j.id, &b.project, base, &start)?;
        let check = self.thread(j.id)?.check;
        let (drafts, left) = match plan { Plan::New(d) => (d, vec![]), Plan::Left(p) => (vec![], p) };
        let mut parts = left.into_iter().map(|p| self.pick_up(j, p, &lead)).collect::<Res<Vec<_>>>()?;
        // What they had already used up counted the first time.
        let used = |t: &Thread| t.turns.iter().fold((0, 0.0), |a, t| (a.0 + t.tokens, a.1 + t.cost));
        let before = parts.iter().filter_map(|p| self.thread(&p.id).ok()).map(|t| used(&t)).fold((0, 0.0), |a, t| (a.0 + t.0, a.1 + t.1));
        for d in drafts {
            let from = Some(Sender { name: lead.clone(), thread: None, wants_answer: false });
            let brief = Message { text: d.brief.clone(), agent: d.member.agent, model: d.member.model, access: j.m.access, team: vec![], from };
            let t = self.make_thread(j.p, &brief, Place::Worktree, check.clone(), &start.commit, Some((j.id, &d.job)))?;
            self.edit(&t.id, |t| t.queue.push(brief))?;
            parts.push(Part { id: t.id, job: d.job, brief: d.brief, needs: d.needs, state: PartState::Waiting, error: None, handled: 0, clashes: 0, clashing: vec![] });
        }
        self.edit_turn(j.id, j.n, |t| t.parts = parts)?;
        let w = Work { j, b, snaps, base };
        self.teams.hold().insert(j.id.into(), Mail::default());
        let r = self.coordinate(&w);
        let r = if r.is_err() || j.cancel.cancelled() { r.and(self.call_off(&w)) } else { r };
        let mail = self.teams.hold().remove(j.id).unwrap_or_default();

        let threads: Vec<(Part, Thread)> = self.parts(j.id, j.n)?.into_iter().filter_map(|p| { let t = self.thread(&p.id).ok()?; Some((p, t)) }).collect();
        // Their work is in commits by now. The folders only take up space.
        for (_, t) in &threads { self.tidy(&b.project, &t.id); }
        let (tokens, cost) = threads.iter().map(|t| used(&t.1)).fold((0, 0.0), |a, t| (a.0 + t.0, a.1 + t.1));
        self.edit_turn(j.id, j.n, |t| { t.tokens += tokens - before.0; t.cost += (cost - before.1).max(0.0); })?;
        r?;
        self.wrap_up(j, &threads, &mail)
    }

    fn coordinate(&self, w: &Work) -> Res<()> {
        let (id, n) = (w.j.id, w.j.n);
        while !w.j.cancel.cancelled() {
            {
                // Held throughout, so that no message arrives between looking and deciding.
                let mut teams = self.teams.hold();
                let parts = self.parts(id, n)?;
                let state = |k: &u32| parts[*k as usize - 1].state;
                for p in &parts {
                    match p.state {
                        PartState::Waiting => if let Some(k) = p.needs.iter().find(|k| state(k) == PartState::Failed) {
                            self.edit(&p.id, |t| t.queue.clear())?;
                            self.edit_part(id, n, &p.id, |p| { p.state = PartState::Failed; p.error = Some(format!("It needed part {k}, which wasn't finished.")); })?;
                        } else if p.needs.iter().all(|k| matches!(state(k), PartState::Joined | PartState::Stopped)) {
                            let now = self.thread(id)?.commit.ok_or("The team has nothing to start from")?;
                            // One that goes on has its own work, and catches up with the rest by itself.
                            self.edit(&p.id, |t| if t.turns.is_empty() { t.base = now })?;
                            self.edit_part(id, n, &p.id, |p| p.state = PartState::Working)?;
                            self.wake(&p.id, &mut self.running.hold());
                        },
                        PartState::Working => if !self.running.hold().contains_key(&p.id) { self.settle_part(w, p)?; },
                        _ => {}
                    }
                }
                if self.parts(id, n)?.iter().all(|p| !matches!(p.state, PartState::Waiting | PartState::Working)) {
                    if let Some(m) = teams.get_mut(id) { m.closed = true; }
                    return Ok(());
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }

    /// An agent has stopped working on its part. Decide what that means.
    fn settle_part(&self, w: &Work, part: &Part) -> Res<()> {
        let (id, n) = (w.j.id, w.j.n);
        let t = self.thread(&part.id)?;
        let new: Vec<&Turn> = t.turns.iter().filter(|x| x.n > part.handled).collect();
        let Some(last) = new.last() else { return self.edit_part(id, n, &part.id, |p| { p.state = PartState::Failed; p.error = Some("It never started.".into()); }) };
        let (mut error, mut passed_on) = (None, false);
        for x in new.iter().filter(|x| x.outcome == Some(Outcome::Error)) {
            let why = x.error.clone().unwrap_or("It stopped.".into());
            match x.segments.last().map_or(Phase::Work, |s| s.phase) {
                // The work is done, only the check couldn't run. It runs again on the whole.
                Phase::Check => {}
                Phase::Work if let Some(other) = self.stand_in(w.j.m, &t) => {
                    let name = Agent::find(&other.agent, &self.data_dir)?.name().to_string();
                    self.log(id, n, Kind::Note, Some(part.job.clone()), &format!("{} couldn't go on: {}\n{name} is taking over.", x.agent_name, proc::head(&why, 500)), Some(false));
                    self.deliver(id, n, part, Message { text: x.prompt.clone(), agent: other.agent, model: other.model, access: x.access, team: vec![], from: x.from.clone() })?;
                    passed_on = true;
                }
                _ => error = Some(why),
            }
        }
        if passed_on { return self.edit_part(id, n, &part.id, |p| p.handled = last.n); }

        let mut state = if error.is_some() { PartState::Failed } else if last.outcome == Some(Outcome::Stopped) { PartState::Stopped } else { PartState::Joined };
        let can_sort_out = state == PartState::Joined && part.clashes < MOST_CLASHES;
        match self.join(w, part)? {
            Joined::Yes | Joined::Nothing => {}
            Joined::Clash { files, notes, tree, ours } if can_sort_out => return self.sort_out(w, part, files, &notes, &tree, ours),
            Joined::Marked(files) if can_sort_out => {
                self.edit_part(id, n, &part.id, |p| p.clashes += 1)?;
                return self.ask_lead(w, part, &format!("There are still conflict markers in {}. Finish sorting those out, and leave no markers behind.", files.join(", ")));
            }
            _ => {
                state = PartState::Failed;
                error.get_or_insert("Its changes clash with the rest of the work, so they aren't in.".into());
            }
        }
        self.edit_part(id, n, &part.id, |p| { (p.state, p.error, p.handled) = (state, error, last.n); p.clashing.clear(); })?;

        // Whoever asked something can now see the answer and any changes that came of it.
        for x in new.iter().filter(|x| x.outcome == Some(Outcome::Done)) {
            let Some(asker) = x.from.as_ref().filter(|f| f.wants_answer).and_then(|f| f.thread.clone()) else { continue };
            let Some(to) = self.parts(id, n)?.into_iter().find(|p| p.id == asker && !matches!(p.state, PartState::Failed | PartState::Stopped)) else { continue };
            let (them, reply) = (self.thread(&to.id)?, self.reply(&t.id, x.n)?);
            self.log(id, n, Kind::Peer, Some(format!("{} to {}", x.agent_name, them.agent_name)), &reply, None);
            let text = format!("{reply}\n\n[Orson: this answers what you asked.{} If it leaves you nothing to do, just say so.]", if x.files.is_empty() { "" } else { " What they changed is in your copy now." });
            self.deliver(id, n, &to, Message { text, agent: them.agent, model: them.model, access: them.access, team: vec![], from: Some(Sender { name: x.agent_name.clone(), thread: Some(t.id.clone()), wants_answer: false }) })?;
        }
        Ok(())
    }
    /// Someone else on the team, the lead if possible, who hasn't failed at this part.
    fn stand_in(&self, m: &Message, t: &Thread) -> Option<Member> {
        std::iter::once(Member { agent: m.agent.clone(), model: m.model.clone() }).chain(m.team.iter().cloned())
            .find(|a| !t.turns.iter().any(|x| x.agent == a.agent && x.outcome == Some(Outcome::Error)))
    }

    /// Everyone stops. What they did so far goes in if it fits, as it would with one agent.
    fn call_off(&self, w: &Work) -> Res<()> {
        let (id, n) = (w.j.id, w.j.n);
        if let Some(m) = self.teams.hold().get_mut(id) { m.closed = true; }
        let parts = self.parts(id, n)?;
        for p in &parts { self.stop(&p.id)?; }
        for p in &parts { self.settle(&p.id)?; }
        for p in parts.iter().filter(|p| matches!(p.state, PartState::Waiting | PartState::Working)) {
            let fits = p.state == PartState::Waiting || matches!(self.join(w, p)?, Joined::Yes | Joined::Nothing);
            if !fits { self.log(id, n, Kind::Note, Some(p.job.clone()), "What was done so far clashes with the rest, so it isn't in.", Some(false)); }
            self.edit_part(id, n, &p.id, |p| p.state = PartState::Stopped)?;
        }
        Ok(())
    }

    // ---- Putting the work together

    /// Merge what a part changed into the team's copy.
    fn join(&self, w: &Work, part: &Part) -> Res<Joined> {
        let (path, t) = (&w.b.project, self.thread(&part.id)?);
        let Some(theirs) = t.commit.clone() else { return Ok(Joined::Nothing) };
        let marked = git::marked(path, &theirs, &part.clashing)?;
        if !marked.is_empty() { return Ok(Joined::Marked(marked)); }
        if git::tree_of(path, &theirs)? == git::tree_of(path, &t.base)? { return Ok(Joined::Nothing); }
        // As it is now, in case the user changed something there by hand.
        let ours = w.snaps.take(w.base, &new_ref(w.j.id, w.j.n), &t.title)?;
        match git::merge(path, &t.base, &ours.commit, &theirs)? {
            Merged::Clean(tree) => {
                let now = if tree == ours.tree { ours.clone() } else { w.snaps.put(w.base, &ours.tree, &tree, &new_ref(w.j.id, w.j.n), &t.title)? };
                self.keep(w.j.id, path, w.base, &now)?;
                let files = git::stats(path, &ours.commit, &now.commit)?;
                self.edit(&t.id, |t| { t.joins.push((ours.commit, now.commit)); t.base = theirs; })?;
                self.log(w.j.id, w.j.n, Kind::Join, Some(t.title), &files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>().join("\n"), Some(true));
                Ok(Joined::Yes)
            }
            Merged::Clash { tree, files, notes } => { self.keep(w.j.id, path, w.base, &ours)?; Ok(Joined::Clash { files, notes, tree, ours: ours.commit }) }
        }
    }
    /// Put both versions in the part's copy, marked, and have the lead make one of them.
    fn sort_out(&self, w: &Work, part: &Part, files: Vec<String>, notes: &str, tree: &str, ours: String) -> Res<()> {
        let (id, n) = (w.j.id, w.j.n);
        let t = self.thread(&part.id)?;
        let snaps = self.snapshots(&self.bounds(w.j.p, &t.id, Place::Worktree, true)?, &t.id);
        let both = snaps.put(&t.base, &snaps.now(&t.base)?, tree, &new_ref(&t.id, t.turns.last().map_or(0, |x| x.n)), &t.title)?;
        self.edit(&t.id, |t| (t.base, t.commit, t.left) = (ours, Some(both.commit), Some(both.tree)))?;
        self.log(id, n, Kind::Join, Some(part.job.clone()), &files.join("\n"), Some(false));
        let ask = format!("This part is done, but it changed the same places as work that is already in. The folder now has both versions. Sort out:\n- {}\n\n{notes}\n\n\
            Between <<<<<<< and ======= is what the team already has. Between ======= and >>>>>>> is this part's version. Keep what both were after, remove the markers, and leave everything else alone.", files.join("\n- "));
        self.edit_part(id, n, &part.id, |p| { p.clashes += 1; p.clashing = files; })?;
        self.ask_lead(w, part, &ask)
    }
    fn ask_lead(&self, w: &Work, part: &Part, text: &str) -> Res<()> {
        let m = w.j.m;
        self.deliver(w.j.id, w.j.n, part, Message { text: text.into(), agent: m.agent.clone(), model: m.model.clone(), access: m.access, team: vec![], from: Some(Sender { name: "Orson".into(), thread: None, wants_answer: false }) })
    }
    /// Bring a part's copy up to date with the team's work. Says whether that changed anything.
    pub(super) fn catch_up(&self, t: &Thread, b: &Bounds, snaps: &Snapshots) -> Res<bool> {
        let Some(theirs) = t.part_of.as_ref().and_then(|id| self.thread(id).ok()).and_then(|t| t.commit) else { return Ok(false) };
        if git::tree_of(&b.project, &theirs)? == git::tree_of(&b.project, &t.base)? { return Ok(false); }
        let (now, name) = (snaps.now(&t.base)?, new_ref(&t.id, t.turns.last().map_or(0, |x| x.n)));
        // Leave out whatever a check left lying around, but not what the user changed by hand.
        let mine = match &t.commit { Some(c) if t.left.as_ref() == Some(&now) => c.clone(), _ => snaps.take(&t.base, &name, &t.title)?.commit };
        // If it doesn't fit, that gets sorted out once the part is finished.
        let Merged::Clean(tree) = git::merge(&b.project, &t.base, &mine, &theirs)? else { return Ok(false) };
        let new = snaps.put(&t.base, &now, &tree, &name, &t.title)?;
        self.edit(&t.id, |t| (t.base, t.commit, t.left) = (theirs, Some(new.commit), Some(new.tree)))?;
        Ok(now != tree)
    }

    // ---- Talking

    /// Hand a part a message, and set it to work if it isn't. Call with `teams` locked.
    fn deliver(&self, id: &str, n: u32, part: &Part, m: Message) -> Res<()> {
        let mut running = self.running.hold();
        self.edit(&part.id, |t| t.queue.push(m))?;
        if part.state == PartState::Waiting { return Ok(()); }
        self.edit_part(id, n, &part.id, |p| p.state = PartState::Working)?;
        self.wake(&part.id, &mut running);
        Ok(())
    }
    /// The user writes to one part directly.
    pub(super) fn send_to_part(&self, team: &str, id: &str, m: Message) -> Res<()> {
        let teams = self.teams.hold();
        let turn = self.thread(team)?.turns.pop().filter(|_| teams.get(team).is_some_and(|m| !m.closed));
        let (n, part) = turn.and_then(|t| Some((t.n, t.parts.into_iter().find(|p| p.id == id && !matches!(p.state, PartState::Stopped | PartState::Failed))?))).ok_or("This part is finished. Write to the team instead.")?;
        self.deliver(team, n, &part, Message { team: vec![], ..self.valid_message(m)? })
    }
    /// One agent writes to another. Returns what to tell the sender.
    fn tell(&self, from: &str, to: &str, text: &str, asks: bool) -> Res<String> {
        let (me, text) = (self.thread(from)?, text.trim());
        if text.is_empty() { return Err("There is no message".into()); }
        let team = me.part_of.clone().ok_or("You aren't in a team")?;
        let mut teams = self.teams.hold();
        let mail = teams.get_mut(&team).filter(|m| !m.closed).ok_or("The team is done")?;
        let main = self.thread(&team)?;
        let turn = main.turns.last().ok_or("The team is done")?;
        let count = turn.parts.len();
        let own = turn.parts.iter().position(|p| p.id == from).ok_or("You aren't in this team")?;
        if mail.sent >= MESSAGES_PER_PART * count as u32 { return Err("The team has sent enough messages for one job. Finish with what you know.".into()); }
        if to.eq_ignore_ascii_case("lead") {
            mail.sent += 1;
            mail.for_lead.push(format!("{} (part {}): {text}", me.agent_name, own + 1));
            self.log(&team, turn.n, Kind::Peer, Some(format!("{} to {}", me.agent_name, main.agent_name)), text, None);
            return Ok(if asks { "Sent, but the lead only reads it once every part is finished. Decide for yourself, and say what you chose." } else { "Sent. The lead reads it once every part is finished." }.into());
        }
        let k = to.to_lowercase().trim_start_matches("part").trim_start_matches(|c: char| !c.is_ascii_digit()).parse::<usize>().ok().filter(|k| (1..=count).contains(k)).ok_or(format!("Say who it's for: a part from 1 to {count}, or lead"))? - 1;
        if k == own { return Err("That's your own part".into()); }
        let part = &turn.parts[k];
        if matches!(part.state, PartState::Stopped | PartState::Failed) { return Err(format!("Nobody is on part {} any more", k + 1)); }
        let them = self.thread(&part.id)?;
        mail.sent += 1;
        self.log(&team, turn.n, Kind::Peer, Some(format!("{} to {}", me.agent_name, them.agent_name)), text, None);
        if part.state == PartState::Waiting && !asks {
            // It hasn't started, so this can go straight into its brief.
            self.edit(&part.id, |t| if let Some(m) = t.queue.first_mut() { m.text += &format!("\n\n{} (part {}) adds:\n{text}", me.agent_name, own + 1); })?;
        } else {
            self.deliver(&team, turn.n, part, Message { text: text.into(), agent: them.agent, model: them.model, access: turn.access, team: vec![], from: Some(Sender { name: me.agent_name.clone(), thread: Some(me.id.clone()), wants_answer: asks }) })?;
        }
        Ok(if asks { "Sent. The answer comes as a new message once you've finished what you're doing, so don't wait for it here." } else { "Sent." }.into())
    }
    /// The other end of `orson-team`, for one thread.
    pub(super) fn answer(&self, thread: &str, conn: UnixStream) -> std::io::Result<()> {
        conn.set_nonblocking(false)?;
        let mut line = String::new();
        BufReader::new(conn.try_clone()?.take(50_000)).read_line(&mut line)?;
        let v: Value = serde_json::from_str(&line).unwrap_or_default();
        let s = |k: &str| v[k].as_str().unwrap_or_default();
        let r = self.tell(thread, s("to"), s("text"), v["ask"] == true);
        writeln!(&conn, "{}", json!({ "ok": r.is_ok(), "out": r.unwrap_or_else(|e| e) }))
    }

    // ---- What everyone gets told

    /// What an agent has to know about the team it's in.
    pub(super) fn team_notes(&self, team: &str, id: &str) -> Res<Vec<String>> {
        let main = self.thread(team)?;
        let turn = main.turns.last().ok_or("The team is done")?;
        let own = turn.parts.iter().position(|p| p.id == id).ok_or("This part no longer exists")?;
        let list: Vec<String> = turn.parts.iter().enumerate().map(|(i, p)| {
            let who = self.thread(&p.id).map(|t| t.agent_name).unwrap_or_default();
            let state = if i == own { "yours" } else { match p.state {
                PartState::Waiting => "starts later",
                PartState::Working => "being worked on now, so not in your copy",
                PartState::Joined | PartState::Stopped => "in your copy",
                PartState::Failed => "wasn't finished",
            } };
            format!("  {}. {} ({who}): {state}", i + 1, p.job)
        }).collect();
        Ok(vec![
            format!("You are one of a team. The user asked: {}", clip_to(&main.turns.iter().find(|x| x.parts.iter().any(|p| p.id == id)).unwrap_or(turn).prompt, 3_000)),
            format!("The parts:\n{}", list.join("\n")),
            "Do your own part and leave the others alone, even if something of theirs is missing. Go by what was agreed above. Finished parts are merged for you.".into(),
            "If someone has to know something, like a bug in their part or a name you had to change, run: orson-team tell <part number> '<message>'. To ask something, use ask instead of tell. The answer comes as a new message after you finish, so carry on without it. Only write when it matters.".into(),
        ])
    }
    fn wrap_up(&self, j: &Job, parts: &[(Part, Thread)], mail: &Mail) -> Res<String> {
        let reads = j.m.access == Access::Read;
        let mut out = String::from(if reads { "Every part is finished. This is what came of them:\n" } else { "Every part is finished, and the work is together in this folder now. This is what came of them:\n" });
        for (i, (p, t)) in parts.iter().enumerate() {
            let failed_check = t.turns.iter().rev().find_map(|x| x.passed) == Some(false);
            let state = match p.state {
                PartState::Failed => format!("NOT FINISHED. {}", clip_to(p.error.as_deref().unwrap_or_default(), 800)),
                PartState::Stopped => "stopped by the user, so leave it as it is".into(),
                _ if failed_check => "in, but its check still failed".into(),
                _ if t.joins.is_empty() => "done, without changing files".into(),
                _ => "in".into(),
            };
            let said = t.turns.last().and_then(|x| self.reply(&t.id, x.n).ok()).unwrap_or_default();
            out += &format!("\n{}. {} ({}): {state}\n{}\n", i + 1, p.job, t.agent_name, clip_to(&said, 1_500));
        }
        if !mail.for_lead.is_empty() { out += &format!("\nMessages for you:\n- {}\n", mail.for_lead.join("\n- ")); }
        out += if reads { "\nNow answer the user yourself, as one answer. Check anything that doesn't add up." } else {
            "\nNow look at it as one piece of work. Make sure the parts fit together, fix what doesn't, and do whatever wasn't finished. Leave alone what's fine. Then tell the user in a few sentences what was done. They don't need to hear about the parts."
        };
        Ok(out)
    }
}

/// Where a team starts from: a plan the lead just made, or the parts of one that was stopped.
pub(super) enum Plan { New(Vec<Draft>), Left(Vec<Part>) }
/// What the island's button says for the user.
pub(super) const CARRY_ON: &str = "Carry on where you left off.";
/// Whether that's all a message says.
fn goes_on(text: &str) -> bool {
    let t = text.trim().trim_end_matches(['.', '!']).trim().to_lowercase();
    ["carry on", "continue", "go on", "keep going", "resume", "pick up"].iter().any(|s| t.strip_prefix(s).is_some_and(|rest| matches!(rest.trim(), "" | "please" | "where you left off" | "from where you left off" | "where you stopped")))
}

pub(super) fn clip_to(s: &str, most: usize) -> String { if s.len() > most { format!("{}\n[…]", proc::head(s, most)) } else { s.into() } }

/// What runs when an agent calls `orson-team tell 2 '<message>'`.
pub fn client(args: &[String]) -> i32 {
    let (ask, to, text) = match args {
        [how, to, text @ ..] if (how == "ask" || how == "tell") && !text.is_empty() => (how == "ask", to, text.join(" ")),
        _ => { println!("Usage: orson-team tell <part number or lead> '<message>'\n       orson-team ask <part number> '<question>'\nThe answer to a question comes as a new message after you finish."); return if args.is_empty() { 2 } else { 0 }; }
    };
    let Some(socket) = std::env::var_os("ORSON_TEAM_SOCKET") else { eprintln!("orson-team: you aren't in a team."); return 1 };
    let sent = UnixStream::connect(socket).and_then(|mut c| { writeln!(c, "{}", json!({ "to": to, "text": text, "ask": ask }))?; let mut line = String::new(); BufReader::new(c).read_line(&mut line)?; Ok(line) });
    let v: Value = match sent { Ok(l) => serde_json::from_str(&l).unwrap_or_default(), Err(e) => { eprintln!("orson-team: {e}"); return 1 } };
    println!("{}", v["out"].as_str().unwrap_or("orson-team: no answer"));
    if v["ok"] == true { 0 } else { 1 }
}
