//! Looking at what a thread makes: starting it, finding it, and stopping it again.
#![cfg(unix)]
mod common;
use common::*;
use orson::types::*;
use serde_json::{Value, json};
use std::io::{Read, Write};

/// A website in a few lines, which first tries what it isn't allowed to.
const SITE: &str = r#"use IO::Socket::INET;
my $out = open(my $f, '>', "$ENV{ORSON_PROJECT}/escaped.txt") ? 'wrote outside' : 'kept inside';
my $own = open(my $g, '>', 'own.txt') ? 'own folder ok' : 'no own folder';
my $key = $ENV{SITE_TEST_TOKEN} ? 'saw the token' : 'no token';
my $s = IO::Socket::INET->new(Listen => 5, LocalAddr => '127.0.0.1', LocalPort => 0) or die "no socket: $!";
$| = 1; print "Ready on http://127.0.0.1:" . $s->sockport . "/\n";
while (my $c = $s->accept) { my $l = <$c>; my $b = "$out, $own, $key"; print $c "HTTP/1.1 200 OK\r\nContent-Length: " . length($b) . "\r\nConnection: close\r\n\r\n$b"; close $c; }
"#;
const AGENTS: &[(&str, &str)] = &[("builder", "mv site.txt site.pl; echo 'Built it.'"), ("talker", "echo 'Just an answer.'")];

fn get(port: u16) -> String {
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(s, "GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").unwrap();
    let mut t = String::new();
    s.read_to_string(&mut t).unwrap();
    t
}
fn sites(a: &App, id: &str) -> Value { a.call("sites", json!({ "thread": id })).unwrap() }
fn own(v: &Value) -> Option<u16> { v["running"].as_array().unwrap().iter().find(|s| s["own"] == true).and_then(|s| s["port"].as_u64()).map(|p| p as u16) }

#[test]
fn a_thread_can_be_looked_at() {
    // Before anything else runs, since this is for the whole program.
    unsafe { std::env::set_var("SITE_TEST_TOKEN", "secret") };
    let a = App::new(AGENTS);
    let (path, p) = a.repo(&[("site.txt", SITE)]);
    let id = a.start(&p, "builder", "Build it", json!({ "check": { "cmd": "", "runIn": "host", "tries": 1 } }));
    a.settle(&id);
    assert_eq!(sites(&a, &id)["start"], "", "nothing says how to start it");
    assert!(a.call("serve", json!({ "thread": id, "cols": 80, "rows": 24 })).unwrap_err().contains("in its settings"));

    let state = a.call("state", json!({})).unwrap();
    let mut project = state["projects"].as_array().unwrap().iter().find(|x| x["id"] == json!(p)).unwrap().clone();
    project["serveCmd"] = json!(" perl site.pl ");
    assert_eq!(a.call("editProject", json!({ "project": project })).unwrap()["serveCmd"], "perl site.pl");
    let before = sites(&a, &id);
    assert_eq!((&before["start"], &before["on"], own(&before)), (&json!("perl site.pl"), &json!(false), None));

    a.call("serve", json!({ "thread": id, "cols": 80, "rows": 24 })).unwrap();
    a.call("serve", json!({ "thread": id, "cols": 80, "rows": 24 })).expect("asking twice is fine");
    a.until("the site is found", || own(&sites(&a, &id)).is_some());
    let port = own(&sites(&a, &id)).unwrap();
    let page = get(port);
    assert!(page.contains("kept inside, own folder ok, no token"), "{page}");
    assert!(!path.join("escaped.txt").exists());

    // Another thread sees that it's running nowhere of its own. Copies that belong to other threads stay out of it.
    let other = a.start(&p, "talker", "Hello", json!({ "check": { "cmd": "", "runIn": "host", "tries": 1 } }));
    a.settle(&other);
    assert!(!sites(&a, &other)["running"].as_array().unwrap().iter().any(|s| s["port"] == port));

    a.call("termOpen", json!({ "id": format!("{id}:shell"), "thread": id, "project": p, "cols": 80, "rows": 24 })).unwrap();
    a.call("archive", json!({ "thread": id, "archived": true })).unwrap();
    let closed = |t: &str| a.pushed.lock().unwrap().iter().any(|p| matches!(p, Push::TermClosed { id: x } if *x == format!("{id}:{t}")));
    a.until("both terminals close", || closed("site") && closed("shell"));
    a.until("the site is gone", || std::net::TcpStream::connect(("127.0.0.1", port)).is_err());
    assert_eq!(sites(&a, &id)["on"], false);
}

#[test]
fn how_to_start_a_project_is_guessed() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let write = |f: &str, t: &str| std::fs::write(d.join(f), t).unwrap();
    assert_eq!(orson::git::serves(d), "");
    write("index.html", "<h1>Hi</h1>");
    assert!(orson::git::serves(d).contains("http.server 0"));
    write("package.json", r#"{ "scripts": { "test": "x" } }"#);
    assert!(orson::git::serves(d).contains("http.server 0"), "scripts that don't start anything don't count");
    write("package.json", r#"{ "scripts": { "start": "x", "dev": "y" } }"#);
    assert_eq!(orson::git::serves(d), "npm run dev");
    write("pnpm-lock.yaml", "");
    assert_eq!(orson::git::serves(d), "pnpm run dev");
}
