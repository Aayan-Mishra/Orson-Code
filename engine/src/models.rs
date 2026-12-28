//! What's worth knowing before choosing a model: its name, what it's good at, and how it scores
//! out of 5 for price, intelligence and speed. More is always better, so a cheap model scores high.
//!
//! No score is a guess. A model without a figure to go by has none:
//! - Price is what the maker charges for use without a plan, or what the agent says it costs.
//! - Intelligence is the Epoch Capabilities Index, by Epoch AI (epoch.ai/benchmarks/eci), CC BY 4.0.
//! - Speed is how the maker describes that line of models. Nobody publishes measurements that
//!   can be reused, so this is the roughest of the three.
//!
//! `python3 scripts/models.py` compares this with the current figures. Run it before a release.

use crate::local;
use crate::types::About;
use serde_json::Value;
use std::collections::BTreeMap;

/// A model as an agent lists it, with whatever it says about it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Offer { pub id: String, pub name: String, pub note: String, /** Which model it is, if the name doesn't say. */ pub is: Option<String>, /** A shorter name for it, which can mean another one tomorrow. */ pub alias: Option<String>, pub older: bool, /** In dollars for a million tokens in and out. */ pub cost: Option<[f64; 2]> }
impl Offer {
    pub fn new(id: &str) -> Offer { Offer { id: id.into(), ..Default::default() } }
    pub fn named(id: &str, name: &str, note: &str) -> Offer { Offer { id: id.into(), name: name.into(), note: note.into(), ..Default::default() } }
}

struct Known { id: &'static str, name: &'static str, /** Zero if Epoch has none. */ index: f32, /** Zero if the maker doesn't say. */ speed: u8, cost: [f64; 2], note: &'static str }
const fn k(id: &'static str, name: &'static str, index: f32, speed: u8, input: f64, output: f64, note: &'static str) -> Known { Known { id, name, index, speed, cost: [input, output], note } }
/// Figures from 28 December 2026.
const KNOWN: &[Known] = &[
    // Anthropic calls Haiku fastest, Sonnet fast, and Opus and Fable moderate.
    k("claude-opus-5-6", "Opus 5.6", 174.70, 3, 4.0, 20.0, "Long coding jobs and everyday work"),
    k("claude-sonnet-5-6", "Sonnet 5.6", 168.94, 4, 2.0, 10.0, "Quick and capable, for less than Opus"),
    k("claude-fable-5-2", "Fable 5.2", 172.09, 3, 8.0, 40.0, "The hardest problems and very long jobs"),
    k("claude-haiku-5-5", "Haiku 5.5", 160.05, 5, 0.1, 0.5, "Small, quick jobs for very little"),
    k("claude-opus-5-5", "Opus 5.5", 168.29, 3, 4.0, 20.0, "The Opus before 5.6, at the same price"),
    k("claude-opus-5", "Opus 5", 164.26, 3, 5.0, 25.0, "An earlier Opus. Costs more than 5.6"),
    k("claude-opus-4-8", "Opus 4.8", 159.60, 3, 5.0, 25.0, "The last Opus 4. Costs more than 5.6"),
    k("claude-opus-4-7", "Opus 4.7", 156.92, 3, 5.0, 25.0, "An old Opus. Costs more than 5.6"),
    k("claude-opus-4-6", "Opus 4.6", 155.96, 3, 5.0, 25.0, "The oldest Opus here. Costs more than 5.6"),
    k("claude-sonnet-5-5", "Sonnet 5.5", 165.94, 4, 2.0, 10.0, "The Sonnet before 5.6, at the same price"),
    k("claude-sonnet-5", "Sonnet 5", 156.70, 4, 2.0, 10.0, "An earlier Sonnet, at the same price"),
    k("claude-sonnet-4-6", "Sonnet 4.6", 151.90, 4, 3.0, 15.0, "An old Sonnet. Costs more than 5.6"),
    k("claude-fable-5-1", "Fable 5.1", 166.26, 3, 10.0, 50.0, "The Fable before 5.2. Costs more"),
    k("claude-fable-5", "Fable 5", 163.62, 3, 10.0, 50.0, "An earlier Fable. Costs more than 5.2"),
    k("claude-haiku-4-5", "Haiku 4.5", 141.90, 5, 1.0, 5.0, "An old Haiku. Costs more than 5.5"),
    // OpenAI rates Astra 2, Sol 3, and Terra and Luna 4 out of 5 for speed.
    k("gpt-6.3-astra", "GPT-6.3 Astra", 174.66, 2, 8.0, 40.0, "Demanding work from start to finish"),
    k("gpt-6.2-astra", "GPT-6.2 Astra", 171.04, 2, 8.0, 40.0, "The Astra before 6.3, at the same price"),
    k("gpt-6-astra", "GPT-6 Astra", 169.43, 2, 10.0, 50.0, "An earlier Astra. Costs more than 6.3"),
    k("gpt-6.2-sol", "GPT-6.2 Sol", 169.33, 3, 2.0, 10.0, "Everyday coding, writing and planning"),
    k("gpt-6.1-sol", "GPT-6.1 Sol", 168.00, 3, 2.0, 10.0, "The Sol before 6.2, at the same price"),
    k("gpt-6-sol", "GPT-6 Sol", 163.85, 3, 2.0, 10.0, "An earlier Sol, at the same price"),
    k("gpt-6.1-terra", "GPT-6.1 Terra", 167.52, 4, 1.0, 5.0, "Clear writing, pictures and computer use"),
    k("gpt-6-luna", "GPT-6 Luna", 156.86, 4, 0.1, 0.5, "Small, focused jobs in large numbers"),
    k("gpt-5.6-sol", "GPT-5.6 Sol", 162.92, 0, 5.0, 30.0, "An older Sol. Costs more than 6.2"),
    k("gpt-5.6-terra", "GPT-5.6 Terra", 160.56, 0, 2.0, 12.0, "An older Terra. Costs more than 6.1"),
    k("gpt-5.4", "GPT-5.4", 157.69, 0, 2.5, 15.0, "An old model for coding"),
    k("gpt-5.5", "GPT-5.5", 160.16, 0, 5.0, 30.0, "An older all-rounder"),
    k("gpt-5.4-mini", "GPT-5.4 Mini", 149.20, 4, 0.75, 4.5, "Simple coding tasks"),
    // Google describes Neon, Helium and Hydrogen as fast, and says nothing of Carbon.
    k("gemini-4-neon", "Gemini 4 Neon", 170.89, 4, 3.0, 15.0, "Hard coding and research, done quickly"),
    k("gemini-4-carbon", "Gemini 4 Carbon", 169.61, 0, 4.0, 20.0, "Deep reasoning about complex software"),
    k("gemini-helium", "Gemini Helium", 166.72, 4, 1.5, 7.5, "Everyday tasks and many agents at once"),
    k("gemini-4-hydrogen", "Gemini 4 Hydrogen", 165.63, 4, 1.5, 7.5, "Everyday coding"),
    k("gemini-3.8-flash", "Gemini 3.8 Flash", 158.17, 0, 1.5, 7.5, "An earlier everyday model"),
    k("gemini-3.5-flash-lite", "Gemini 3.5 Flash-Lite", 145.51, 0, 0.3, 2.5, "Simple jobs in large numbers"),
    // Grok 4.7 is called twice as fast as others like it, and as fast as 4.6.
    k("grok-4.7", "Grok 4.7", 156.20, 4, 2.0, 6.0, "Long, difficult coding jobs"),
    k("grok-4.6", "Grok 4.6", 157.62, 4, 2.0, 6.0, "The Grok before 4.7, at the same price"),
    k("grok-4.5", "Grok 4.5", 154.74, 0, 2.0, 6.0, "An earlier Grok, at the same price"),
    // Meta doesn't say how fast its models are.
    k("muse-wonder-1.0", "Muse Wonder", 161.66, 0, 4.0, 20.0, "Complex software and long jobs"),
    k("muse-spark-1.3", "Muse Spark 1.3", 158.15, 0, 1.25, 4.25, "Coding, a step below Wonder"),
    k("muse-spark-1.2", "Muse Spark 1.2", 154.69, 0, 1.25, 4.25, "The Spark before 1.3"),
    k("muse-spark-1.1", "Muse Spark 1.1", 154.59, 0, 1.25, 4.25, "An earlier Spark"),
    k("muse-ember-1.1", "Muse Ember 1.1", 160.28, 0, 0.07, 0.35, "Small jobs in large numbers"),
    k("muse-ember-1.0", "Muse Ember", 158.09, 0, 0.1, 0.5, "The Ember before 1.1"),
    // Nor do the makers of these.
    k("kimi-k3.1-pro", "Kimi K3.1 Pro", 161.08, 0, 2.0, 10.0, "Coding with a lot to read at once"),
    k("kimi-k3", "Kimi K3", 158.36, 0, 3.0, 15.0, "The Kimi before K3.1 Pro"),
    k("kimi-k2.7-code", "Kimi K2.7 Code", 151.02, 0, 0.95, 4.0, "An older Kimi made for coding"),
    k("glm-5.4", "GLM-5.4", 157.52, 0, 1.4, 4.4, "Long coding jobs and big projects"),
    k("glm-5.3", "GLM-5.3", 156.81, 0, 1.4, 4.4, "The GLM before 5.4"),
    k("glm-5.3-flash", "GLM-5.3 Flash", 153.42, 0, 0.15, 0.5, "Everyday coding, lighter than GLM-5.3"),
    k("deepseek-v4.1-flash", "DeepSeek V4.1 Flash", 156.66, 0, 0.15, 0.6, "Everyday coding"),
    k("deepseek-v4-pro", "DeepSeek V4 Pro", 149.94, 0, 0.66, 1.98, "DeepSeek’s larger model"),
    k("qwen4-max", "Qwen4 Max", 159.55, 0, 1.413, 4.24, "Qwen’s most capable model"),
    k("qwen4-35b-a3b", "Qwen4 35B", 150.90, 0, 0.06, 0.36, "A small open model for coding"),
    k("qwen3.8-27b", "Qwen3.8 27B", 150.70, 0, 0.5, 3.5, "Coding and long tasks"),
    k("qwen3.5-9b", "Qwen3.5 9B", 139.40, 0, 0.3, 0.807, "A small all-rounder"),
    k("gemma4-31b", "Gemma 4 31B", 145.85, 0, 0.14, 0.4, "Google’s open model"),
    k("mistral-5-flash", "Mistral 5 Flash", 160.13, 0, 0.21, 0.6, "Everyday coding"),
    k("mistral-large-4", "Mistral Large 4", 153.90, 0, 0.7, 2.1, "Mistral’s largest open model"),
    k("hy4", "Hy4", 160.29, 0, 0.834, 2.501, "Tencent’s model for agents and coding"),
    k("inkling-2-small", "Inkling 2 Small", 158.46, 0, 0.3, 1.0, "An open model for coding and pictures"),
];

/// A name with everything taken off that differs between places offering the same model.
fn plain(id: &str) -> String {
    let id = id.to_lowercase();
    let id = id.rsplit('/').next().unwrap_or_default();
    // Amazon adds the maker in front and its own version at the end.
    let id = id.split_once("anthropic.").map_or(id, |x| x.1.split("-v1").next().unwrap_or_default()).split('[').next().unwrap_or_default();
    id.split(|c: char| !c.is_ascii_alphanumeric()).filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-")
}
/// How hard a model thinks, for agents that list one several times. From least to most.
const EFFORTS: [&str; 6] = ["minimal", "low", "medium", "high", "xhigh", "max"];
/// The model behind a name, and the effort in it. The whole name is tried first, because
/// what looks like an effort or a date can be part of it.
fn find(id: &str) -> Option<(&'static Known, Option<&'static str>)> {
    let (mut id, mut effort) = (plain(id), None);
    loop {
        if let Some(k) = KNOWN.iter().find(|k| plain(k.id) == id) { return Some((k, effort)); }
        let (rest, end) = id.rsplit_once('-')?;
        if let Some(e) = EFFORTS.iter().find(|e| **e == end) { effort = Some(*e); }
        else if !matches!(end, "free" | "cloud" | "latest" | "preview" | "thinking") && !(end.len() == 8 && end.bytes().all(|b| b.is_ascii_digit())) { return None; }
        id = rest.into();
    }
}

/// The highest score whose line this reaches.
fn score(x: f64, lines: [f64; 4]) -> u8 { 1 + lines.iter().filter(|l| x >= **l).count() as u8 }
fn smart(index: f32) -> u8 { score(index as f64, [150.0, 158.0, 164.0, 170.0]) }
/// Agents read about three times as much as they write, before what they can reuse.
fn cheap([input, output]: [f64; 2]) -> u8 { score(-(input * 3.0 + output) / 4.0, [-12.0, -6.0, -3.5, -1.0]) }

fn about(o: &Offer, agent: &str, here: bool) -> About {
    let is = o.is.as_deref().unwrap_or(&o.id);
    let known = find(is);
    let k = known.map(|k| k.0);
    let free = here || o.id.starts_with("ollama/") || o.id.starts_with("lmstudio/");
    let tail = o.id.rsplit('/').next().unwrap_or_default();
    let same = || k.map(|k| k.name).filter(|_| known.is_some_and(|k| k.1.is_none())).map(String::from);
    let name = if o.id == "default" { "Default".into() } else if !o.name.is_empty() && o.name != o.id { o.name.clone() } else { same().unwrap_or_else(|| if !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_lowercase()) { tail[..1].to_uppercase() + &tail[1..] } else { tail.into() }) };
    let said = if o.note.is_empty() { local::note(&o.id) } else { &o.note };
    let note = if o.id == "default" { k.map_or(format!("Whatever {agent} is set to use"), |k| format!("Whatever {agent} suggests. Now {}", k.name)) }
        else if here && !said.is_empty() { said.trim_end_matches('.').into() }
        else { k.map_or(said.trim().trim_end_matches('.'), |k| k.note).into() };
    let effort = match known { Some((_, e)) => e, None => EFFORTS.into_iter().find(|e| tail.ends_with(&format!("-{e}"))) }.map(String::from);
    let cost = if free { Some([0.0, 0.0]) } else { o.cost.or(k.map(|k| k.cost).filter(|c| c[1] > 0.0)).or(tail.ends_with("free").then_some([0.0, 0.0])) };
    About { name, note, price: cost.map(cheap), smart: k.map(|k| k.index).filter(|i| *i > 0.0).map(smart), fast: k.map(|k| k.speed).filter(|s| *s > 0 && !free), cost, older: o.older, effort, is: None }
}
/// Every model an agent offers, and what to say about each.
pub fn describe(offers: &[Offer], agent: &str, here: bool) -> (Vec<String>, BTreeMap<String, About>) {
    let mut all: BTreeMap<_, _> = offers.iter().map(|o| (o.id.clone(), about(o, agent, here))).collect();
    for o in offers { if let Some(a) = &o.alias && !all.contains_key(a) { all.insert(a.clone(), About { is: Some(o.id.clone()), ..about(o, agent, here) }); } }
    (offers.iter().map(|o| o.id.clone()).collect(), all)
}
/// Put a model's efforts in order, where it's listed once for each.
pub fn by_effort(offers: &mut [Offer]) {
    let split = |o: &Offer| o.id.rsplit_once('-').and_then(|(m, e)| Some((m.to_string(), EFFORTS.iter().position(|x| *x == e)? + 1))).unwrap_or((o.id.clone(), 0));
    let first: Vec<String> = offers.iter().map(|o| split(o).0).collect();
    offers.sort_by_key(|o| { let (m, e) = split(o); (first.iter().position(|x| *x == m), e) });
}

/// Claude Code's own menu, out of its answer to a greeting. Each model goes by its full name:
/// `opus` means another one after an update, and what a thread was made with shouldn't change.
pub fn claude_menu(line: &str) -> Vec<Offer> {
    let Ok(v) = serde_json::from_str::<Value>(line) else { return vec![] };
    let mut all: Vec<Offer> = vec![];
    for m in v["response"]["response"]["models"].as_array().into_iter().flatten() {
        let Some(value) = m["value"].as_str() else { continue };
        let is = m["resolvedModel"].as_str().unwrap_or(value);
        let id = if value == "default" { value } else { is };
        if let Some(o) = all.iter_mut().find(|o| o.id == id) { if o.alias.is_none() && value != id { o.alias = Some(value.into()); } continue; }
        all.push(Offer { id: id.into(), name: m["displayName"].as_str().unwrap_or_default().into(), note: m["description"].as_str().unwrap_or_default().into(), is: Some(is.into()), alias: (value != id).then(|| value.into()), older: m["overflow"] == true, cost: None });
    }
    all
}
/// Hermes Agent puts a model's provider in front, as in `openrouter:z-ai/glm-5.1`, and once more in its name.
pub fn without_provider(offers: &mut [Offer]) {
    for o in offers {
        let Some((_, model)) = o.id.split_once(':') else { continue };
        o.name = if matches!(find(model), Some((_, None))) { String::new() } else { model.rsplit('/').next().unwrap_or_default().into() };
        (o.is, o.note) = (Some(model.into()), String::new());
    }
}
/// What OpenCode has on file about the models it lists. Some can't use tools, so they
/// could never change a file, and those are left out.
pub fn opencode_details(offers: &mut Vec<Offer>, file: &Value) {
    offers.retain(|o| o.id.split_once('/').is_none_or(|(maker, id)| file[maker]["models"][id]["tool_call"] != false));
    for o in offers {
        let Some((maker, id)) = o.id.split_once('/') else { continue };
        let m = &file[maker]["models"][id];
        o.name = m["name"].as_str().unwrap_or_default().trim_end_matches(" (latest)").into();
        o.note = m["description"].as_str().unwrap_or_default().into();
        o.cost = m["cost"]["input"].as_f64().zip(m["cost"]["output"].as_f64()).map(|c| [c.0, c.1]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn one(id: &str) -> About { about(&Offer::new(id), "Agent", false) }

    #[test]
    fn a_model_is_known_by_all_its_names() {
        for id in ["claude-opus-5-6", "claude-opus-5.6", "anthropic/claude-opus-5-6", "global.anthropic.claude-opus-5-6", "us.anthropic.claude-opus-5-6-v1:0", "claude-opus-5-6[1m]", "openrouter/anthropic/claude-opus-5.6"] { assert_eq!(one(id).name, "Opus 5.6", "{id}"); }
        assert_eq!(one("claude-haiku-4-5-20251001").name, "Haiku 4.5");
        assert_eq!(one("kimi-k3:cloud").name, "Kimi K3");
        // It ends like an effort, but that's its name.
        assert_eq!(one("qwen4-max").name, "Qwen4 Max");
    }
    #[test]
    fn similar_names_are_not_mixed_up() {
        for id in ["claude-opus-5-7", "claude-opus", "gpt-6.3", "gpt-6.3-astra-healthcare", "claude-opus-5-5-fast", "glm-5.3-prime", "my-claude-opus-5-6"] {
            let a = one(id);
            assert_eq!((a.price, a.smart, a.fast), (None, None, None), "{id}");
            assert_eq!(a.name, id);
        }
    }
    #[test]
    fn scores_follow_the_figures() {
        let s = |id: &str| { let a = one(id); (a.price, a.smart, a.fast) };
        assert_eq!(s("claude-opus-5-6"), (Some(2), Some(5), Some(3)));
        assert_eq!(s("claude-fable-5-2"), (Some(1), Some(5), Some(3)));
        assert_eq!(s("claude-sonnet-5-6"), (Some(3), Some(4), Some(4)));
        assert_eq!(s("claude-haiku-5-5"), (Some(5), Some(3), Some(5)));
        assert_eq!(s("gpt-6.3-astra"), (Some(1), Some(5), Some(2)));
        // Its maker doesn't say how fast it is, so neither does Orson.
        assert_eq!(s("muse-wonder-1.0"), (Some(2), Some(3), None));
        for k in KNOWN { let a = one(k.id); for x in [a.price, a.smart, a.fast].into_iter().flatten() { assert!((1..=5).contains(&x)); } }
    }
    #[test]
    fn every_model_is_listed_once_with_a_short_note() {
        for (i, k) in KNOWN.iter().enumerate() {
            assert!(!k.note.is_empty() && k.note.chars().count() <= 46 && !k.note.ends_with('.'), "{}: {}", k.id, k.note);
            assert!(KNOWN[..i].iter().all(|x| plain(x.id) != plain(k.id)), "{} is there twice", k.id);
        }
    }
    #[test]
    fn effort_is_told_apart_from_the_name() {
        let a = about(&Offer::named("gemini-4-hydrogen-xhigh", "Gemini Hydrogen (XHigh)", ""), "Antigravity", false);
        assert_eq!((a.name.as_str(), a.note.as_str(), a.effort.as_deref(), a.smart), ("Gemini Hydrogen (XHigh)", "Everyday coding", Some("xhigh"), Some(4)));
        assert_eq!((one("gemini-9-low").effort.as_deref(), one("qwen4-max").effort, one("claude-opus-5-6").effort), (Some("low"), None, None));
    }
    #[test]
    fn efforts_go_from_least_to_most() {
        let mut l: Vec<Offer> = ["b-high", "b-xhigh", "b-medium", "b-low", "a-high", "a-low", "plain"].map(Offer::new).into();
        by_effort(&mut l);
        assert_eq!(l.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["b-low", "b-medium", "b-high", "b-xhigh", "a-low", "a-high", "plain"]);
    }
    #[test]
    fn an_id_is_not_a_name() { assert_eq!(about(&Offer::named("kimi-k3:cloud", "kimi-k3:cloud", "Ollama model"), "Codex", false).name, "Kimi K3"); }
    #[test]
    fn claude_code_has_its_own_menu() {
        let line = json!({ "type": "control_response", "response": { "subtype": "success", "response": { "account": { "email": "someone@example.com" }, "models": [
            { "value": "default", "resolvedModel": "claude-opus-5-6", "displayName": "Default (recommended)", "description": "Opus 5.6 · For complex work" },
            { "value": "opus", "resolvedModel": "claude-opus-5-6", "displayName": "Opus 5.6", "description": "For complex work" },
            { "value": "claude-opus-5-5", "resolvedModel": "claude-opus-5-5", "displayName": "Opus 5.5", "overflow": true },
            { "value": "claude-opus-9", "displayName": "Opus 9", "description": "Not known to Orson yet." }] } } }).to_string();
        let (ids, about) = describe(&claude_menu(&line), "Claude Code", false);
        assert_eq!(ids, ["default", "claude-opus-5-6", "claude-opus-5-5", "claude-opus-9"]);
        assert_eq!(about["default"].note, "Whatever Claude Code suggests. Now Opus 5.6");
        assert_eq!(about["default"].smart, Some(5));
        assert!(about["claude-opus-5-5"].older && !about["claude-opus-5-6"].older);
        // Threads from before still say `opus`. It isn't listed, but Orson knows which one it is.
        assert_eq!((about["opus"].name.as_str(), about["opus"].is.as_deref()), ("Opus 5.6", Some("claude-opus-5-6")));
        // One that came out after this version of Orson still has what Claude Code says about it.
        assert_eq!((about["claude-opus-9"].name.as_str(), about["claude-opus-9"].note.as_str(), about["claude-opus-9"].smart), ("Opus 9", "Not known to Orson yet", None));
        assert!(!format!("{about:?}").contains("example.com"));
        for bad in ["", "{}", "[]", r#"{"response":{"response":{"models":[{}, 3, {"value": 4}]}}}"#] { assert!(claude_menu(bad).is_empty()); }
    }
    #[test]
    fn opencode_knows_what_it_lists() {
        let mut l = vec![Offer::new("nvidia/translator"), Offer::new("nvidia/z-ai/glm-5.3-flash"), Offer::new("someone/new-model"), Offer::new("opencode/big-pickle"), Offer::new("ollama/bonsai-2:9b"), Offer::new("opencode/other-free")];
        opencode_details(&mut l, &json!({ "nvidia": { "models": { "translator": { "tool_call": false }, "z-ai/glm-5.3-flash": { "name": "GLM-5.3-Flash", "description": "Something longer", "cost": { "input": 0, "output": 0 } } } }, "opencode": { "models": { "big-pickle": { "name": "Big Pickle", "description": "A surprise.", "cost": { "input": 5, "output": 25 } } } } }));
        let (ids, a) = describe(&l, "OpenCode", false);
        assert!(ids.len() == 5 && !ids.contains(&"nvidia/translator".to_string()));
        // Free here, though its maker charges for it.
        assert_eq!((a["nvidia/z-ai/glm-5.3-flash"].price, a["nvidia/z-ai/glm-5.3-flash"].smart), (Some(5), Some(2)));
        assert_eq!((a["opencode/big-pickle"].name.as_str(), a["opencode/big-pickle"].note.as_str(), a["opencode/big-pickle"].price), ("Big Pickle", "A surprise", Some(2)));
        assert_eq!((a["someone/new-model"].name.as_str(), a["someone/new-model"].price), ("new-model", None));
        assert_eq!((a["ollama/bonsai-2:9b"].price, a["opencode/other-free"].price), (Some(5), Some(5)));
    }
    #[test]
    fn plain_words_look_like_names() {
        assert_eq!((one("opus").name.as_str(), one("default").note.as_str()), ("Opus", "Whatever Agent is set to use"));
        assert_eq!(one("").name, "");
    }
}
