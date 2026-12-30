//! Models running on this computer, with nothing for the user to configure.

use crate::{Hold, os};
use crate::types::{CatalogModel, LocalInfo, LocalModel, Ollama, Pull};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

/// Servers people already run. Orson uses whichever answer.
const COMPATIBLE: [(&str, &str, &str); 3] = [
    ("lmstudio", "LM Studio", "http://127.0.0.1:1234/v1"),
    ("llamacpp", "llama.cpp", "http://127.0.0.1:8080/v1"),
    ("jan", "Jan", "http://127.0.0.1:1337/v1"),
];
const CATALOG: [(&str, &str); 9] = [
    ("lfm3:1.7b", "Smallest and fastest. Simple edits only."),
    ("bonsai-2:9b", "A 9B model compressed to fit 8 GB machines."),
    ("qwen3.5:4b", "Compact all-rounder."),
    ("qwen3.5:9b", "A step up if you have 16 GB."),
    ("gpt-oss:20b", "OpenAI's open model. Good at using tools."),
    ("qwen3.8:27b", "Made for coding and long tasks."),
    ("muse-glimmer-1.5:30b", "Meta's coding model for 32 GB machines."),
    ("flint-1.1:40b-a2b", "Coding agent model. Quick for its size."),
    ("qwen4:35b-a3b", "Newest Qwen. Needs a lot of memory."),
];
/// What Orson says about a model it suggests.
pub fn note(id: &str) -> &'static str { CATALOG.iter().find(|c| id.ends_with(&format!("/{}", c.0)) || id == c.0).map_or("", |c| c.1) }
fn ollama_url() -> String { std::env::var("ORSON_OLLAMA_URL").unwrap_or_else(|_| "http://127.0.0.1:11434".into()) }

pub static MEMORY: LazyLock<u64> = LazyLock::new(os::memory);
/// Room for the conversation. Ollama's default is small enough that agents
/// silently forget the task, and its OpenAI-style API can't change it.
pub fn context_size() -> usize { match *MEMORY { m if m < 12_000_000_000 => 16_384, m if m < 26_000_000_000 => 32_768, _ => 65_536 } }
/// Weights and conversation have to share memory with everything else.
fn fits(bytes: u64) -> bool { bytes as f64 * 1.15 + 1.2e9 < *MEMORY as f64 * 0.7 }

fn agent(secs: Option<u64>) -> ureq::Agent {
    ureq::Agent::config_builder().timeout_connect(Some(Duration::from_secs(2))).timeout_global(secs.map(Duration::from_secs)).http_status_as_error(false).build().into()
}
pub fn get(url: &str, secs: u64) -> Option<Value> {
    let mut r = agent(Some(secs)).get(url).call().ok()?;
    if r.status().is_success() { r.body_mut().read_json().ok() } else { None }
}
/// Plain text, as long as there's no more of it than `most` bytes.
pub fn text(url: &str, secs: u64, most: u64) -> Option<String> {
    let mut r = agent(Some(secs)).get(url).call().ok()?;
    if r.status().is_success() { r.body_mut().with_config().limit(most).read_to_string().ok() } else { None }
}
/// Send JSON and read back a line at a time, for as long as it takes.
pub fn post_lines(url: &str, body: &Value, mut line: impl FnMut(&str) -> Result<(), String>) -> Result<(), String> {
    let mut r = agent(None).post(url).send_json(body).map_err(|e| format!("Couldn't reach the model server: {e}"))?;
    if !r.status().is_success() { return Err(format!("The model server answered {}: {}", r.status(), crate::proc::head(&r.body_mut().read_to_string().unwrap_or_default(), 500))); }
    for l in BufReader::new(r.into_body().into_reader()).lines() {
        let l = l.map_err(|e| format!("Lost the model server: {e}"))?;
        if !l.trim().is_empty() { line(&l)?; }
    }
    Ok(())
}

pub fn ollama_bin() -> Option<PathBuf> {
    crate::proc::which("ollama").or_else(|| ["/usr/local/bin/ollama", "/opt/homebrew/bin/ollama", "/Applications/Ollama.app/Contents/Resources/ollama"].map(PathBuf::from).into_iter().chain([os::home().join("AppData/Local/Programs/Ollama/ollama.exe")]).find(|p| p.is_file()))
}
static SERVED: Mutex<Option<Child>> = Mutex::new(None);
fn alive() -> bool { get(&format!("{}/api/version", ollama_url()), 2).is_some() }
/// Start Ollama if it's installed but not running, so nobody has to.
fn ensure_ollama() -> Ollama {
    if alive() { return Ollama::Running; }
    let Some(bin) = ollama_bin() else { return Ollama::Missing };
    if std::env::var_os("ORSON_OLLAMA_URL").is_some() { return Ollama::Stopped; }
    let mut served = SERVED.hold();
    if served.as_mut().is_none_or(|c| c.try_wait().is_ok_and(|s| s.is_some())) {
        *served = os::quiet(&mut Command::new(bin)).arg("serve").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok();
    }
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(250));
        if alive() { return Ollama::Running; }
    }
    Ollama::Stopped
}
pub fn shutdown() {
    let Some(mut c) = SERVED.hold().take() else { return };
    // Ask first. Killed outright, it would leave the loaded model in memory.
    os::stop(&mut c);
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Endpoint { pub ollama: bool, pub base: String, pub model: String }
pub fn endpoint(model: &str) -> Endpoint {
    let (server, name) = model.split_once('/').unwrap_or(("ollama", model));
    match COMPATIBLE.iter().find(|c| c.0 == server) {
        Some(c) => Endpoint { ollama: false, base: c.2.into(), model: name.into() },
        None => Endpoint { ollama: true, base: ollama_url(), model: if server == "ollama" { name } else { model }.into() },
    }
}

static PULLS: LazyLock<Mutex<HashMap<String, Pull>>> = LazyLock::new(Default::default);
static SIZES: LazyLock<Mutex<HashMap<String, u64>>> = LazyLock::new(Default::default);
fn download_size(tag: &str) -> u64 {
    if let Some(n) = SIZES.hold().get(tag) { return *n; }
    let (name, version) = tag.split_once(':').unwrap_or((tag, "latest"));
    let Some(m) = get(&format!("https://registry.ollama.ai/v2/library/{name}/manifests/{version}"), 6) else { return 0 };
    let n = m["layers"].as_array().map_or(0, |l| l.iter().filter_map(|x| x["size"].as_u64()).sum());
    if n > 0 { SIZES.hold().insert(tag.into(), n); }
    n
}

pub fn probe() -> LocalInfo {
    std::thread::scope(|s| {
        let others: Vec<_> = COMPATIBLE.iter().map(|(id, name, base)| s.spawn(move || {
            let list = get(&format!("{base}/models"), 2).and_then(|v| v["data"].as_array().cloned()).unwrap_or_default();
            list.iter().filter_map(|m| m["id"].as_str()).filter(|m| !m.to_lowercase().contains("embed")).map(|m| LocalModel { id: format!("{id}/{m}"), server: name.to_string(), bytes: 0, fits: true }).collect::<Vec<_>>()
        })).collect();
        let ollama = ensure_ollama();
        let mut models = vec![];
        if ollama == Ollama::Running {
            let tags = get(&format!("{}/api/tags", ollama_url()), 5).and_then(|v| v["models"].as_array().cloned()).unwrap_or_default();
            let checks: Vec<_> = tags.into_iter().filter(|t| t["remote_host"].is_null()).map(|t| s.spawn(move || {
                let name = t["name"].as_str()?.to_string();
                let show: Value = agent(Some(6)).post(format!("{}/api/show", ollama_url())).send_json(json!({ "model": name })).ok()?.body_mut().read_json().ok()?;
                let bytes = t["size"].as_u64().unwrap_or(0);
                show["capabilities"].as_array()?.iter().any(|c| c == "tools").then(|| LocalModel { id: format!("ollama/{name}"), server: "Ollama".into(), bytes, fits: fits(bytes) })
            })).collect();
            models.extend(checks.into_iter().filter_map(|h| h.join().ok().flatten()));
        }
        models.extend(others.into_iter().flat_map(|h| h.join().unwrap_or_default()));
        let catalog = if ollama == Ollama::Running {
            let wanted: Vec<_> = CATALOG.iter().filter(|c| !models.iter().any(|m| m.id == format!("ollama/{}", c.0))).map(|(tag, note)| s.spawn(move || {
                let bytes = download_size(tag);
                CatalogModel { tag: tag.to_string(), note: note.to_string(), bytes, fits: bytes > 0 && fits(bytes), pull: PULLS.hold().get(*tag).cloned() }
            })).collect();
            wanted.into_iter().filter_map(|h| h.join().ok()).collect()
        } else { vec![] };
        LocalInfo { ollama, memory: *MEMORY, models, catalog }
    })
}

/// Download a model. Only runs when the user clicks for it.
pub fn pull(tag: &str, progress: impl Fn() + Send + 'static) -> Result<(), String> {
    if !CATALOG.iter().any(|c| c.0 == tag) { return Err("That model isn't in Orson's list".into()); }
    {
        let mut pulls = PULLS.hold();
        if pulls.get(tag).is_some_and(|p| p.error.is_none()) { return Ok(()); }
        pulls.insert(tag.into(), Pull { done: 0, total: download_size(tag), error: None });
    }
    progress();
    let tag = tag.to_string();
    std::thread::spawn(move || {
        let mut layers: HashMap<String, u64> = HashMap::new();
        let mut last = std::time::Instant::now();
        let r = post_lines(&format!("{}/api/pull", ollama_url()), &json!({ "model": tag }), |l| {
            let m: Value = serde_json::from_str(l).map_err(|e| e.to_string())?;
            if let Some(e) = m["error"].as_str() { return Err(e.into()); }
            if let (Some(d), Some(n)) = (m["digest"].as_str(), m["completed"].as_u64()) { layers.insert(d.into(), n); }
            if let Some(p) = PULLS.hold().get_mut(&tag) { p.done = layers.values().sum(); }
            if last.elapsed() > Duration::from_millis(500) { last = std::time::Instant::now(); progress(); }
            Ok(())
        });
        match r {
            Ok(()) => { PULLS.hold().remove(&tag); }
            Err(e) => if let Some(p) = PULLS.hold().get_mut(&tag) { p.error = Some(e); },
        }
        progress();
    });
    Ok(())
}
