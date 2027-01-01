# Shellgate: plan

Desktop hub to open shells and files on nested remote systems. An original app in Rust + GPUI: it covers the same needs as XPipe, with its own name, interface and code.

Design: https://claude.ai/artifact/CHQtkDohe5yqptW2eQrwfc

## Starting point (28/12/2026)

- Local XPipe vault: 522 entries. The most frequent: 156 EC2 instances, 127 shell environments, 41 Docker containers, 39 SSH servers, 32 Kubernetes pods, 28 S3 buckets. Only one entry each for RDP, VNC and WSL; 3 LXD commands.
- XPipe is open core: the core is Apache 2.0, but the shell handling library and the paid features are closed. That part has to be designed from scratch. Git synchronisation and the management of vault users and roles are closed too.
- The synchronised vault holds 290 of the 522 entries. On this PC the working WSL distribution is NixOS; `gh`, `glab`, `idea`, `pycharm`, `PhpStorm` and `code` are already available.
- `gpui-kit` 1.2.0 pins `gpui =0.3.0`. `gpui-terminal` 0.1.0 requires `gpui ^0.2.2`, so the two cannot be used together.

## Decisions

| Topic | Choice | Reason | Cost |
|---|---|---|---|
| SSH | Run the system's `ssh` | Inherits `~/.ssh/config`, ProxyJump, agents and FIDO keys | Errors have to be worked out from the text of stderr |
| Files over SSH | The same POSIX commands as for containers, in an `sh` session through `ssh`, `docker exec`, `wsl` | One way for hosts, containers, pods and `sudo`, where SFTP is missing. `russh-sftp` would need `tokio` and a second path | SFTP-only accounts and Windows SSH servers are left out |
| Files in containers | POSIX commands and `tar` through `exec` | Containers usually have no SFTP | Distroless images are left out |
| Docker, Kubernetes, AWS | The CLIs already installed, with JSON output | They reuse existing contexts, SSO and profiles | Dependency on the CLIs |
| Terminal | Windows Terminal, docked in a tab of the window; the others of XPipe for Windows in their own window | Writing an emulator is a project of its own | It covers what is under it. New tabs of Windows Terminal stay out only if it is set to open a new window |
| Data | The XPipe vault format (v24+) is the native format | Two-way synchronisation without a converter | We depend on someone else's format: see "Vault" |
| Secrets | New ones: references to 1Password (`op://`) or the system credential store (`keyring`). Those already encrypted in the vault are read and kept | No new cryptographic scheme | Secrets in the credential store are not synchronised |
| CLI, TUI, MCP | A single `shellgate` executable, without a daemon: it reads the same files as the app | Works with the app closed too | Files need a lock while they are written |
| UI | `gpui-winui` 0.1.0 (Apache 2.0) instead of `gpui-kit` | WinUI 3 controls for GPUI, with theme and Mica ready | Only one version published, created on 3/12/2026; it forces `gpui-pre =0.3.16` instead of `gpui` 0.3.0 |
| Crate or own code | A crate where the problem is general and already solved: `rust-i18n`, `jiff`, `tempfile`, `tar`, `humansize`, `windows`. The installed CLIs for SSH, Docker, Kubernetes and AWS | `russh`, `bollard`, `kube`, `aws-sdk-s3` would have to redo the agents, contexts and SSO that the CLIs already have | Own code for quoting (`shlex` does not cover `fish`) and to offer remote files to Windows (`virtual-file-transfer` 0.1.0 wants the complete list before the drop and reads in the window's thread) |
| Language | Interface in English, with an Italian translation in `locales/it.yml` | The English text is also the key | CLI and core messages only in English |

## Model

A connection is a **path**: a sequence of hops, each with its own way in.

    enum Hop { Local, Ssh, Ssm, Docker, Kube, Wsl }

- Every hop turns a command (program + arguments) into the command that runs it one level further in. Quoting depends on the shell of that level and is the most delicate point: a pure function, with dedicated tests.
- Terminal, files and actions use the same path.
- EC2 is not a hop: it is a source that discovers instances and produces SSH hops, or SSM ones where the vault asks for them (`useSsm`).
- Docker, Compose and Swarm are used through the `docker` CLI of the server, reached over SSH. A Swarm task runs on a given node: the path goes through that node's SSH, then `docker exec`.

Three crates: `shellgate-core` (paths, processes, vault, without GPUI), `shellgate` (CLI, TUI, MCP) and `shellgate-app` (interface). CLI and app are separate executables because on Windows a program is either a console one or a graphical one. No plugin system.

## Vault

### Compatibility with XPipe
Checked in the source of XPipe 25.5 and in the structure of the local vault (version 25.4):

- `stores/<uuid>/` holds `store.json` and `entry.json`, synchronised, plus `notes.md` and `notes.json` if any. `state.json` stays local.
- Secrets use AES-256-GCM (12-byte IV, 128-bit tag). The key is derived with Argon2id (12 MiB, 3 iterations) from the `vaultkey` file.
- XPipe drops the fields it does not know. A folder in `stores/` without its files is deleted.

Rules:

1. Shellgate works on its own clone of the repository, never inside `~/.xpipe`. The exchange with XPipe goes through git. Entries that XPipe does not synchronise are read from `~/.xpipe` and stay read-only.
2. Unknown fields and types are kept byte by byte; only the changed entry is rewritten.
3. What XPipe does not have (EFS, linked repositories) is in `shellgate/`, by UUID, never in `stores/`.
4. With a major `vaultversion` that has not been tried yet, the vault opens read-only. Vaults older than 24 must first be migrated with XPipe.
5. Conflicts: they are merged by field; if the same field changes, the user chooses.
6. XPipe vaults with a user passphrase or roles are left out: that code is closed. Entries encrypted that way are shown as not accessible and are not touched.

### Workspaces
A workspace is a folder with its own settings and one or more vaults, for example personal and team together. Every vault has its git repository, except a new one made here, which is only on this PC until `shellgate workspace connect` puts it in an empty one. That one was never opened with XPipe. It is changed from the app or with `shellgate -w <name>`.

### Team vault
XPipe uses a shared repository with one key per role, taken from the password manager. Whoever has a role can change everything that role sees; removing a role does not erase the git history. Beware: without users or roles, `vaultkey` is in the repository, so whoever reads the repository can decrypt the secrets.

Shellgate's choices:

- **A separate repository** from the personal vault, never shared categories of the same repository.
- **No secrets in the team vault.** A connection says which identity it needs; every member maps it to their own locally. For shared credentials every member chooses an `op://` reference to a shared 1Password vault: access and revocation stay there.
- **Explicit publishing.** Connections are copied one at a time, with a preview. Only the fields of an allowed list go through; passwords, keys, personal user, local paths, notes and state stay out. A check before the push blocks what looks like a secret.
- **Other people's changes are not trusted.** Scripts, `ProxyCommand` and extra SSH options coming from the team can run code on the PC: scripts need a local approval at every change, the options are refused.
- **Limits:** names and hosts can be read by whoever has access to the repository, and the author of the commits is visible. Permissions are those of GitHub or GitLab.

## Requested features

| Feature | How | Limit |
|---|---|---|
| File browser | POSIX commands and `tar` over SSH, WSL, containers and pods; drag and drop and copy/paste between the panes and with other programs | `sh` and the basic tools are needed: distroless left out. SSM left out |
| EC2 | `aws` CLI, SSH or SSM | `session-manager-plugin` to be installed for SSM |
| S3 | `aws` CLI: browse, download, upload, delete with confirmation | Renaming is a copy plus a deletion |
| EFS | Network file systems already mounted on an instance or in a pod are suggested in the path box | AWS does not support EFS on Windows; no automatic mount, no list from `aws efs` |
| Docker Compose and Swarm | The server's `docker` CLI over SSH: containers grouped by stack, Swarm services, nodes and tasks, logs, restart, scale, update | The shell in a task needs SSH access to its node; services and nodes are visible only from a manager |
| CLI | `shellgate ls`, `open`, `exec`, `cp`, `tunnel`, `code`, with `--json` | |
| TUI | `shellgate` alone, with `ratatui`, mouse and keyboard: the same features as the app, files included | Icons are chosen but not shown; no drag and drop |
| MCP | `shellgate mcp` over stdio, with `rmcp`. Off until a connection is enabled; read-only by default; reading file contents, commands and writes ask for confirmation in a Shellgate window; record of the actions; never secrets in the answers | The output of remote servers can contain hostile instructions: that is why the confirmation is not left to the AI agent |
| SSH agent | Chosen per identity with `IdentityAgent`: Windows OpenSSH, 1Password, Pageant, a custom pipe or socket; bridge to WSL | Shellgate does not keep keys |
| Repositories | See below | |

### Repositories and IDEs
- The link (URL, branch, subfolder) is saved on the connection or on the service and is synchronised. The location of the clone is per device and stays local.
- GitHub, GitLab and self-hosted instances: the URL is enough, authentication is that of the already configured `git`. `gh` and `glab` are only used to search for repositories.
- Before cloning, existing clones are looked for in the work folders, comparing the normalised remote URL.
- Destination `windows` or `wsl:<distro>`: a global value that each service can replace. In WSL the clone is made by the distribution's `git`, in its file system.
- Shellgate clones, then the IDE opens the folder. The flow is thus the same for all and does not depend on undocumented `jetbrains://` URLs.

| IDE | Windows | WSL |
|---|---|---|
| JetBrains | `idea`, `pycharm`, `phpstorm` with the path | Same command with `\\wsl.localhost\<distro>\...` |
| VS Code | `code <path>` | `code --remote wsl+<distro> <path>` |
| OpenIDEA | `openidea <path>` | `\\wsl.localhost` path to be tried: the CLI documents only local folders and `ssh://` |

### Project icon
The user picks the one to show: a selector lists all the icons found (project, group or owner, repository, favicon) plus a local file and the icon of the type. Until they choose, the first available one is used, in this order:
1. GitLab: the project's avatar, then the group's. GitHub has no avatar per repository: an icon is looked for in the repository, then the owner's avatar;
2. favicon of the linked domain or service (`<link rel="icon">`, then `/favicon.ico`);
3. icon of the connection type.

- Favicons are requested straight from the host. Google and DuckDuckGo are used only if the user picks them in the settings, because they learn the names of the systems.
- The GitHub or GitLab token goes only to its own host, never to redirects towards other domains.
- Limits on size and time, images only, local cache that is not synchronised. An error neither blocks the connection nor marks it as broken.

## Interface

Windows 11's Fluent language, with its own layout, icons and gate-shaped path.

| Surface | Material | In GPUI 0.3 |
|---|---|---|
| Window | Mica (default) or Mica Alt | `WindowBackgroundAppearance::MicaBackdrop` / `MicaAltBackdrop`, native through DWM from build 22621 |
| Search | Acrylic | `gpui-winui` replaces it with an opaque tint. Having it takes a popup of ours with a `Blurred` background |
| Menus and other flyouts | Acrylic's fallback tint | The one of `gpui-winui` |
| Content and cards | Semi-transparent layers over Mica | Normal colours |
| Fallback | Solid tint | Older Windows, or the user's choice |

- Layout: a tab for the connections, then one for each open system, with overview, files, containers, ports and log. Terminals are in Windows Terminal, in the last tab or, if the user wants, on their own. In the first tab the menu is the tree of the categories, and the middle has the connections of the chosen one, subcategories included, arranged by place (`tree` in the core, shared with the TUI): server or cluster or AWS account, stack, container. The kinds are filters above the list, which keep the places around what they show.
- Several connections: the marks in the list (Space, Ctrl or Shift and a click) open a bar with what can be done to all of them.
- Controls: `TitleBar` with `TabView`, `NavigationView`, `AutoSuggestBox`, `ToggleButton` for the filters, `SelectorBar` in the tabs, `Expander` in the side pane, `InfoBar` for errors. The tree is ours (`branches.rs`): the `TreeView` of the library does not move and draws every line. The gate-shaped path is ours too.
- Colour: each kind of connection has its own; the accent is for the main action, the path and the tags; states are green or red.
- Fallback: `fluent-gpui-components` (0BSD), not published on crates.io.
- Motion (`motion.rs`): pages and side pane enter in 250 ms and leave in 167 ms, decelerating; the wheel glides, touchpads are left alone.
- `App::reduce_motion` follows the Windows setting; theme and accent colour too.
- Segoe UI Variable is used from the system, not redistributed. Icons use Segoe Fluent Icons from the system, plus the gate symbol.

## Phases

A phase closes only when its check passes.

### 0. Risk trials
Throwaway code for seven questions:
1. Does SFTP over `ssh -s` work with Windows OpenSSH, with ProxyJump too?
2. Does a command with spaces, quotes and `$` go through PowerShell, ssh and `docker exec` unaltered?
3. Is a GPUI tree list of 1,000 entries smooth and usable from the keyboard?
4. Does an Acrylic popup over a Mica window open without flicker, take the focus and close on a click outside?
5. Does `gpui-winui` build here, and does it cope with `NavigationView` and 500 connections grouped in `Expander`s?
6. Can XPipe read back an entry changed by Shellgate in a test vault, and does it leave the `shellgate/` folder intact?
7. Do a shell and a file copy work in a container behind Portainer? (Portainer was later left out.)

Check: seven times yes. With a no to 6, the `shellgate/` folder moves to a separate repository, or writing towards XPipe stops. With a no to 5, `fluent-gpui-components` is tried. With a no to 4, the flyouts become opaque. With a no to 1, we move to `russh`; with a no to 3, GPUI is discussed again.

Outcome of 28/12/2026: we go on with the planned choices.

| # | Outcome | Measures and constraints |
|---|---|---|
| 1 | Yes | Windows OpenSSH 9.5 and MSYS2's 10.6, direct and with ProxyJump: 32 MiB identical both ways. Opening 0.2-0.5 s |
| 2 | Yes, without Windows PowerShell | 13 hostile arguments intact through ssh, bastion, second shell and a fake `docker exec`; also with a local `docker exec` and with PowerShell 7. Windows PowerShell 5.1 alters them: Windows Terminal must launch `shellgate exec <uuid>`, never a composed command |
| 3 | Yes for smoothness | 1,000 virtual rows: median 4.2 ms per frame, one peak of 44 ms. Keyboard not tried |
| 4 | Yes | Real Acrylic over Mica; it takes the focus and closes when the main window becomes active again. Flicker on opening not assessed |
| 5 | Yes | Builds with Rust 1.101. 500 rows in 10 `Expander`s: median 4.2 ms, maximum 4.9. "Settings" appears in English: to be translated |
| 6 | Yes | Fake vault with XPipe 25.4: passwords read and written both ways, entries changed and created on both sides, `shellgate/` intact after changes and a restart. Simultaneous conflicts not tried |
| 7 | Yes, with three different channels | Portainer 2.45.6. WebSocket only for the interactive shell: it loses the output of short processes and truncates binary data. Commands through `exec/start` in the Docker proxy, files through the archive API: identical byte by byte |

Constraints found on the vault:
- XPipe removes unknown fields when it updates an entry: this confirms rule 3.
- JSON must be written with the same formatting as XPipe, otherwise every change rewrites the whole file in the git history.
- The branch is `master`. Passwords have two layers: the vault's, and an inner one with a fixed key, which is only obfuscation.
- `cmd` ignores a `PATH` longer than 8,191 characters: programs have to be resolved by Shellgate, not by `cmd`.

### 1. Hub, vault and CLI
Paths, SSH with bastion, WSL, Docker, reading the XPipe vault, `~/.ssh/config`, list and details, Windows Terminal, `shellgate ls/open/exec`.

Check: from the existing vault, open a shell in a container behind a bastion, from the app and from the CLI.

Status on 28/12/2026: written. Tried from the CLI: a simulated `docker exec` behind a bastion, with a test vault and server; from the app: a WSL shell, with the button (through UI Automation) and with Enter. The trial on the real servers is missing. Postponed to phase 2: editing notes and tags, which requires writing the vault, and the Settings page. Search filters the list: the Acrylic popup is not used yet.

### 2. Identities, synchronisation and workspaces
SSH agents, 1Password, credential store, diagnosis hop by hop and "Retry from here"; writing the vault, git both ways, conflicts, workspaces.

Check: a change made in XPipe arrives in Shellgate and vice versa, without differences on the other entries. With 1Password locked, the app points out the stuck hop within the timeout.

Status on 28/12/2026: written.
- Tried with an isolated XPipe 25.5: change, creation and deletion from Shellgate read by XPipe; an entry added in XPipe received by Shellgate together with a local change; no other entry touched.
- Tried with SSH servers in containers: password from the vault and from `op` (simulated) through a bastion; an agent that does not answer is pointed out after 30 seconds. The credential store is tried only for reading and writing, not in a complete login.
- Tried on screen: change, creation, deletion with confirmation, choice on a conflict, diagnosis.
- Trials with the real repository, servers and 1Password are missing.
- `ssh` receives passwords through `SSH_ASKPASS`: `shellgate` answers only if the question names the connection's user and host.
- `op://` references count only if chosen on this PC: those written in the vault are ignored and `ssh` asks for the password.
- A password chosen on this PC goes only to the `user@host:port` addresses shown when it is chosen, by the gateways shown with them (`via`). For a new or changed host or gateway, `shellgate password` is repeated.
- An entry cannot use connections or identities of another vault. The local XPipe and the clone of its own repository are the exceptions.
- Postponed: agent bridge to WSL (phase 5), editing of entirely encrypted entries, choosing the password from the app (now `shellgate password`). The Acrylic popup is not needed: search already filters the list.

Added on 30/12/2026: a page of the app adds, changes and deletes the identities.
- New ones are `syncedIdentity`: the local ones of XPipe never reach the repository. Secrets are encrypted as XPipe does and never read back.
- For a team the page adds and deletes names. The id comes from the name, so there is no renaming. A team can share where 1Password has the password of an identity, never the password: each member approves the reference and the systems on their own PC. Who approved the old reference keeps it until they approve the new one, also if the team removes it: `shellgate password --clear` stops it.
- Identities have icons, like the services; those of a team are shared with it.
- Left out: copying private keys into the repository, groups of identities, identities for some roles only (all shown read-only or kept as they are), the TUI (there `shellgate password --op` does the same as the approval).
- Not tried: a shared password with a real 1Password; the result in XPipe itself. Its code for the keys is closed since 24: the fields come from 23.9 and from a real vault.

### 3. AWS, Kubernetes, Compose and Swarm
Compose and Swarm from the Docker CLI over SSH, EC2 with SSH and SSM, start and stop, clusters and pods, refresh in the background.

Check: the 156 instances appear without blocking the interface; a shell opens in a pod and in a Swarm task on a node other than the manager.

Status on 28/12/2026: written.
- Tried in the lab (Swarm with two nodes, k3s, simulated AWS with 156 instances): commands run in a pod and in a task on the worker node, reached through the manager; start, stop, restart, scale and image update; logs of containers, services, stacks and pods; deletion of entries from the clean-up.
- Not tried: SSM (`session-manager-plugin` is missing), real AWS, clusters and Docker, `journald` on a system with systemd, the silence notice after 30 days.
- What the sources list and the vault does not have appears in the list but is not written to the vault. The answers stay in `%LOCALAPPDATA%\shellgate\live`.
- A source is queried the first time only on request, because it may ask for an approval; then every 5 minutes, as long as it answers and the window is active.
- A Swarm node is matched to an SSH connection by address, then by name.
- Without a user in the vault, EC2 uses the one expected by the image.
- The clean-up only proposes: it selects nothing by itself and ignores an AWS profile in which no instance of the vault exists.

### 4. Files
Two panes for SFTP, containers, pods, S3 and EFS; progress, editing in the local editor, sudo.

Check: a file changed remotely is never overwritten without confirmation. An interrupted transfer does not leave a partial file in place of the original.

Status on 28/12/2026: written.
- Tried in the lab (SSH on Debian and Alpine, containers, WSL, simulated S3): identical copies in every direction, files and folders; refusal if the file exists or has changed; closing Shellgate or the server halfway through a copy without damage to the original; `sudo` with owner and permissions kept; editing with automatic upload and conflict.
- Tried with File Explorer: drag and drop and copy/paste both ways, files and folders, 1.5 GB identical, cancellation, confirmation in production.
- Not tried: real servers, pods and AWS, EFS mounts, BSD variants, real editors, programs other than File Explorer.
- Writing goes to a temporary file next to the original, which it replaces only if it is complete and the original still has the expected version.
- Remote files offered to other programs are copied to `%TEMP%\shellgate` on drop or paste, not before. During the copy they therefore take twice the space.
- Limits: a program that accepts only paths does not receive remote files; Shellgate does not receive virtual files, such as attachments dragged from Outlook; there is no cut. If the app closes during an edit, the copy stays in `%LOCALAPPDATA%\shellgate\edit`. ACLs and extended attributes are not kept. In S3 no folders nor renaming, and at most 5000 entries per list.

### 5. Repositories, tunnels and scripts
Link to GitHub and GitLab, cloning and opening in the IDEs on Windows and WSL, tunnels, shell environments and scripts, installer.
- Tunnels: SSH, containers (published port or internal address, from the host that has Docker), pods, and instances through Systems Manager; they listen only on `127.0.0.1` and end with the program, even if it crashes. Saved ports are in `shellgate/ports.json`; XPipe's services are added, changed and deleted from the ports of a connection (`services.rs`); those that XPipe makes by itself are only read. Tried SSH, containers on this PC and on an SSH host, WSL; pods and Systems Manager not tried.
- Shells: root (`sudo`, or `--user 0` in containers), bash, zsh, fish or sh on opening. Shell environments with initial commands, scripts or a user are still refused: the format is not public.
- Scripts: those of the vault that can be run, or that run at start, are run after reading their text. From the command line `--yes` is always needed. They are not edited from here.
- A command on several systems: the same line of `sh` (PowerShell on this PC) on 8 systems at a time, with a two-minute limit; without a terminal nor questions, so `sudo` works only if it does not ask for the password.
- "Open environment": terminal, last IDE used if there is a clone, saved ports; only what answers like a site opens in the browser.
- Icons: from the repository (GitHub, GitLab) or from a site, an open port included; they are chosen by hand. The image, reduced to 64 px, is in `shellgate/icons.json`: the other devices contact nobody. A private GitLab project does not give its icon, because the request is made without signing in.
- Logos of the sites: off by default, one setting for each workspace. The site is the name of the SSH host, the record of Route 53 for a public address, or the host of the Ingress or `HTTPRoute` that leads to a pod. The names are read after the refresh (`domains.rs`), those of Route 53 once a day: an account can have hundreds of zones. An EC2 behind a load balancer has none. The cache is in `%LOCALAPPDATA%\shellgate\logos`: 30 days, 7 for a site without a logo, 1 for one that did not answer.
- Metrics in the overview of a tab: hosts (`/proc` and `df`, every 2 seconds), containers (`docker stats`) and pods (`kubectl top`, every 15 seconds, with a metrics server). Services and Compose projects have none, because Docker only measures its own node; neither do hosts without `/proc`.
- Agent bridge: in WSL a `systemd` socket starts `shellgate agent-relay`, which talks to the agent of the active workspace. No `socat` nor `npiperelay`; distributions without `systemd` are refused. Shells opened by Shellgate use it by themselves, the others with `SSH_AUTH_SOCK` in the profile.
- Installer: Inno Setup, for the current user only and without administrator rights; it adds `shellgate` to `PATH`. It is not signed, so SmartScreen warns; no automatic update.

Check: the same service is cloned and opened from JetBrains, VS Code and OpenIDEA, on Windows and on NixOS. Then a week of work without opening XPipe.

Status on 29/12/2026: written repositories, clones and IDEs; tunnels, choice of the shell and scripts; command on several systems, "Open environment" and icons; agent bridge to WSL and installer. The trials on real systems and the week without XPipe remain.
- The link is in the vault, in `shellgate/repositories.json` (connection id, address), and is synchronised. A container inherits that of its Compose project, a task that of its service.
- Where the clones are, the system chosen for each connection and the last IDE are in `%APPDATA%\shellgate\clones.json`, only on this PC. The default system (Windows or a WSL distribution) is in the settings.
- An existing clone is linked by choosing its folder, also `\\wsl.localhost\…`; otherwise it is looked for in the project folders of the home, comparing the remotes. Cloning happens only if there is none.
- The repository of a container is suggested from the Compose folder, the OCI labels or the image name (ghcr.io, registry.gitlab.com). The running commit is compared with the clone.
- Tried: link, search and clone on Windows and NixOS from app and CLI; comparison with a real Compose project; opening a WSL folder in VS Code and OpenIDEA. Android Studio receives the right folder, but in the test profile it did not get as far as opening it.
- Not tried: containers on remote hosts, Swarm services, the other JetBrains IDEs.

### 6. TUI and MCP
Code complete. What is enabled stays on this PC (`agents.json`, with the record in `agents.log`), outside the vault: whoever can write to the vault must not be able to change it. Limit: an agent that can start programs on this PC can use `shellgate exec` without going through MCP.

Check: an agent reads the logs of an enabled connection, does not see the others and does not write without confirmation.

### 7. Team vault
Code complete.

- A separate repository in the format of the vaults, without `vaultkey`, marked by `shellgate/team.json`. It is created with `shellgate team create` or from the settings, and joined by adding it as a vault. It was never opened with XPipe.
- Sharing copies an SSH connection and its gateways, after a preview: name, address, tags, name of the identity, repository, saved ports and Docker contexts. The ids come from the team and from the original, so sharing again updates the same copy; the notes of the team stay.
- `shellgate/identities.json` has only names. What each one is on this PC (a personal identity, without its password, or a user name) is in the settings. A password for a team is chosen apart, and goes only to the systems seen when it was chosen.
- Before the commit and before the push: only the expected files, no login, extra SSH option or encrypted value, nothing with the form of a key or of a token, no path of the user's home. Before the push every commit is checked, not only the last one. The clone remembers the id of its team (`.git/shellgate-team`), so that the repository can neither turn the checks off by removing the marker nor pass for another team.
- Limits: a password written in plain words in the notes has no form to recognize. A secret already in a commit made by hand blocks the push until the commit is removed.
- Tried with two profiles and a bare repository on one PC: sharing, history without personal data, identity to choose, changed address without the password, script to approve, secret refused. Not tried: two real accounts, GitHub or GitLab.

Check: two accounts and two PCs. In the team repository, history included, there is no secret nor personal test data. A script changed by the other member does not start without approval.

### 8. macOS
All three parts are written, and none is closed: see their states. Work and checks are on a Mac: Keychain, terminals and windows cannot be checked from Windows.

**8a. Core, CLI and TUI**
- Compilation: `opener.rs` uses Windows calls without `cfg`; look for others with `cargo check -p shellgate-core -p shellgate`.
- Folders (`paths.rs`): `data_dir` and `cache_dir` need `APPDATA` and `LOCALAPPDATA`, so today every command would fail. Use `~/Library/Application Support/shellgate` and `~/Library/Caches/shellgate`; what must not be lost, such as files being edited and vault clones with changes not yet pushed, cannot stay in `Caches`.
- `paths::protect` does nothing outside Windows: the folders must be 0700.
- `keyring` has only `windows-native`: add `apple-native`. Without a native store, version 3 uses a mock one, which keeps nothing.
- `process::stop_tree` does nothing outside Windows: stop the process group, or `ssh` and `git` outlive the time limit.
- Tunnels end with the program through a Windows job: something equivalent is needed that also holds if Shellgate crashes.
- Terminals and IDEs: Terminal.app first, then iTerm2, Ghostty and those already supported. They still launch `shellgate --workspace <name> exec <id>`; the script for those that do not keep the arguments is a shell one, quoted by `quote.rs`. IDEs are looked for in `/Applications` and `~/Applications`.
- SSH agent: the `SSH_AUTH_SOCK` socket, also for the 1Password agent. WSL and its bridge are not offered.

Check: `cargo test` passes on the Mac; `shellgate ls` reads a test vault; a password survives a restart; a shell opens through a gateway; after `kill -9` of Shellgate no tunnel is left. A vault changed on the Mac gives the same bytes as on Windows.

State on 31/12/2026:

| Check | Result |
|---|---|
| `cargo test` | Passes |
| `shellgate ls` | Reads a test vault |
| Gateway | A command, a shell and a file copy through two local `sshd` |
| Tunnels | After `kill -9` no `ssh` is left, gateway included |
| Bytes | A change made on the Mac has the layout of XPipe, with LF only. The comparison with Windows is still to be done |
| Keychain | A password written by a process is read by another, then deleted. The Mac was not restarted |
| Terminal windows | Terminal.app and iTerm2 open a shell through a gateway. The first time iTerm2 did not run the script within 40 seconds, probably waiting for its own confirmation. Ghostty, WezTerm, Alacritty and Tabby were not on the Mac used |
| Windows | Core and CLI pass clippy for `x86_64-pc-windows-msvc` from the Mac. The CI passes the tests and builds the app |

Found on the way, and not in the list above:
- `winresource`, the names of the executables, the local shell, the browser, the clipboard, `curl`, the editors, the console of `ssh` questions and the absolute paths of keys, Compose projects and MCP were only for Windows.
- With a gateway `ssh` repeats the path of `-F` without quotes, so that file is in `Caches`: "Application Support" has a space.
- The socket in `SSH_AUTH_SOCK` changes at every start of the Mac, so it is not a choice to save: it is what `ssh` uses with no choice. The one of 1Password is offered.
- Warp is left out: no documented way to run a command in it. There is the custom command.
- Names that Windows refuses, such as `a:b`, are refused on macOS too when they come from another system.

**8b. App**
- `windows` and `windows-core` become dependencies of Windows only. `gpui-winui` says that it is built and tested on macOS in its CI; check that this holds for the branch `combined`.
- `exchange.rs` (OLE) and `dock.rs` stay on Windows. At first there is no drag and drop with Finder, and terminals open in a window of their own.
- Icons: those drawn as glyphs (`FontIcon`) need the Segoe fonts of Windows, and are blank elsewhere. They must become vector icons; this serves Linux too.
- `gpui_platform` with the feature `runtime_shaders`: the Xcode command line tools are then enough.
- Shortcuts with Cmd, application menu, window buttons, text fonts.

Check: the app starts, opens a connection, copies a file both ways and shows the approval window for an agent.

State on 31/12/2026, with a made-up vault and two local `sshd`:

| Check | Result |
|---|---|
| App | Starts, opens a connection and shows its overview, files and ports |
| Files | Copied both ways, with Cmd+C and Cmd+V and by dragging from a pane to the other |
| Approval window | An agent runs a command only after "Run"; "Refuse" and Esc stop it. Tried through MCP, with `shellgate` started from a link |
| Terminal | The button opens Terminal.app with the connection |
| SSH agent | The one of 1Password is found, chosen in the settings and used to connect |
| Shortcuts | Cmd+A in a field and Cmd+W. The others were not tried |
| Windows | The CI builds the app and passes the tests, up to `f09d93b`. The app was not opened there since |

- Icons: a font of our own, from Fluent UI System Icons, instead of vector icons one by one. It takes the place of the Windows one, so neither the app nor `gpui-winui` changes, and it serves Linux too.
- The dock stays on Windows: the button opens the terminal in a window of its own.
- `gpui-winui` asks for "Segoe UI Variable", which on macOS becomes Helvetica, and its lists use Ctrl, not Cmd, to select more rows. The branch `feat/macos-font-and-cmd` of the fork corrects both.

**8c. Finder and distribution**
- Drag and drop and copy/paste with Finder, with remote files copied only on drop.
- `.app` bundle with both executables, `.icns` icon and DMG. There is no Apple Developer account, so the app is only signed ad hoc and not notarized: Gatekeeper blocks it until the user allows it in System Settings, Privacy & Security, and the README must say so.
- An ad hoc signature changes at every build: check whether the Keychain asks for permission again after an update.
- macOS in the CI, already useful from 8a.

Check: the DMG installs on a Mac that has never had the project, and Windows builds and passes the tests as before.

State on 31/12/2026:

| Check | Result |
|---|---|
| Copy to other programs | The files of a remote system are copied, then put on the clipboard as files. Another program pastes them. Finder itself was not tried |
| Paste from other programs | A folder put on the clipboard by AppleScript reaches the remote system |
| Drag to Finder | The promised files and folders arrive when asked for inside the app. macOS allows the rest only in a real drag, still to be done by hand |
| DMG | `installer/build.sh` makes it, for Apple silicon only. The app inside starts from macOS on the Mac that built it. `spctl` refuses it, as expected. Not tried on another Mac, nor the way to allow it in System Settings |
| Keychain after an update | With another ad hoc signature macOS asks once for each password, then remembers. Only a Developer ID would avoid it |
| CI | The checks pass on Windows and on macOS 15, up to `f09d93b`. The job that makes the disk image has never run |

Finder starts programs without the `PATH` of the user, so the app takes it from a login shell when it starts.

Decided on 31/12/2026:
- Apple silicon first. Intel too, as long as it is only one more target (`x86_64-apple-darwin`) of the same code; it is dropped if it needs code or dependencies of its own. `gpui-winui` does not test it, and GitHub retires its last Intel runner in autumn 2027.
- macOS 15 or later (`MACOSX_DEPLOYMENT_TARGET` and `LSMinimumSystemVersion`): the oldest that Apple still updates, and one that the CI can run. GPUI may work on older ones, but nobody would try them.
- No Apple Developer account.

### 9. Linux
Possible, not decided. It comes after macOS, which already takes the core off Windows: folders, permissions, process groups, sockets and vector icons are shared.

**9a. Core, CLI and TUI**
- Folders: `$XDG_DATA_HOME`, `$XDG_CONFIG_HOME` and `$XDG_CACHE_HOME`, with their defaults.
- Passwords: the Secret Service (GNOME Keyring, KWallet) through `keyring`. Without one, as on a server, a password is refused with a clear error, never written in plain text.
- Tunnels: `PR_SET_PDEATHSIG` closes them if Shellgate crashes, but it covers only the direct child and follows the thread that started it.
- Terminals: GNOME Terminal, Konsole, Ghostty, kitty and those already supported. IDEs from the `.desktop` files, JetBrains Toolbox, Flatpak and Snap.
- The CLI also has to work where there is no desktop: no approval window, so what needs it is refused.

Check: the same as 8a, on Ubuntu and on NixOS, also over SSH without a desktop.

**9b. App**
- GPUI with the features `x11` and `wayland`; a Vulkan driver is needed. Try both, with GNOME and KDE, and with fractional scaling.
- No docked terminal: Wayland does not let a program place the windows of another.
- Drag and drop and copy/paste with the file managers (`text/uri-list`).

Check: the same as 8b, on X11 and on Wayland.

**9c. Distribution**
- A `.tar.gz` and a `.deb` first; AppImage, Flatpak and a Nix package only if asked for. Flatpak isolates the program from `ssh`, Docker and the terminals, so it is the least suitable.
- Built on the oldest Ubuntu supported, for `glibc`; `x86_64` first, `aarch64` if it is only one more target. `ubuntu-latest` in the CI.

Check: it installs and starts on a clean Ubuntu.

## Added features

Approved on 28/12/2026. Each is completed in the phase shown.

| Feature | Origin | Phase |
|---|---|---|
| Export hosts to a file included by `~/.ssh/config`, to use them in VS Code, JetBrains and `scp` too | New | 1 |
| Notes and tags | XPipe | 1 |
| Production protection: colour, confirmation for destructive actions, read-only MCP | New | 2 |
| Live logs of containers, pods and `journald`, with a filter | New | 3 |
| Vault clean-up: terminated instances, duplicates, hosts that have not answered for a long time, with a preview | New | 3 |
| Find the repository of a container by itself (OCI and Compose labels, or `git remote` in the folder) and compare the running commit with the local clone | New | 5 |
| Project icon from GitHub, GitLab or favicon | New | 5 |
| Open environment: one command starts a project's tunnels, shell, IDE and browser together | New | 5 |
| Command on several hosts, with results side by side | XPipe | 5 |

**Later**

- From XPipe: connection templates, `shellgate://` URLs, SSH certificates through Vault/OpenBao, key generation and distribution, network scan, Wake-on-LAN, multiplexers.
- New: comparison of files and folders between two hosts, opening a database in DataGrip through a tunnel, warning about secrets saved in the personal vault.

## What is left out

| Feature | When to reconsider it |
|---|---|
| Portainer | If an environment that cannot be reached over SSH is needed: Docker, Compose and Swarm cover the rest |
| Built-in terminal emulator | If the docked Windows Terminal really limits the flow |
| Built-in RDP and VNC | Never as clients of our own; at most `mstsc` is started in a tunnel |
| Docked terminal on macOS and Linux | If separate windows really limit the flow |
| Proxmox, Hyper-V, KVM, VMware, LXD, Podman, Hetzner | One at a time, when one is used |
| Tailscale, Netbird, Teleport, WireGuard | If the system CLI is not enough |
| XPipe vaults with a user passphrase or roles | If the format becomes public |
| SSH agent that keeps keys | If the existing ones are not enough |
| Other preconfigured terminals and editors | A customisable command is enough |
| Plugins, themes, other languages | Not planned |

## Risks

1. **Quoting between nested shells.** It is the part XPipe keeps closed. Linux/POSIX remotes first; remote Windows hosts left out at the start.
2. **GPUI changes often.** Pinned versions, deliberate updates, logic outside the interface.
3. **XPipe vault format.** It can change at every version, as in 24. Round-trip trials on a fake vault, and read-only for versions not tried.
4. **1Password agent.** Shellgate can show the fault, not repair it.

## Decided

- Name: Shellgate. Trademarks not checked.
- Components: `gpui-winui`.
- EC2 over SSH, and over SSM where already configured.
- Windows only until phase 7; macOS is phase 8, Linux may follow as phase 9.
- The team vault holds names of identities, never secrets.
- Shellgate uses the SSH agent already in use, it does not include one.
