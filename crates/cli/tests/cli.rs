//! The `shellgate` executable as the user runs it, each time on a PC of its own: a temporary home folder.

use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use serde_json::{Value, json};
use tempfile::TempDir;

struct Pc(TempDir);

struct Done {
    ok: bool,
    out: String,
    err: String,
}

impl Pc {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    /// A PC with a local vault, and this PC among its connections.
    fn with_vault() -> Self {
        let pc = Self::new();
        pc.ok(&["workspace", "create", "Work"]);
        pc.entry("here", &json!({"name": "Here", "tags": []}), &json!({"type": "local"}));
        pc.entry("web", &json!({"name": "Web", "tags": ["prod"]}), &ssh("web.example"));
        pc
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_shellgate"));
        let home = self.0.path();
        command.args(args).current_dir(home).stdin(Stdio::null()).env_remove("SHELLGATE_VAULT");
        for name in ["HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA"] {
            command.env(name, home);
        }
        for name in ["AUTHOR", "COMMITTER"] {
            command.env(format!("GIT_{name}_NAME"), "Test").env(format!("GIT_{name}_EMAIL"), "test@example.com");
        }
        command
    }

    fn run(&self, args: &[&str]) -> Done {
        let output = self.command(args).output().unwrap();
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap().replace("\r\n", "\n");
        Done { ok: output.status.success(), out: text(output.stdout), err: text(output.stderr) }
    }

    fn ok(&self, args: &[&str]) -> String {
        let Done { ok, out, err } = self.run(args);
        assert!(ok, "{args:?} failed\n{out}\n{err}");
        out
    }

    /// Runs what must be refused, for the reason `why`.
    fn refused(&self, args: &[&str], why: &str) {
        let Done { ok, out, err } = self.run(args);
        assert!(!ok && err.contains(why), "{args:?} was not refused because of \"{why}\"\n{out}\n{err}");
    }

    /// The only vault of the PC.
    fn vault(&self) -> PathBuf {
        let data = if cfg!(windows) { "shellgate" } else { "Library/Application Support/shellgate" };
        let vaults = std::fs::read_dir(self.0.path().join(data).join("vaults")).unwrap();
        let dirs: Vec<PathBuf> =
            vaults.map(|v| v.unwrap().path()).filter(|v| v.join("vaultversion").exists()).collect();
        assert_eq!(dirs.len(), 1, "{dirs:?}");
        dirs[0].clone()
    }

    fn entry(&self, id: &str, entry: &Value, store: &Value) {
        let vault = self.vault();
        let dir = vault.join("stores").join(id);
        std::fs::create_dir_all(&dir).unwrap();
        let mut entry = entry.clone();
        // A new vault has the default category only.
        let category = std::fs::read_dir(vault.join("categories")).unwrap().next().unwrap().unwrap().file_name();
        entry["categoryUuid"] = json!(category.to_str().unwrap());
        std::fs::write(dir.join("entry.json"), entry.to_string()).unwrap();
        std::fs::write(dir.join("store.json"), store.to_string()).unwrap();
    }

    fn store(&self, id: &str) -> Value {
        read(&self.vault().join("stores").join(id).join("store.json"))
    }

    fn items(&self) -> Vec<Value> {
        serde_json::from_str(&self.ok(&["ls", "--json"])).unwrap()
    }
}

fn read(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn ssh(host: &str) -> Value {
    json!({"type": "ssh", "host": host, "port": 22})
}

/// An empty repository that several PCs can reach.
fn remote(dir: &TempDir) -> String {
    let path = dir.path().join("remote.git");
    let made = Command::new("git").args(["init", "-q", "--bare", "-b", "master"]).arg(&path).status().unwrap();
    assert!(made.success());
    path.to_string_lossy().into_owned()
}

#[test]
fn workspaces_are_created_and_chosen() {
    let pc = Pc::new();
    pc.ok(&["workspace", "create", "Work"]);
    pc.refused(&["workspace", "create", "work"], "already a workspace");
    assert!(pc.ok(&["workspace"]).contains("* Work"));
    pc.ok(&["workspace", "use", "xpipe"]);
    assert!(pc.ok(&["workspace"]).contains("* XPipe"));
    pc.refused(&["workspace", "use", "Other"], "no workspace called \"Other\"");
    assert_eq!(pc.ok(&["--workspace", "Work", "ls", "--json"]).trim(), "[]");
}

#[test]
fn the_list_can_be_filtered() {
    let pc = Pc::with_vault();
    let names = |items: Vec<Value>| items.iter().map(|i| i["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let mut all = names(pc.items());
    all.sort();
    assert_eq!(all, ["Here", "Web"]);
    let found = pc.ok(&["ls", "PROD"]);
    assert!(found.contains("Web") && !found.contains("Here"), "{found}");
    pc.refused(&["exec", "nothing"], "nothing");
}

#[test]
fn a_vault_on_the_command_line_is_read_only() {
    let pc = Pc::with_vault();
    let vault = pc.vault();
    let vault = vault.to_str().unwrap();
    assert!(pc.ok(&["--vault", vault, "ls"]).contains("Web"));
    assert!(!pc.run(&["--vault", vault, "service", "add", "Web", "Site", "80"]).ok);
    pc.refused(&["--vault", vault, "sync"], "no repository");
}

#[test]
fn the_interface_needs_a_terminal() {
    Pc::with_vault().refused(&[], "needs a terminal");
}

#[test]
fn categories_are_managed() {
    let pc = Pc::with_vault();
    let id = pc.ok(&["category", "add", "Servers"]);
    pc.ok(&["category", "add", "Inner", "--in", "Servers"]);
    pc.ok(&["category", "edit", "Inner", "--name", "Inside"]);
    assert!(pc.ok(&["category"]).contains("Servers / Inside"));
    pc.refused(&["category", "edit", "Servers", "--in", "Inside"], "inside itself");

    pc.ok(&["category", "move", "Web", "Servers"]);
    let entry = || read(&pc.vault().join("stores/web/entry.json"));
    assert_eq!(entry()["categoryUuid"], id.trim());
    // What was in it is not lost.
    pc.ok(&["category", "delete", "Servers"]);
    assert_ne!(entry()["categoryUuid"], id.trim());
    let left = pc.ok(&["category"]);
    assert!(left.contains("Inside") && !left.contains("Servers"), "{left}");
}

#[test]
fn services_are_managed() {
    let pc = Pc::with_vault();
    pc.ok(&["service", "add", "Web", "Site", "8080", "--protocol", "http", "--path", "/login"]);
    assert!(pc.ok(&["service", "list", "Web"]).contains("8080  Site  http /login"));
    pc.refused(&["service", "edit", "Web", "Site", "--protocol", "none", "--path", "/x"], "have a path");
    pc.ok(&["service", "edit", "Web", "Site", "--port", "8443", "--protocol", "https"]);
    assert!(pc.ok(&["service", "list", "Web"]).contains("8443  Site  https /login"));
    pc.ok(&["service", "delete", "Web", "Site"]);
    assert_eq!(pc.ok(&["service", "list", "Web"]), "");
}

#[test]
fn identities_are_managed() {
    let pc = Pc::with_vault();
    let id = pc.ok(&["identity", "add", "Admin", "--user", "root", "--key", "agent"]);
    let listed = pc.ok(&["identity"]);
    assert!(listed.contains("Admin") && listed.contains("root"), "{listed}");
    pc.ok(&["identity", "edit", "Admin", "--name", "Boss"]);

    let mut store = ssh("web.example");
    store["identity"] = json!({"type": "ref", "ref": id.trim()});
    pc.entry("web", &json!({"name": "Web"}), &store);
    pc.refused(&["identity", "delete", "Boss"], "Web");
    pc.entry("web", &json!({"name": "Web"}), &ssh("web.example"));
    pc.ok(&["identity", "delete", "Boss"]);
    assert_eq!(pc.ok(&["identity"]), "");
}

#[test]
fn files_are_copied_but_never_replaced_by_mistake() {
    let pc = Pc::with_vault();
    let home = pc.0.path();
    std::fs::write(home.join("a.txt"), "new").unwrap();
    std::fs::write(home.join("b.txt"), "old").unwrap();
    assert!(!pc.run(&["cp", "a.txt", "b.txt"]).ok);
    assert_eq!(std::fs::read_to_string(home.join("b.txt")).unwrap(), "old");
    pc.ok(&["cp", "--force", "a.txt", "b.txt"]);
    assert_eq!(std::fs::read_to_string(home.join("b.txt")).unwrap(), "new");

    std::fs::create_dir_all(home.join("from/inner")).unwrap();
    std::fs::create_dir(home.join("to")).unwrap();
    std::fs::write(home.join("from/inner/c.txt"), "c").unwrap();
    pc.ok(&["cp", "-r", "from", "to"]);
    assert_eq!(std::fs::read_to_string(home.join("to/from/inner/c.txt")).unwrap(), "c");
    assert!(pc.ok(&["dir", "to/from"]).contains("inner/"));
}

/// The shell of this PC is another one on Windows.
#[cfg(not(windows))]
#[test]
fn commands_and_scripts_run() {
    let pc = Pc::with_vault();
    assert_eq!(pc.ok(&["exec", "Here", "--", "echo", "a  b"]), "a  b\n");
    let code = pc.command(&["exec", "Here", "--", "sh", "-c", "exit 7"]).status().unwrap().code();
    assert_eq!(code, Some(7));
    assert!(pc.ok(&["each", "Here", "--", "echo", "hello"]).contains("── Here\nhello"));
    pc.refused(&["each", "Here", "Web", "--", "true"], "production systems: Web");

    let text = json!({"type": "inPlace", "text": "echo from the script"});
    let script = json!({"type": "script", "runnableScript": true, "textSource": text});
    pc.entry("script", &json!({"name": "Hello"}), &script);
    assert!(pc.ok(&["run"]).contains("Hello"));
    pc.refused(&["run", "Hello", "Here"], "add --yes");
    pc.refused(&["run", "Hello", "Here", "--approved", "0"], "has changed");
    assert_eq!(pc.ok(&["run", "Hello", "Here", "--yes"]), "from the script\n");
}

#[test]
fn two_pcs_share_a_vault() {
    let shared = tempfile::tempdir().unwrap();
    let remote = remote(&shared);
    let (a, b) = (Pc::with_vault(), Pc::new());
    a.refused(&["workspace", "connect", &remote], "--yes");
    a.ok(&["workspace", "connect", &remote, "--yes"]);
    b.ok(&["workspace", "add", "Work", &remote]);
    assert_eq!(b.items().len(), 2);

    // A change goes from one to the other.
    a.ok(&["service", "add", "Web", "Site", "80"]);
    assert!(a.ok(&["sync"]).contains("sent true"));
    assert!(b.ok(&["sync"]).contains("received true"));
    assert!(b.ok(&["service", "list", "Web"]).contains("Site"));

    // The same field on both sides is for the user to choose.
    a.ok(&["service", "edit", "Web", "Site", "--port", "81"]);
    b.ok(&["service", "edit", "Web", "Site", "--port", "82"]);
    a.ok(&["sync"]);
    let asked = b.run(&["sync"]);
    assert!(!asked.ok && asked.out.contains("choose with --prefer"), "{}\n{}", asked.out, asked.err);
    assert!(b.ok(&["service", "list", "Web"]).contains("82"));
    b.ok(&["sync", "--prefer", "remote"]);
    assert!(b.ok(&["service", "list", "Web"]).contains("81"));
}

#[test]
fn a_saved_port_stays_in_the_vault() {
    let pc = Pc::with_vault();
    let store = pc.store("web");
    pc.ok(&["tunnel", "Web", "5432", "--save"]);
    assert!(pc.ok(&["tunnel", "Web"]).contains("5432"));
    assert_eq!(pc.store("web"), store, "the files of XPipe stay as they are");
    pc.ok(&["tunnel", "Web", "5432", "--forget"]);
    assert_eq!(pc.ok(&["tunnel", "Web"]), "");
}

/// Talks to `shellgate mcp` as an agent does, and gives the answers to `calls`.
fn agent(pc: &Pc, calls: &[(&str, Value)]) -> Vec<Value> {
    let mut server = pc.command(&["mcp"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let (mut input, mut output) = (server.stdin.take().unwrap(), BufReader::new(server.stdout.take().unwrap()));
    let mut ask = |id: usize, method: &str, params: Value| {
        writeln!(input, "{}", json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).unwrap();
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        let answer: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(answer["id"], id, "{answer}");
        if id == 0 {
            writeln!(input, "{}", json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).unwrap();
        }
        answer["result"].clone()
    };
    let client = json!({"name": "test", "version": "1"});
    ask(0, "initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": client}));
    let call = |(i, (tool, arguments)): (usize, &(&str, Value))| {
        ask(i + 1, "tools/call", json!({"name": tool, "arguments": arguments}))
    };
    let answers = calls.iter().enumerate().map(call).collect();
    drop(input);
    assert!(server.wait().unwrap().success());
    answers
}

/// Nothing here asks the user: it would open a window of the app.
#[test]
fn agents_see_only_what_is_enabled() {
    let pc = Pc::with_vault();
    let text = |answer: &Value| answer["content"][0]["text"].as_str().unwrap().to_string();
    let run = |name: &str| ("run_command", json!({"connection": name, "command": "true"}));
    let list = || ("list_connections", json!({}));

    let hidden = agent(&pc, &[list(), run("Web")]);
    assert!(hidden.iter().all(|a| a["isError"] == true), "{hidden:?}");
    assert!(!text(&hidden[0]).contains("Web"));

    pc.ok(&["agents", "Web"]);
    let answers = agent(&pc, &[list(), run("Web"), run("Here")]);
    let shown: Vec<Value> = serde_json::from_str(&text(&answers[0])).unwrap();
    assert_eq!(shown.iter().map(|s| &s["name"]).collect::<Vec<_>>(), ["Web"]);
    assert!(!text(&answers[0]).contains("web.example"), "the address is not for the agents");
    assert!(text(&answers[1]).contains("production"));
    assert!(text(&answers[2]).contains("No connection enabled"));
    let log = pc.ok(&["agents"]);
    assert!(log.contains("blocked, production  Web  run_command true"), "{log}");

    pc.ok(&["agents", "Web", "--remove"]);
    assert_eq!(agent(&pc, &[list()])[0]["isError"], true);
}
