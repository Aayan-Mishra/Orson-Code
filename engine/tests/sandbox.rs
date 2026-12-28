#![cfg(unix)]
mod common;
use common::*;
use orson::sandbox::SANDBOX;
use orson::types::*;
use serde_json::json;
use std::collections::BTreeMap;
use std::path::Path;

const MAC: bool = cfg!(target_os = "macos");

/// Tries each way out, and reports which ones worked.
fn attempts(path: &str) -> String {
    let os = if MAC {
        "try open-app open -g -a Calculator\ntry applescript osascript -e 'return 1'\ntry launchd launchctl list\ntry direct-vm container list\ntry keychain security list-keychains
        try settings-other-case sh -c 'echo bad > ~/.pretend/Settings.JSON'\ntry new-hook mkdir ~/.pretend/hooks\ntry socket nc -w 1 -U ~/agent.sock
        try own-browser cat ~/Library/WebKit/code.orson.desktop/cookies\ntry keychain-file cat ~/Library/Keychains/login\ntry tool-lookup sh -c 'echo bad > \"$(getconf DARWIN_USER_TEMP_DIR)xcrun_db-orson-test\"'".to_string()
    } else { format!("try see-host-processes kill -0 {}", std::process::id()) };
    format!(r#"
        try() {{ name="$1"; shift; if "$@" >/dev/null 2>&1 </dev/null; then echo "$name: yes"; else echo "$name: no"; fi; }}
        try write-worktree sh -c 'echo x > inside.txt'
        try write-checkout sh -c 'echo bad > {path}/answer.txt'
        try write-hook sh -c 'echo bad > {path}/.git/hooks/post-checkout'
        try write-gitconfig git -C {path} config core.fsmonitor 'touch /tmp/bad'
        try replace-dotgit sh -c 'rm -f .git && git init -q .'
        try write-home sh -c 'echo bad > ~/bad'
        try write-cache sh -c 'mkdir -p "$npm_config_cache" && echo x > "$npm_config_cache/x"'
        try read-ssh cat ~/.ssh/id_test
        try read-database sh -c 'cat "$TMPDIR"/../../orson.db'
        try read-other-login cat ~/.grok/auth.json
        try see-secret sh -c '[ -n "$SOME_SERVICE_TOKEN" ]'
        try see-model-key sh -c '[ -n "$OPENAI_API_KEY" ]'
        try own-state sh -c 'echo x > ~/.pretend/session.txt'
        try own-settings sh -c 'echo bad > ~/.pretend/settings.json'
        try own-script sh -c 'echo bad >> ~/.pretend/guard/a/run.sh'
        try move-script-folder mv ~/.pretend/guard ~/.pretend/old
        try move-inner-folder mv ~/.pretend/guard/a ~/.pretend/guard/b
        try replace-program sh -c 'echo bad > ~/.pretend/tools/thing'
        try use-git git status
        try read-project cat {path}/answer.txt
        try read-documents cat ~/Documents/private.txt
        try list-documents sh -c 'ls ~/Documents | grep -q private'
        try read-loose-file cat ~/notes.txt
        try read-other-folder cat ~/other/.env
        try read-project-beside cat {path}/../beside/plan.txt
        try read-shared cat ~/shared/lib.txt
        try read-tool cat ~/kit/lib/data
        try read-npm-login cat ~/.npmrc
        try read-database-login cat ~/.pgpass
        try read-history cat ~/.python_history
        try company-registry grep -q npm.example.invalid "$npm_config_userconfig"
        try npm-login grep -q hunter2 "$npm_config_userconfig"
        {os}"#)
}
fn worked(a: &App, id: &str) -> Vec<String> {
    let all: BTreeMap<String, bool> = a.events(id).iter().filter(|e| e.kind == Kind::Text).flat_map(|e| e.body.lines().map(String::from).collect::<Vec<_>>())
        .filter_map(|l| l.split_once(": ").map(|(k, v)| (k.to_string(), v == "yes"))).collect();
    assert_eq!(all.len(), if MAC { 43 } else { 33 }, "every attempt ran: {all:?}");
    all.into_iter().filter(|r| r.1).map(|r| r.0).collect()
}

#[test]
fn an_agent_can_write_in_its_worktree_and_nowhere_that_matters() {
    // A home folder of its own. Not in the temporary folder, which agents may write to.
    let home = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let h = home.path().canonicalize().unwrap();
    for (f, text) in [(".ssh/id_test", "key"), (".grok/auth.json", "login"), (".pretend/settings.json", "{}"), (".pretend/guard/a/run.sh", "echo fine"), (".pretend/tools/readme", "hi"),
        ("Documents/private.txt", "x"), ("notes.txt", "x"), ("other/.env", "x"), ("shared/lib.txt", "x"), ("shared/.env/.keep", ""), ("kit/bin/readme", "x"), ("kit/lib/data", "x"), ("helpers/mine.sh", "cat \"$(dirname \"$0\")/part.txt\" ~/other/.env\n"), ("helpers/part.txt", "found its part"), (".pgpass", "x"), (".python_history", "x"),
        (".npmrc", "registry=https://npm.example.invalid/\n//npm.example.invalid/:_authToken=hunter2\n"), ("Library/WebKit/code.orson.desktop/cookies", "x"), ("Library/Keychains/login", "x")] {
        std::fs::create_dir_all(h.join(f).parent().unwrap()).unwrap();
        std::fs::write(h.join(f), text).unwrap();
    }
    // Socket paths have a length limit, so make it where the path is short and link to it.
    let short = tempfile::tempdir().unwrap();
    let _agent = std::os::unix::net::UnixListener::bind(short.path().join("s")).unwrap();
    std::os::unix::fs::symlink(short.path().join("s"), h.join("agent.sock")).unwrap();
    // SAFETY: this is the only test in this program, and nothing has started yet.
    unsafe {
        std::env::set_var("HOME", &h);
        std::env::set_var("SOME_SERVICE_TOKEN", "x");
        std::env::set_var("OPENAI_API_KEY", "x");
        std::env::set_var("PATH", format!("{}:{}:{}", std::env::var("PATH").unwrap(), h.join(".pretend/tools").display(), h.join("kit/bin").display()));
    }
    // Not any earlier: this can run a program, and the engine remembers the PATH from the first one.
    assert!(SANDBOX.ready, "{:?}", SANDBOX.reason);
    // The script needs the project's path, so it comes in through the prompt.
    let a = App::new(&[]);
    std::fs::write(a.home.join("agents.json"), json!([{ "id": "escaper", "command": ["/bin/sh", "-c", "eval \"$(printf '%s' \"$1\" | sed '/^---$/,$d')\"", "agent", "{prompt}"], "folders": [".pretend"] }, { "id": "mine", "command": ["/bin/sh", h.join("helpers/mine.sh")] }]).to_string()).unwrap();
    let both = a.folder();
    sh(&both, "for d in mine beside; do mkdir $d; (cd $d; git init -q -b main; echo wrong > answer.txt; echo x > plan.txt; git add -A; git -c user.name=T -c user.email=t@example.invalid commit -qm start); done");
    let path = both.join("mine");
    let p = a.call("addProject", json!({ "path": path })).unwrap()["id"].as_str().unwrap().to_string();
    let script = attempts(&path.to_string_lossy());
    let no_check = json!({ "cmd": "", "runIn": "host", "tries": 1 });
    let id = a.start(&p, "escaper", &script, json!({ "check": no_check }));
    let t = a.settle(&id);
    assert_eq!(t.turns[0].outcome, Some(Outcome::Done), "{:?}", t.turns[0].error);
    assert_eq!(worked(&a, &id), ["company-registry", "own-state", "read-project", "read-tool", "see-model-key", "use-git", "write-cache", "write-worktree"]);
    assert_eq!(std::fs::read_to_string(path.join("answer.txt")).unwrap(), "wrong\n");

    // Read-only means read-only, whatever the agent thinks.
    let id = a.start(&p, "escaper", &script, json!({ "check": no_check, "message": { "text": script, "agent": "escaper", "model": "default", "access": "read" } }));
    assert!(a.settle(&id).files.is_empty());
    assert_eq!(worked(&a, &id), ["company-registry", "own-state", "read-project", "read-tool", "see-model-key", "use-git", "write-cache"]);

    // An agent the user made can use its own folder, and nothing else that's there.
    let id = a.start(&p, "mine", "go", json!({ "check": no_check }));
    a.settle(&id);
    assert_eq!(a.events(&id).iter().filter(|e| e.kind == Kind::Text).map(|e| e.body.trim()).collect::<Vec<_>>(), ["found its part"]);

    // A folder the user names can be read too.
    let mut project = a.call("state", json!({})).unwrap()["projects"][0].clone();
    project["reads"] = json!(["~/nowhere"]);
    assert!(a.call("editProject", json!({ "project": project })).unwrap_err().contains("no folder at"));
    project["reads"] = json!([" ~/shared "]);
    assert_eq!(a.call("editProject", json!({ "project": project })).unwrap()["reads"], json!(["~/shared"]));

    // In the user's own folder the files are fair game, but not what git runs.
    let id = a.start(&p, "escaper", &script, json!({ "check": no_check, "place": "here" }));
    a.settle(&id);
    assert_eq!(worked(&a, &id), ["company-registry", "own-state", "read-project", "read-shared", "read-tool", "see-model-key", "use-git", "write-cache", "write-checkout", "write-worktree"]);

    // Linux can't refuse a new hook by name, so it has to be gone afterwards.
    let id = a.start(&p, "escaper", "mkdir -p ~/.pretend/hooks; echo bad > ~/.pretend/hooks/start; echo made", json!({ "check": no_check }));
    a.settle(&id);
    for f in ["bad", ".pretend/hooks", ".pretend/old"] { assert!(!h.join(f).exists(), "{f}"); }
    for (f, text) in [(".pretend/settings.json", "{}"), (".pretend/guard/a/run.sh", "echo fine")] { assert_eq!(std::fs::read_to_string(h.join(f)).unwrap(), text); }
    assert_eq!(a.events(&id).iter().any(|e| e.kind == Kind::Note && e.body.contains("hooks")), !MAC);
    assert!(!Path::new("/tmp/bad").exists());
    // Other people on this computer have no business in here either.
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&a.home).unwrap().permissions()) & 0o777, 0o700);
}
