//! Try the engine with real agents, without the app:
//!   cargo run --example ask -- agents
//!   cargo run --example ask -- <project> <agent> <model> <check command or -> <message> [<another message>...]
//! ORSON_DATA picks the data folder. The default is a temporary one. ORSON_ACCESS can be read, write or full.
//! ORSON_TEAM adds agents that work on it together with the first, like opencode=big-pickle,local=bonsai-2:9b.

use orson::{Call, Engine, types::*};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

fn main() {
    orson::proc::load_shell_env();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let data = std::env::var("ORSON_DATA").map_or_else(|_| std::env::temp_dir().join(format!("orson-{}", std::process::id())), Into::into);
    let helper = std::env::current_exe().unwrap().parent().unwrap().join("../orson-helper");
    let start = Instant::now();
    let engine = Engine::start(data, helper, std::sync::Arc::new(move |p| match p {
        Push::Event { event: e } => println!("[{:6.1}s] {:?} {} {}\n    {}", start.elapsed().as_secs_f32(), e.kind, e.ok.map_or("", |o| if o { "ok" } else { "FAILED" }), e.title.unwrap_or_default(), orson::proc::head(&e.body, 900).replace('\n', "\n    ")),
        Push::Delta { .. } => {}
        _ => {}
    })).unwrap();
    let call = |m: &str, a: Value| engine.call(serde_json::from_value::<Call>(json!({ "method": m, "args": a })).unwrap());
    engine.refresh();
    let m = call("state", json!({})).unwrap()["machine"].clone();
    if args.first().is_none_or(|a| a == "agents") {
        for a in m["agents"].as_array().unwrap() { println!("{:12} {:14} ready={} {} {} fix={} models={}", a["id"], a["name"], a["ready"], a["version"], a["reason"], a["fix"], orson::proc::head(&a["models"].to_string(), 120)); }
        println!("vm {}\nsandbox {}\nlocal {}", m["vm"], m["sandbox"], m["local"]["models"]);
        println!("took {:.1}s", start.elapsed().as_secs_f32());
        return engine.shutdown();
    }
    let p = call("addProject", json!({ "path": args[0] })).unwrap();
    let team: Vec<Value> = std::env::var("ORSON_TEAM").iter().flat_map(|t| t.split(',')).filter_map(|m| m.split_once('=')).map(|(a, m)| json!({ "agent": a, "model": m })).collect();
    let msg = |t: &str| json!({ "team": team, "text": t, "agent": args[1], "model": args[2], "access": std::env::var("ORSON_ACCESS").unwrap_or("write".into()) });
    let check = if args[3] == "-" { "" } else { &args[3] };
    let t = call("newThread", json!({ "project": p["id"], "message": msg(&args[4]), "place": "worktree", "check": { "cmd": check, "runIn": "host", "tries": 2 } })).unwrap();
    for m in &args[5..] { call("send", json!({ "thread": t["id"], "message": msg(m) })).unwrap(); }
    while engine.busy() > 0 { std::thread::sleep(Duration::from_millis(100)); }
    let s = call("state", json!({})).unwrap();
    for x in s["threads"].as_array().unwrap().iter().find(|x| x["id"] == t["id"]).unwrap()["turns"].as_array().unwrap() {
        for (i, part) in x["parts"].as_array().unwrap().iter().enumerate() {
            let t = s["threads"].as_array().unwrap().iter().find(|t| t["id"] == part["id"]).unwrap();
            println!("part {} {} by {} needs={} {} turns={} files={}", i + 1, part["job"], t["agentName"], part["needs"], part["state"], t["turns"].as_array().unwrap().len(), t["files"]);
        }
        println!("turn {} {} passed={} attempts={} tokens={} cost={} files={} error={}", x["n"], x["outcome"], x["passed"], x["attempts"], x["tokens"], x["cost"], x["files"], x["error"]);
    }
    println!("{}", call("diff", json!({ "thread": t["id"], "turn": null })).unwrap().as_str().unwrap());
    engine.shutdown();
}
