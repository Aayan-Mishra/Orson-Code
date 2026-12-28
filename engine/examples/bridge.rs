//! Lets the interface run in a browser while working on it, without the desktop app:
//!   ORSON_DATA=/some/folder cargo run --example bridge      and next to it: npm run dev
//! Only this computer can reach it, and web pages can't: they aren't allowed to send JSON here without asking.
use orson::{Call, Engine, types::Push};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

type News = Arc<(Mutex<Vec<Value>>, Condvar)>;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = orson::helper(&args) { std::process::exit(code); }
    orson::proc::load_shell_env();
    let news: News = Arc::default();
    let to = news.clone();
    let push = move |p: Push| { to.0.lock().unwrap().push(json!(p)); to.1.notify_all(); };
    let data = std::env::var("ORSON_DATA").expect("say where to keep things in ORSON_DATA");
    let engine = Engine::start(data.into(), std::env::current_exe().unwrap(), Arc::new(push)).unwrap();
    let server = TcpListener::bind("127.0.0.1:5198").unwrap();
    println!("ready");
    for stream in server.incoming().flatten() {
        let (engine, news) = (engine.clone(), news.clone());
        std::thread::spawn(move || serve(stream, &engine, &news));
    }
}

fn serve(mut s: TcpStream, engine: &Arc<Engine>, news: &News) -> Option<()> {
    let mut r = BufReader::new(s.try_clone().ok()?);
    let (mut first, mut length, mut is_json) = (String::new(), 0, false);
    r.read_line(&mut first).ok()?;
    loop {
        let mut l = String::new();
        r.read_line(&mut l).ok()?;
        let l = l.trim().to_lowercase();
        if l.is_empty() { break; }
        if let Some(n) = l.strip_prefix("content-length:") { length = n.trim().parse().ok()?; }
        is_json |= l.starts_with("content-type: application/json");
    }
    let path = first.split(' ').nth(1)?;
    let (status, body) = if let Some(after) = path.strip_prefix("/bridge/events?after=") {
        let list = news.0.lock().unwrap();
        let from = after.parse().unwrap_or(list.len());
        let (list, _) = news.1.wait_timeout_while(list, Duration::from_secs(if after == "now" { 0 } else { 20 }), |l| l.len() <= from).unwrap();
        (200, json!({ "next": list.len(), "pushes": list.get(from..).unwrap_or_default() }))
    } else if first.starts_with("POST /bridge/call ") && is_json {
        let mut body = vec![0; length];
        r.read_exact(&mut body).ok()?;
        match serde_json::from_slice::<Call>(&body).map_err(|e| e.to_string()).and_then(|c| engine.call(c)) { Ok(v) => (200, v), Err(e) => (400, json!({ "error": e })) }
    } else { (404, json!({ "error": "There's nothing here" })) };
    let body = body.to_string();
    write!(s, "HTTP/1.1 {status} -\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).ok()
}
