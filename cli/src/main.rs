//! `orson`: the same engine as the app, for people who live in a terminal.

mod base;
mod chat;
mod host;
mod menu;
mod once;
mod text;
mod tty;

use base::Wishes;
use orson::types::Access;

const HELP: &str = "\
Orson Code, every coding agent in one place

  orson                      Start a conversation in this folder
  orson \"fix the login bug\"  Start with a message
  orson -c                   Go on with the last thread
  orson -t 7f2c              Go on with that thread
  orson -p \"why ...?\"        Answer, then exit. Also reads what's piped in

  orson agents               Which agents are ready
  orson setup <agent>        Install, sign in or update one
  orson threads              This project's threads
  orson diff [thread]        What a thread changed
  orson apply [thread]       Put its changes in your folder
  orson undo [thread]        Take back what its last message changed
  orson stop [thread]        Stop it

  -a, --agent <name[/model]>  Who works on it. Give several for a team
      --look                  Agents only read and answer
      --full                  Agents can do anything you can, without a sandbox
      --here                  Work in this folder instead of a copy
      --no-test               Don't run the project's tests
  -h, --help
  -V, --version

Without a thread, commands use the latest one here. Threads are the same in the app.";
const COMMANDS: &[&str] = &["agents", "setup", "threads", "diff", "apply", "undo", "stop", "help", "version"];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "host") { std::process::exit(host::run()); }
    if let Some(code) = orson::helper(&args) { std::process::exit(code); }
    tty::colors();
    let code = go(args).unwrap_or_else(|e| { eprintln!("{}{e}", if tty::plain() { "" } else { "\x1b[31m✗\x1b[0m " }); 1 });
    std::process::exit(code);
}

fn go(args: Vec<String>) -> host::Res<i32> {
    let (mut w, mut words, mut print, mut resume, mut yes) = (Wishes::default(), vec![], false, None, false);
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        let (name, mut given) = match a.split_once('=') { Some((n, v)) if n.starts_with("--") => (n.to_string(), Some(v.to_string())), _ => (a.clone(), None) };
        let mut value = |what: &str| given.take().or_else(|| it.next()).ok_or(format!("{name} needs {what}"));
        match name.as_str() {
            "-h" | "--help" => { println!("{HELP}"); return Ok(0); }
            "-V" | "--version" => { println!("{}", orson::link::VERSION); return Ok(0); }
            "-p" | "--print" => print = true,
            "-c" | "--continue" => resume = Some(None),
            "-t" | "--thread" => resume = Some(Some(value("a thread, like 7f2c")?)),
            "-a" | "--agent" => w.who.extend(value("a name, like claude or codex")?.split(',').map(String::from)),
            "--look" => w.access = Some(Access::Read),
            "--full" => w.access = Some(Access::Full),
            "--here" => w.here = true,
            "--no-test" => w.untested = true,
            "-y" | "--yes" => yes = true,
            "--" => { words.extend(it.by_ref()); }
            n if n.starts_with('-') && n.len() > 1 => return Err(format!("orson has no option {n}. orson --help lists them.")),
            _ => words.push(a),
        }
    }
    if let Some(c) = words.first().filter(|_| !print && resume.is_none()).cloned() && words.len() <= 2 && COMMANDS.contains(&c.as_str()) {
        let of = words.get(1).map(String::as_str);
        return match c.as_str() { "help" => { println!("{HELP}"); Ok(0) } "version" => { println!("{}", orson::link::VERSION); Ok(0) } "agents" => once::agents(), "setup" => once::setup(of, yes), "threads" => once::threads(), "diff" => once::diff(of), "apply" => once::apply(of), "undo" => once::undo(of), _ => once::stop(of) };
    }
    // One short word is more likely a mistyped command than something to spend an agent on.
    if let [one] = &words[..] && !print && resume.is_none() && one.len() < 12 && one.chars().all(|c| c.is_ascii_lowercase()) {
        return Err(format!("orson has no command {one}. orson --help lists them, and orson -p {one} sends it as a message."));
    }
    let text = Some(words.join(" ")).filter(|t| !t.trim().is_empty());
    if print { return once::print(&w, text, resume); }
    if !tty::both() { return Err("A conversation needs a terminal. Use orson -p \"your question\" in scripts.".into()); }
    chat::run(&w, text, resume)
}
