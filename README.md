<p align="center">
  <img src="assets/icon.svg" alt="" width="96">
</p>

<h1 align="center">Shellgate</h1>

<p align="center">
  Open a shell, or the files, of any system you can reach.<br>
  Even a container on a server behind a bastion.
</p>

<p align="center">
  <a href="https://github.com/maicol07/shellgate/actions/workflows/ci.yml"><img src="https://github.com/maicol07/shellgate/actions/workflows/ci.yml/badge.svg" alt="CI status"></a>
  <a href="https://github.com/maicol07/shellgate/releases"><img src="https://img.shields.io/github/v/release/maicol07/shellgate?color=0e8a57" alt="Latest release"></a>
  <img src="https://img.shields.io/badge/Windows-11-0e8a57" alt="Windows 11">
  <img src="https://img.shields.io/badge/macOS-15-0e8a57" alt="macOS 15">
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#first-steps">First steps</a> ·
  <a href="#terminal-interface">Terminal interface</a> ·
  <a href="#command-line">Command line</a> ·
  <a href="#ai-agents">AI agents</a> ·
  <a href="#security">Security</a> ·
  <a href="#development">Development</a>
</p>

![The list of connections in Shellgate, grouped by category](assets/screenshot.png)

Shellgate is an app for Windows 11 and macOS, a command line and a terminal interface that share the same connections. It reads and writes [XPipe](https://xpipe.io) vaults (version 24 or later), so you can use both programs on the same git repository.

It runs the `ssh`, `docker`, `kubectl` and `aws` you already have. Your SSH configuration, agents, contexts and SSO sessions keep working as they are.

> [!NOTE]
> Shellgate is young. Most features have been tried in a lab, not on every real setup. [The plan](docs/PLAN.md) says what was tried and what was not. It is an independent project, not affiliated with XPipe.

## What it does

| | |
|---|---|
| **Shells** | SSH with any number of bastions, WSL, Docker, Compose, Swarm, Kubernetes, EC2 over SSH or Systems Manager. They open in Windows Terminal, docked in the window if you like, in Terminal on macOS, or in [another terminal](#terminals). |
| **Files** | Two panes between any two systems, S3 included. Drag and drop with File Explorer or Finder, edit in your local editor, use `sudo`. |
| **Operations** | Live logs, start, stop, restart, scale. CPU, memory and disk of hosts, containers and pods. |
| **Projects** | Link a connection to its git repository, clone it on your computer or in WSL, open it in VS Code or a JetBrains IDE. |
| **Ports** | Tunnels to hosts, containers and pods. They listen only on `127.0.0.1` and close with the program. |
| **Teams** | Share connections through a separate git repository that never holds a password. |

![The files of this PC next to those of a server behind a bastion](assets/files.png)

| Overview of a server | Live log of a container |
|---|---|
| ![CPU, memory and disk of a server, and the path to it](assets/overview.png) | ![The log of a container, line by line](assets/log.png) |

## Install

Download `shellgate-<version>-setup.exe` from the [releases](https://github.com/maicol07/shellgate/releases). It installs for your user only, without administrator rights, and can add `shellgate` to the `PATH`.

The installer is not signed, so SmartScreen shows a warning the first time.

On a Mac with Apple silicon and macOS 15 or later, download `shellgate-<version>-arm64.dmg`, open it and drag Shellgate to Applications. Apple has not checked the app, so macOS blocks it the first time: open it, close the warning, then choose **Open Anyway** in System Settings → Privacy & Security. This may be needed again after an update, and macOS also asks again before the new version reads your passwords in the Keychain: choose **Always Allow**. For the `shellgate` command in any terminal, choose **Install the shellgate command…** in the Shellgate menu, or write:

```sh
sudo mkdir -p /usr/local/bin
sudo ln -s /Applications/Shellgate.app/Contents/MacOS/shellgate /usr/local/bin/shellgate
```

Windows 11 includes Windows Terminal, and macOS has Terminal. The other programs matter only for what you use:

| To reach | You need |
|---|---|
| SSH servers | `ssh`, included in Windows and macOS |
| Containers on this PC | `docker` |
| Pods | `kubectl` |
| EC2 and S3 | `aws`, plus `session-manager-plugin` for Systems Manager |
| Passwords in 1Password | `op` |

To build it yourself, see [Development](#development).

## First steps

1. At the first start Shellgate asks where your connections are: in the vault of XPipe on this PC (read-only), in the git repository of an XPipe vault, or in a new vault, empty and only on this PC. From the command line:

   ```sh
   shellgate workspace add personal git@github.com:you/vault.git   # its own clone: it never writes in ~/.xpipe
   shellgate workspace create personal                             # a new vault, without git
   shellgate workspace connect git@github.com:you/new.git --yes    # later, in an empty and private repository
   ```

2. Open Shellgate from the Start menu or from Applications, or run `shellgate` alone for the terminal interface.
3. Search for a connection and press Enter.

If a connection does not open, `shellgate check <name>` tests each step and tells you which one fails.

## Terminals

Windows Terminal is the default, and the only one that Shellgate can dock in its window. In the settings you can choose WezTerm, Alacritty, Tabby, Warp, Wave, the Windows console or a command of your own. Wave appears only when you start Shellgate from inside it.

On macOS the default is Terminal. The others are iTerm2, Ghostty, WezTerm, Alacritty, Tabby, Wave or a command of your own.

## Terminal interface

Run `shellgate` without a command. Type to search, press Enter to go to the list, then use the keys shown at the bottom. `?` lists them all.

![Searching for a server, checking the path to it, then reading its metrics, a log and its files](assets/tui.svg)

## Command line

![Running commands on servers behind a bastion, copying a file and filtering a log](assets/cli.svg)

A connection is its name, a part of the name, or its id.

```sh
shellgate ls                                   # list the connections
shellgate open web-01                          # open it in your terminal
shellgate exec web-01 -- uptime                # run a command here
shellgate each web-01 web-02 -- df -h          # run it on several systems at once
shellgate cp web-01:/etc/nginx/nginx.conf .    # copy between any two systems
shellgate logs api --filter error              # follow a log
shellgate tunnel db-primary 5432               # reach a remote port from this PC
shellgate code api                             # open its repository in an IDE
shellgate env api                              # terminal, IDE and saved ports together
shellgate sync                                 # send and receive the vault's changes
```

`shellgate help` lists every command.

To use the same hosts in `scp`, VS Code or a JetBrains IDE, run `shellgate ssh-config`. It writes them to a file that `~/.ssh/config` can include.

## AI agents

`shellgate mcp` is an [MCP](https://modelcontextprotocol.io) server on standard input and output. Enable a connection first, then add the server to your client:

```sh
shellgate agents web-01
```

```json
{
  "mcpServers": {
    "shellgate": { "command": "shellgate", "args": ["mcp"] }
  }
}
```

An agent sees only the connections you enabled. It can list files and read logs freely. Reading a file, running a command or changing something opens a Shellgate window that asks you first. Production systems are read-only for agents, and `shellgate agents` shows what they did.

This limits what goes through MCP. An agent that can run programs on your PC can also run `shellgate exec`.

## Security

- `ssh` always checks the key of a server.
- New passwords stay in the Windows credential store, in the Keychain of macOS or in 1Password. Those of identities you add are encrypted in the vault, as XPipe does.
- **An XPipe vault without users or roles keeps its key in the repository.** Whoever can read that repository can decrypt its passwords, so keep it private.
- A script of the vault runs only after you have seen its text. If the text changes, Shellgate asks again.
- Copies go to a temporary file first. An interrupted transfer never damages the original.

Vaults protected with a passphrase or with roles are not supported, because XPipe keeps that code closed.

## Development

You need Rust 1.101 or later, with the Visual Studio C++ build tools on Windows or the Xcode command line tools on macOS. There the programs have no `.exe`.

```sh
cargo build                      # the whole workspace: the app looks for shellgate.exe next to it
target/debug/shellgate-app.exe   # the app
cargo run -p shellgate -- ls     # the command line
cargo test
cargo clippy --all-targets
installer/build.ps1              # the installer for Windows, with Inno Setup 6.3 or later
installer/build.sh               # the disk image for macOS
```

| Folder | Content |
|---|---|
| [`crates/core`](crates/core) | Vault, paths, SSH configuration, processes. No interface code. |
| [`crates/cli`](crates/cli) | `shellgate`: command line, terminal interface, MCP server |
| [`crates/app`](crates/app) | `shellgate-app`: the window, with [GPUI](https://www.gpui.rs) and WinUI controls, in English and Italian |

Set `SHELLGATE_VAULT` to a folder to try a different vault. Read [AGENTS.md](AGENTS.md) before changing code: it has the rules on quoting, untrusted input and the vault format.

Commits follow [Conventional Commits](https://www.conventionalcommits.org). Every push to `main` updates a release pull request. Merging it publishes the release with its installers.

## License

[Apache 2.0](LICENSE)
