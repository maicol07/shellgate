# Shellgate

Desktop hub to open shells and files on nested remote systems, compatible with XPipe v24+ vaults. The plan, with its phases and decisions, is in `docs/PLAN.md`.

- `crates/core`: vault, paths, SSH configuration, process launching. No GPUI code.
- `crates/cli`: the `shellgate` executable: CLI, `manage.rs` (identities, categories and services), `tui/` (ratatui) and `mcp.rs` (rmcp).
- `crates/app`: the `shellgate-app` executable, GPUI with `gpui-winui`. Texts are in English inside `tr!`, translated in `locales/it.yml` (a test checks that none is missing); the CLI and core messages are only in English. `hub.rs` has the state and the list, `pages/` what else the window shows, `platform/` what goes straight to the system, `widgets.rs` the pieces that the pages share.

## Rules

- Never write in `~/.xpipe`: only the workspace's git clone, or its vault without a repository (`vault::create`), is changed, under `%LOCALAPPDATA%\shellgate\vaults`, or `~/Library/Application Support/shellgate/vaults` on macOS.
- What XPipe has goes in its own fields; what only Shellgate has goes in `shellgate/*.json` of the vault, which XPipe leaves as it is, never as new fields in the files of XPipe.
- Vault JSON is written only with `json::to_string`, starting from the file that was read: XPipe and Shellgate must produce the same bytes.
- A vault may have no `.git` (`sync::is_repository`): its lock is next to it, `sync` does nothing, and `connect` prepares the repository aside, so that a failure leaves the vault as it was.
- New versions of the format: try them with XPipe, then raise `NEWEST_WRITABLE` in `vault.rs`.
- Folders (`paths.rs`): on macOS what must not be lost goes in `local_dir`, never in `cache_dir`, which the system may empty. The file for `ssh -F` stays in `Caches`: for a gateway `ssh` repeats its path without quotes, and "Application Support" has a space.
- Processes that can hang (network, agents) go through `process::run`, with a time limit. Outside Windows each has a group of its own (`process::hide`), which `stop_tree` ends.
- Every vault value is untrusted input: it goes through `ssh_config::is_safe`, or a stricter check, before it reaches a command or a configuration file.
- A reference between entries goes through `Catalog::refer`, which prevents the use of those of another vault.
- AWS, Kubernetes and Docker are queried only when the user asks, or has asked before: they may request an approval. A refresh that needs AWS goes through `sso::sign_in` first, so that profiles with the same SSO session open one page only. The automatic refresh (`Hub::refresh_old`) asks only the sources that have already answered once, and stops at the first error.
- The key of a server is always checked by `ssh`. For an EC2 the keys that the user accepted for its other public names are accepted too (`Host::known_keys`), never those of its private address.
- Metrics (`metrics.rs`) are read only while the overview of a tab is shown, and for a minute after, over one connection. They start by themselves only over SSH and WSL (`Meter::is_on_request`), and only if the setting allows it. In the TUI (`usage.rs`) they start only when the user asks, and end with their window.
- What is not supported is refused with a `ResolveError`, never ignored.
- Remote quoting goes only through `quote.rs`, and must hold for POSIX shells and `fish`.
- Files are written only with `copy_file` and `copy_dir`: temporary file, version check, then rename. Never straight onto the original.
- Names that come from other systems become a destination only through `Files::place`, never through `join`.
- A repository address goes through `Repository::parse`: only HTTP and SSH, never passwords. Other forms can run programs.
- A vault script starts only after the user has seen its text, cleaned by `visible`; the approval is for that text (`Script::digest`), not for the entry.
- A tunnel listens only on `127.0.0.1` and must not outlive the program, even if it is killed: a job on Windows, `process::supervised` on macOS.
- An icon (connection, category, service or identity) is downloaded, or read from a file, only when the user picks it; the image goes in the vault, never an address to contact. The exception are the logos of the sites (`logo.rs`): off by default, looked for only after a refresh or a change of the setting, only for names that pass `is_public_name`, and kept on this PC. Those in the vault go through `icon::load`, which limits their size.
- On macOS `exchange_macos.rs`, `dock_macos.rs` and `menu_bar.rs` take the place of `exchange.rs` and `dock.rs`, with the same functions. The table of the files drags by itself, with what `exchange::writers` gives. Files of other systems are promises when dragged to Finder, and are copied first (`staging.rs`) when put on the clipboard, which has no promises that Finder takes.
- Interface (`ui/`): like `expect` and `actual` of Kotlin. `ui/*.rs` has what a component is, `ui/windows/` how it is with `gpui-winui` and `ui/macos/` how it is with `gpui-component`, or with AppKit in a `NativeView`. The pages use only `crate::ui`, say what they show by its meaning (`Shell`, `Screen`, `SettingsGroup`, `ListGroup`, `Scopes`, `fact`), never how it looks, and never ask which system it is. The two are not meant to look alike: `ui/macos/` follows the layout of the programs of Apple (search in the bar, groups with the title outside, label and value on a line, actions of a row under the mouse, Cancel before Save), `ui/windows/` that of WinUI. On macOS the settings are a window of their own (`SETTINGS_WINDOW`), which draws the same `Hub` and closes with the main one; its panes (`settings::panes`) are in an `NSToolbar` (`ui/macos/toolbar.rs`). Nothing is drawn by hand, but for the glass of the sidebar, which no library has. On macOS no component of WinUI is shown any more: of `gpui-winui` there are only the names of the glyphs, the colours, the answers of the dialogs and the root of the windows. The feature `winui` has the components of Windows on macOS, to see and check them there. SF Symbols are drawn by the system when needed, never shipped.
- A native view (`NativeView`, only on macOS) is under what GPUI draws and is opaque: it needs a container with the colour of what is behind it, and `set_background` with the same one, so what has a background of its own goes in `ui::surface`; what is over it needs `occlude`, or it takes the clicks. It follows a scroll one frame late: never in lists, unless it is the list, as the files (`ui/macos/files.rs`, an `NSTableView`). The container gives the keyboard to its control after `becomeFirstResponder`, not inside it, or AppKit never ends.
- Outside Windows the icons come from `assets/symbols/symbols.ttf`, made by `build.py` there from Fluent UI System Icons: a new glyph goes in its list, and a test checks it. It has the family name of the Windows font, which `gpui-winui` asks for, and an "m", without which GPUI refuses it. On macOS `FontIcon` draws the SF Symbol that `symbol_name` has for the glyph, so a new one goes there too; the font is for those inside the components still of WinUI.
- Shortcuts use `modifiers.secondary(cx)`, which is Cmd on macOS, never `control`.
- Finder starts the app without the `PATH` of the user: `adopt_path` takes it from a login shell, before anything else runs.
- The OLE calls in `exchange.rs`, on Windows only, are never made inside a GPUI `update`: Windows may call the window back.
- Team vaults (`team.rs`): only what `Catalog::publication` allows gets in, and `team::problem` checks it again before every commit and push. A new field that can be shared goes in the preview too. A personal password is never used for a system of a team.
- Categories (`categories.rs`) and services (`services.rs`) follow XPipe: a new category has `sync: true`, or XPipe would take it out of the repository; the default one is never moved or deleted; those of a team are not changed. The default identity of a category (`defaultIdentityStore`) is for the EC2 instances without their own, and the categories inside follow it; one for an AWS profile, which XPipe does not have, comes first (`shellgate/groups.json`). The user that the image tells comes before that of the identity. The `custom` protocol of a service is a command of the vault: it is never run, and only kept as it is.
- Identities (`identities.rs`): what is written is a `syncedIdentity` in the category of XPipe for those; passwords go through `VaultKey::seal`, are never shown again, and are refused when the vault has entries under another key. One that is for some roles only, or whose kind is not known, is kept as it is. Private keys are never copied into a vault: only those that XPipe has put there can be chosen. Those of a team are names, with the id that comes from the name, and optionally a reference to 1Password (`password::is_reference`), never a password: nothing reads it until the user has approved that reference for the systems shown (`Workspace::approve`); a changed one, a new system or another gateway to it (`Host::target`) needs a new approval.
- MCP: an agent sees only the connections in `Catalog::agent_connections` (the choice of the user, or the default of the workspace, which never counts for those of a team); it must not even know that the others exist. Lists and logs are free, everything else goes through `Call::ask` (the `shellgate-app --approve` window, valid for the digest of the request); nothing is changed in production. Every action is recorded before it starts.
- The page of a port follows its service (`Catalog::service_on`), and is guessed only without one.
- The approval of a password shared by a team is for the text just shown: in the CLI it is asked in the terminal, never with an argument.
- TUI: it opens with the focus on the search, where letters are text; keys, buttons, bottom bar, help and menu come from the same `Command`; slow work goes through `App::work`; text from other systems goes through `visible`.
- Shellgate's own folders are readable only by the user (`paths::protect`): OpenSSH refuses a configuration that others can change.
- App: `Hub::selected` is what the details, the project and the ports are about; in a tab it is the system of the tab, or one inside it. An answer that comes late looks for its own tab (`Browser::pane_of`, `Hub::log_of`), not for the one shown.
- Terminals (`opener.rs`) launch `shellgate --workspace <name> exec <id>`, never the real command. Those that do not keep the arguments as they are get a script, quoted only by `batch` on Windows and by `quote.rs` on macOS, where `open -a` runs it. Only Windows Terminal can be docked. MobaXterm, SecureCRT and Xshell are left out: they need an SSH server on this PC.
- `gpui-pre` stays at the exact version required by `gpui-winui`, and `gpui-component`, `gpui-kit-assets` and `native-theme-gpui` at those that accept it.
- Docked terminal (`dock.rs`), on Windows only: a Windows Terminal window named `shellgate-<pid>`, owned by ours and without borders. It covers what GPUI draws, so it has a tab of its own. Calls that wait for the other program (`attach`, `detach`) stay off the thread of the interface; before our window closes it is released, or Windows would close it too.
- `gpui-winui` comes from the branch `combined` of the fork `maicol07/gpui-winui`: version 0.1.0 with the branches `feat/navigation-view-item-offset`, `feat/title-bar-height`, `feat/submenu-transition` (upstream PRs #92, #93 and #95), `feat/tool-tip-fade` and `feat/macos-font-and-cmd`. Never delete `combined`: the build needs it. Drop `[patch.crates-io]` when a release has all of them.
- Tests never touch the folders of the user: those of the executable (`crates/cli/tests/cli.rs`) give it a temporary home, and those of the whole window (`hub.rs`, only on macOS, which has the `test-support` of GPUI) run again in a process that has one (`is_isolated`). Nothing in them may ask for an approval through MCP: it would open a window.

## Commands

    cargo test
    cargo test -- --ignored        # this PC's credential store, and the real vault in SHELLGATE_VAULT, read-only
    cargo clippy --all-targets -- -D warnings      # as the CI does
    cargo clippy --features shellgate-app/winui   # the components of Windows, from macOS
    cargo run -p shellgate -- ls
    cargo build && target/debug/shellgate-app.exe
    ./dev.ps1                      # the app with hot reload: Windows, and a corrected dx, dx-fixed, in the PATH
    installer/build.ps1            # installer in target/installer, with Inno Setup
    installer/build.sh             # disk image in target/installer, on macOS

`shellgate-app` looks for `shellgate.exe` (`shellgate` on macOS) in its own folder: build the whole workspace. `SHELLGATE_VAULT` points to a different vault.
