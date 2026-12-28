# Orson Code

Every coding agent in one place. Orson Code is a desktop app for working on your projects with the
coding agents you already have, alone or as a team.

- **Your agents, your accounts.** Claude Code, Codex, Antigravity, Grok Build, Muse Code, Devin, OpenCode, and any other program that takes a request and changes files. Pick the agent and the model for every message.
- **Or let Auto pick.** It looks at what you're asking for, who has done well at that in this project and who is signed in, and says why it chose. If that agent can't go on, another takes over. You can fix who gets what in Settings.
- **Local models without the setup.** One click downloads a model that fits your computer. Orson has its own agent for them.
- **Teams.** Give a job to several agents. The first one splits it up, they work at the same time, tell each other what they find, and you get one result.
- **Nothing touches your folder until you say so.** Every thread works in its own copy, inside a sandbox that also keeps your passwords, documents and other projects out of sight.
- **Risky things run in a throwaway Linux VM.** Tests can run there after every change, and agents can use one whenever they like.
- **Failures go back to the agent.** You hear about it when the tests pass, or when they still don't.
- **A browser next to every thread.** Start what the agent made, look at it at phone, tablet or desktop size, and follow links without leaving Orson. Only on a Mac so far; elsewhere links open in your own browser.
- **Six themes**, each in light and dark.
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

`-a claude/opus` picks the agent, and `-a claude,codex` makes a team. `--look` only lets agents read. `orson --help` has the rest.

It works with the app open or closed. Agents go on when you leave, and a thread from one shows up in the other.

## What agents can and can't do

Unless you give one full access, an agent runs in a sandbox:

- **It can change** its own copy of the project, temporary files and its own history. Not your folder, your Git settings, or its own settings, hooks and scripts.
- **It can't read** saved passwords and keys, browser data, shell history, other agents' logins, or anything visible in your home folder apart from the project and your programs. If a project needs another folder, add it under **Privacy** in the project's settings.
- **It can use the internet**, so it can send out what it can read. That includes the project itself, and any passwords in it.

A project can come from anyone, so Orson doesn't run programs that a project's own Git settings ask for:

- **Hooks don't run** when Orson commits or pushes. Your tests still do.
- **Filters** only work from your own Git settings, not the project's. Orson says so if a project needs one.
- **Pushing** only goes to servers, not to other folders.

The sandbox hides the places where passwords usually are. It can't know about ones kept somewhere unusual.

## Install it

Once the files are on the site:

```bash
curl -fsSL https://orson.aayanmishra.com/install.sh | bash
```

It checks your Mac, the tools Orson uses and every agent, installs the app, and offers to install, update or sign in to what you choose. Running it again updates Orson. Add `-s -- --check` after `bash` to only look, or `-s -- --help` to see the rest.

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
| `./scripts/release.sh` | Builds the app with the command in it, and puts the installer and the app in `release` and in the site |
| `./install.sh --from "$PWD/release"` | Tries the installer with that, without the site |
| `cargo run -p orson-cli` | Runs the `orson` command |
| `npm test` | Runs the tests |
| `./scripts/test-linux.sh cargo test -p orson-engine -p orson-cli` | Runs them on Linux, from a Mac |
| `python3 scripts/themes.py` | Rewrites the themes' colors, and fails if any text would be hard to read |
| `python3 scripts/notices.py` | Checks every library's license and rewrites `THIRD-PARTY.txt` |

Set `ORSON_DATA` to a folder to try things without touching your real threads.

## Release it

1. Set the new version in `Cargo.toml`.
2. Run `./scripts/release.sh`.

## Where things are

| Folder | What's in it |
|---|---|
| `engine` | Everything that matters: agents, threads, teams, the sandbox, VMs, Git. No window needed. |
| `app` | The window around it: menus, notifications, the browser, quitting safely |
| `cli` | The `orson` command. It talks to the app's engine, or starts one in the background |
| `ui` | The interface, in React |
| `install.sh` | The installer people run |

Your threads live in `~/Library/Application Support/Orson Code` on a Mac and `~/.local/share/Orson Code` on Linux.

To work on the interface in a browser, run `ORSON_DATA=/some/folder cargo run -p orson-engine --example bridge` next to `npm run dev`.

## What it runs on

| | |
|---|---|
| **macOS 12 or newer** | Everything. VMs need macOS 26 and Apple's `container` tool, or Docker. |
| **Linux** | The engine is tested. Needs `bubblewrap` for the sandbox, and Docker or Podman for containers. |
| **Windows** | Not yet: the sandbox and terminals are still missing. |

## Licenses

Orson Code is written from scratch. The libraries inside it are listed in [THIRD-PARTY.txt](THIRD-PARTY.txt).
Agent names and logos belong to their owners, who have nothing to do with Orson Code.
