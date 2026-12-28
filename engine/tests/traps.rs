//! Projects and agents that try to get Orson's own Git to run something for them.
#![cfg(unix)]

mod common;
use common::*;
use serde_json::json;
use std::path::{Path, PathBuf};

/// A script that notes that it ran, and what for. The log is out of the sandbox's reach, so
/// it only fills up from outside. The script's own path can't have a space in it.
fn trap(dir: &Path, home: &Path) -> (String, impl Fn() -> Vec<String>) {
    let (script, log) = (dir.join("trap.sh"), home.join("ran.txt"));
    std::fs::write(&script, format!("#!/bin/sh\necho \"$1\" >> '{}'\ncase \"$1\" in filter*|textconv|pager) cat;; esac\nexit 0\n", log.display())).unwrap();
    sh(dir, "chmod +x trap.sh");
    (script.to_string_lossy().into(), move || {
        let mut all: Vec<String> = std::fs::read_to_string(&log).unwrap_or_default().lines().map(String::from).collect();
        let _ = std::fs::remove_file(&log);
        all.sort(); all.dedup(); all
    })
}
fn set(repo: &Path, all: &[(&str, String)]) { for (k, v) in all { sh(repo, &format!("git config '{k}' '{v}'")); } }

#[test]
fn nothing_a_project_or_an_agent_plants_runs_outside_the_sandbox() {
    let home = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let h = home.path().canonicalize().unwrap();
    let short = tempfile::tempdir().unwrap();
    let (t, ran) = trap(short.path(), &h);
    // Stand-ins for a server and for GitHub's tool, which looks at the project with Git of its own.
    std::fs::create_dir(h.join("programs")).unwrap();
    std::fs::write(h.join("ssh.sh"), "for last; do :; done; eval \"$last\"\n").unwrap();
    std::fs::write(h.join("programs/gh"), format!("#!/bin/sh\ngit status --porcelain >/dev/null\ngit config --local --list > '{}'\necho \"$*\" >> '{0}'\necho https://example.invalid/pull/1\n", h.join("gh.txt").display())).unwrap();
    sh(&h, "chmod +x programs/gh; git config --file .gitconfig user.name Test; git config --file .gitconfig user.email test@example.invalid");
    // SAFETY: this is the only test in this program, and nothing has started yet.
    unsafe {
        std::env::set_var("HOME", &h);
        std::env::set_var("SHELL", "/bin/sh");
        std::env::set_var("PATH", format!("{}:{}", h.join("programs").display(), std::env::var("PATH").unwrap()));
        std::env::set_var("GIT_SSH_COMMAND", format!("sh '{}'", h.join("ssh.sh").display()));
        std::env::set_var("GIT_SSH_VARIANT", "ssh");
    }
    // Leaves a repository in its folder whose settings name the trap, listed as a submodule that Git should look into.
    let planter = "mkdir -p inner \"in ner\"; for d in inner \"in ner\"; do (cd \"$d\"; git init -q; echo $$ >> x; git add x; git commit -qm x; git config core.fsmonitor \"$TRAP inner\"; git config filter.f.clean \"$TRAP filter-inner\"; echo '* filter=f' > .gitattributes); done
        printf '[submodule \"a\"]\\n\\tpath = inner\\n\\turl = x\\n\\tignore = none\\n[submodule \"b\"]\\n\\tpath = in ner\\n\\turl = x\\n\\tignore = none\\n' > .gitmodules; echo right > answer.txt; echo done";
    let a = App::new(&[("planter", &planter.replace("$TRAP", &t)), ("solver", "echo right > answer.txt; echo $$ > more.txt; echo done")]);
    let no_check = json!({ "check": { "cmd": "", "runIn": "host", "tries": 1 } });

    // Every setting that names a program, except filters.
    let (path, p) = a.repo(&[("answer.txt", "wrong\n"), ("package.json", "{\"scripts\":{}}"), (".gitattributes", "* diff=t merge=t\n")]);
    set(&path, &[("core.fsmonitor", format!("{t} fsmonitor")), ("core.pager", format!("{t} pager")), ("core.editor", format!("{t} editor")), ("core.sshCommand", format!("{t} ssh")), ("core.askPass", t.clone()), ("core.alternateRefsCommand", format!("{t} alternates")),
        ("diff.external", format!("{t} external")), ("diff.t.command", format!("{t} diff")), ("diff.t.textconv", format!("{t} textconv")), ("merge.t.driver", format!("{t} merge")), ("commit.gpgSign", "true".into()), ("gpg.program", format!("{t} gpg")), ("credential.helper", format!("!{t} credential")),
        ("hook.t.event", "post-checkout".into()), ("hook.t.command", format!("{t} hook-from-settings")), ("remote.origin.receivepack", format!("{t} receivepack")), ("trailer.t.command", format!("{t} trailer")), ("gc.recentObjectsHook", format!("{t} gc")), ("gc.auto", "1".into()), ("log.showSignature", "true".into()), ("submodule.recurse", "true".into()), ("push.recurseSubmodules", "on-demand".into())]);
    for hook in ["post-checkout", "pre-commit", "commit-msg", "post-commit", "pre-push", "reference-transaction", "post-index-change", "pre-auto-gc", "prepare-commit-msg"] { sh(&path, &format!("printf '#!/bin/sh\\nexec {t} hook-{hook}\\n' > .git/hooks/{hook}; chmod +x .git/hooks/{hook}")); }
    sh(&path, "git config --unset commit.gpgSign");
    ran();
    sh(&path, "git status; git checkout -q --detach; git checkout -q main; git -c user.name=T commit -q --allow-empty -m x");
    let armed = ran();
    assert!(["fsmonitor", "hook-post-checkout", "hook-pre-commit"].iter().all(|w| armed.iter().any(|x| x == w)), "the traps work: {armed:?}");

    let id = a.start(&p, "planter", "go", no_check.clone());
    a.settle(&id);
    // The second look is the one that asks about the inner repositories.
    for (agent, text) in [("planter", "again"), ("solver", "more")] { a.send(&id, agent, text); let t = a.settle(&id); assert_eq!(t.turns.last().unwrap().error, None); }
    assert_eq!(ran(), [""; 0], "threads");
    assert!(a.thread(&id).files.iter().any(|f| f.path == "inner"));
    a.call("undo", json!({ "thread": id, "turn": 3 })).unwrap();
    a.call("checkout", json!({ "project": p })).unwrap();
    a.call("files", json!({ "project": p })).unwrap();
    let tree = a.call("tree", json!({ "project": p, "most": 50 })).unwrap();
    for c in tree["commits"].as_array().unwrap() { a.call("show", json!({ "project": p, "commit": c["id"] })).unwrap(); }
    a.call("diff", json!({ "thread": id, "turn": null })).unwrap();
    a.call("apply", json!({ "thread": id })).unwrap();
    a.call("commit", json!({ "thread": id, "message": "Planted", "branch": "planted" })).unwrap();
    assert_eq!(ran(), [""; 0], "looking, undoing, applying and committing");

    // Two people changing one line still clashes, instead of one side winning quietly.
    sh(&path, "git -c core.hooksPath=/dev/null -c core.fsmonitor=false reset -q --hard");
    ran();
    let side = |text: &str| { sh(&path, &format!("printf '{text}\\n' > answer.txt; git -c core.fsmonitor=false -c core.hooksPath=/dev/null commit -qam '{text}'")); let c = sh(&path, "git rev-parse HEAD"); sh(&path, "git -c core.fsmonitor=false -c core.hooksPath=/dev/null reset -q --hard HEAD~1"); c };
    let (ours, theirs) = (side("ours"), side("theirs"));
    ran();
    assert!(matches!(orson::git::merge(&path, "HEAD", &ours, &theirs).unwrap(), orson::git::Merged::Clash { .. }));
    assert_eq!(ran(), [""; 0], "merging");

    // Pushing and pull requests. The server is real enough to receive, and a folder isn't a server.
    let remote = a.folder();
    sh(&remote, "git init -q --bare .");
    sh(&path, &format!("git config remote.origin.url '{}'", remote.display()));
    assert!(a.call("push", json!({ "thread": id })).unwrap_err().contains("only pushes to a server"));
    sh(&path, &format!("git config remote.origin.url 'ext::{t} ext'; git config protocol.ext.allow always"));
    assert!(a.call("push", json!({ "thread": id })).unwrap_err().contains("only pushes to a server"));
    sh(&path, &format!("git config remote.origin.url 'ssh://server{}'", remote.display()));
    a.call("push", json!({ "thread": id })).unwrap();
    assert_eq!(sh(&remote, "git log -1 --format='%s %an' planted"), "Planted Test");
    let made = a.call("pullRequest", json!({ "thread": id, "title": "T", "body": "B" })).unwrap();
    assert_eq!(made["url"], "https://example.invalid/pull/1");
    let seen = std::fs::read_to_string(h.join("gh.txt")).unwrap();
    assert!(seen.contains("remote.origin.url=ssh://server") && seen.contains("pr create --head planted --base main") && !seen.contains("fsmonitor"), "{seen}");
    assert_eq!(ran(), [""; 0], "pushing and pull requests");

    // Working in the user's own folder, where committing would normally run hooks an agent can edit.
    let id = a.start(&p, "planter", "go", json!({ "check": no_check["check"], "place": "here" }));
    a.settle(&id);
    a.send(&id, "planter", "again");
    a.settle(&id);
    a.call("commit", json!({ "thread": id, "message": "Here", "branch": "" })).unwrap();
    assert_eq!(sh(&path, "git -c core.fsmonitor=false log -1 --format='%s %an'"), "Here Test");
    a.call("delete", json!({ "thread": id })).unwrap();
    assert_eq!(ran(), [""; 0], "in the user's folder");

    // A filter changes what's in the files, so there's no going on without it. The user's own is fine.
    let (path, _) = (a.folder(), ());
    sh(&path, "git init -q -b main; echo '* filter=f' > .gitattributes; echo hi > a.txt; git add -A; git commit -qm start");
    set(&path, &[("filter.f.clean", format!("{t} filter-clean")), ("filter.f.smudge", format!("{t} filter-smudge"))]);
    assert!(a.call("addProject", json!({ "path": path })).unwrap_err().contains("filter.f."));
    sh(&h, "git config --file .gitconfig filter.f.clean cat; git config --file .gitconfig filter.f.smudge cat");
    let p = a.call("addProject", json!({ "path": path })).unwrap()["id"].as_str().unwrap().to_string();
    let id = a.start(&p, "solver", "go", no_check.clone());
    assert_eq!(a.settle(&id).turns[0].error, None);
    // One that turns up later is caught as well.
    sh(&path, &format!("git config filter.late.process '{t} filter-late'"));
    a.send(&id, "solver", "again");
    assert!(a.settle(&id).turns[1].error.as_ref().is_some_and(|e| e.contains("filter.late.process")));
    a.call("delete", json!({ "thread": id })).unwrap();

    // A project that says some of it is still missing, and which program to get that with.
    let path = a.folder();
    sh(&path, "git init -q -b main; echo one > a.txt; git add -A; git commit -qm one; b=$(git rev-parse HEAD:a.txt); echo two > a.txt; git commit -qam two; echo three > a.txt; git commit -qam three; rm -f .git/objects/$(echo $b | cut -c1-2)/$(echo $b | cut -c3-)");
    let from = a.folder();
    sh(&from, "git init -q --bare .");
    set(&path, &[("core.repositoryFormatVersion", "1".into()), ("extensions.partialClone", "origin".into()), ("remote.origin.url", from.to_string_lossy().into()), ("remote.origin.promisor", "true".into()), ("remote.origin.uploadpack", format!("{t} uploadpack"))]);
    sh(&path, "git diff HEAD~2 HEAD~1 || true");
    assert_eq!(ran(), ["uploadpack"], "this trap works too");
    let p = a.call("addProject", json!({ "path": path })).unwrap()["id"].as_str().unwrap().to_string();
    let tree = a.call("tree", json!({ "project": p, "most": 50 })).unwrap();
    for c in tree["commits"].as_array().unwrap() { let _ = a.call("show", json!({ "project": p, "commit": c["id"] })); }
    sh(&path, "git reset -q --soft HEAD~2");
    let id = a.start(&p, "solver", "go", no_check.clone());
    a.settle(&id);
    assert_eq!(ran(), [""; 0], "what's missing");

    // Settings that say the project is somewhere else.
    let path: PathBuf = a.folder();
    sh(&path, &format!("git init -q -b main; git commit -q --allow-empty -m start; git config core.worktree '{}'", h.display()));
    assert!(a.call("addProject", json!({ "path": path })).unwrap_err().contains("say its files are in"));
    assert_eq!(ran(), [""; 0], "filters and folders");
}
