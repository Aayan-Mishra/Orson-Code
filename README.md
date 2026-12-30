# Orson Code

Every coding agent in one place. Orson Code is a desktop app for working on your projects with the
coding agents you already have, alone or as a team.

- **Your agents, your accounts.** Claude Code, Codex, Antigravity, Grok Build, Muse Code, Devin, OpenCode, Hermes Agent, and any other program that takes a request and changes files. Pick the agent and the model for every message. Each model comes with a line on what it’s good at and scores out of 5 for price, intelligence and speed.
- **Or let Auto pick.** It looks at what you're asking for, who has done well at that in this project and who is signed in, and says why it chose. If that agent can't go on, another takes over. You can fix who gets what in Settings.
- **Local models without the setup.** One click downloads a model that fits your computer. Orson has its own agent for them.
- **Teams.** Give a job to several agents. The first one splits it up, they work at the same time, tell each other what they find, and you get one result.
- **Nothing touches your folder until you say so.** Every thread works in its own copy, inside a sandbox. On macOS and Linux that also keeps your passwords, documents and other projects out of sight.
- **Risky things run in a throwaway Linux VM.** Tests can run there after every change, and agents can use one whenever they like.
- **What one agent learns, the others know.** An agent can suggest a note about a project, like a step the tests need. You keep it or you don't, and every agent that works there from then on starts with what you kept.
- **Failures go back to the agent.** You hear about it when the tests pass, or when they still don't.
- **A cursor for every agent.** On a Mac, agents can work in your other apps too, several at the same time, each with a cursor of its own while your mouse stays yours. An island at the top of the screen says what they're thinking. It's off until you turn it on.
- **A browser next to every thread.** Start what the agent made, look at it at phone, tablet or desktop size, and follow links without leaving Orson. Only on a Mac so far; elsewhere links open in your own browser.
- **Six themes**, each in light and dark.
- **The project's Git tree.** Every branch, merge and tag as lines you can follow, next to a thread or on a page of its own. Click a commit to see what it changed.
- **A command for the terminal.** `orson` does the same without a window, with the same threads.

## In the terminal

The installer adds `orson`. Run it in any project:

| Command | What it does |
|---|---|
| `orson` | Starts a conversation. `/` lists the commands, `@` mentions a file, esc stops the agent |
| `orson "fix the login bug"` | Starts it with a message |
| `orson -c` | Goes on with the last thread |
| `orson -p "why does this fail?"` | Prints the answer and exits, for scripts. It also reads what's piped in |
| `orson agents`, `orson setup claude` | Shows which agents are ready, and installs or signs in to one |
| `orson threads`, `orson diff`, `orson apply`, `orson undo`, `orson stop` | Work on threads by the short name `orson threads` shows |

`-a claude/opus` picks the agent and the model, `-a claude/opus-5.5` a certain version, and `-a claude,codex` makes a team. `--look` only lets agents read. `orson --help` has the rest.

It works with the app open or closed. Agents go on when you leave, and a thread from one shows up in the other.

## What agents can and can't do

Unless you give one full access, an agent runs in a sandbox:

- **It can change** its own copy of the project, temporary files and its own history. Not your folder, your Git settings, or its own settings, hooks and scripts.
- **It can't read** saved passwords and keys, browser data, shell history, other agents' logins, or anything visible in your home folder apart from the project and your programs. If a project needs another folder, add it under **Privacy** in the project's settings.
- **On Windows it can read** all your files, passwords included. It still can't change anything but its own copy and the copies of other threads.
- **It can use the internet**, so it can send out what it can read. That includes the project itself, and any passwords in it.

A project can come from anyone, so Orson doesn't run programs that a project's own Git settings ask for:

- **Hooks don't run** when Orson commits or pushes. Your tests still do.
- **Filters** only work from your own Git settings, not the project's. Orson says so if a project needs one.
- **Pushing** only goes to servers, not to other folders.

### What they remember

Each project has its own notes, under **Memory** in the sidebar or `/memory` in the terminal.

- **Only you decide what's kept.** No other agent hears a suggestion until you keep it. If the agent had been on a website or in your messages before, Orson says so, because anyone could have left it that idea.
- **They're in a plain file** in the `memory` folder next to your threads. Change it in any editor. Agents can't write to it from the sandbox.
- **They stay in their project.** They do go to every agent you use there, and so to its maker. Orson turns away what looks like a password or a key, but it can't recognize all of them.

### When they use your apps

Only on a Mac so far, and only once you've turned on **Let agents use your apps** in Settings. macOS then asks you to allow Orson Hands, a small helper inside the app and the only part that gets this permission.

- **Orson asks** the first time an agent wants to use an app in a thread. After that the agent sees what's in that app's window, and clicks and types there.
- **You go first.** Click in the app yourself and the agent lets go. Press esc twice and they all stop.
- **Always closed:** password fields, password managers, System Settings and Orson itself. Terminals, Finder and code editors are too, unless the agent has full access.
- **Sending, buying, posting, deleting and signing in** ask you every time. Orson goes by the words on a button and by what the agent says it's for, so that catches most of it, not everything.

The sandbox hides the places where passwords usually are. It can't know about ones kept somewhere unusual.

## Install it

On a Mac or Linux:

```bash
curl -fsSL https://orson.aayanmishra.com/install.sh | bash
```

On Windows, in PowerShell:

```powershell
irm https://orson.aayanmishra.com/install.ps1 | iex
```

It checks your computer, the tools Orson uses and every agent, installs the app, and offers to install, update or sign in to what you choose. Running it again updates Orson. To only look, add `-s -- --check` after `bash`, or download `install.ps1` and run it with `-Check`. `--help` and `-Help` show the rest.

The installers get the app from this repository's [releases](https://github.com/Aayan-Mishra/Orson-Code/releases). It isn't signed with a paid certificate, so Windows may ask before it opens the first time.

## Build it

You need [Rust](https://rustup.rs) (the right version installs itself), Node 24 or newer, and Git.

```bash
npm install
```

```bash
npm run build
```

The app ends up in `target/release/bundle`. While working on it, `npm run app` opens it with live reloading.

| Command | What it does |
|---|---|
| `npm run app` | Opens the app, reloading as you change it |
| `npm run build` | Builds the app |
| `./scripts/release.sh` | Builds the app and the command for the computer it runs on, and puts them in `release` |
| `./install.sh --from "$PWD/release"` | Tries the installer with that, without the internet |
| `cargo run -p orson-cli` | Runs the `orson` command |
| `npm test` | Runs the tests |
| `./scripts/test-linux.sh cargo test -p orson-engine -p orson-cli` | Runs them on Linux, from a Mac |
| `python3 scripts/themes.py` | Rewrites the themes' colors, and fails if any text would be hard to read |
| `python3 scripts/notices.py` | Checks every library's license and rewrites `THIRD-PARTY.txt` |

Set `ORSON_DATA` to a folder to try things without touching your real threads.

## Release it

1. Set the new version in `Cargo.toml` and commit it.
2. Tag it, for example `git tag v0.2.0`, and push the tag.

GitHub then tests and builds it on macOS, Linux and Windows, installs each one the way people do, and puts it online if all of that worked. `.github/workflows/release.yml` has the steps.

If `install.sh` or `install.ps1` changed, copy them to the website too.

## Where things are

| Folder | What's in it |
|---|---|
| `engine` | Everything that matters: agents, threads, teams, the sandbox, VMs, Git. No window needed. |
| `app` | The window around it: menus, notifications, the browser, quitting safely |
| `hands` | The helper that looks at and works in other apps on a Mac. macOS ties your permission to its exact contents, so every change to it means allowing it again |
| `cli` | The `orson` command. It talks to the app's engine, or starts one in the background |
| `ui` | The interface, in React |
| `install.sh`, `install.ps1` | The installers people run, for Mac and Linux and for Windows |

Once a day Orson looks at this repository's releases to see if there's a newer version. It sends nothing about you, and you can turn it off in Settings.

Your threads live in `~/Library/Application Support/Orson Code` on a Mac, `~/.local/share/Orson Code` on Linux and `%APPDATA%\Orson Code` on Windows.

To work on the interface in a browser, run `ORSON_DATA=/some/folder cargo run -p orson-engine --example bridge` next to `npm run dev`.

## What it runs on

| | |
|---|---|
| **macOS 12 or newer, Apple silicon** | Everything. VMs need macOS 26 and Apple's `container` tool, or Docker. |
| **Linux, x64 and ARM** | Everything but the browser next to a thread and using your other apps. Ubuntu 22.04, Debian 12, Fedora, Arch and newer. Needs `bubblewrap` for the sandbox, and Docker or Podman for containers. The installer sees to `bubblewrap`. |
| **Windows 10 and 11, x64** | Everything but the browser next to a thread and using your other apps. The sandbox keeps agents from changing your files, but not from reading them, and agents working at the same time can change each other's copies. Git Bash doesn't start in it, so agents use PowerShell. Hermes Agent doesn't work in Orson there yet. Containers need Docker. |

## Licenses

Orson Code is written from scratch. The libraries inside it are listed in [THIRD-PARTY.txt](THIRD-PARTY.txt).
Agent names and logos belong to their owners, who have nothing to do with Orson Code.
