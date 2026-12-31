//! The terminals that Shellgate can open: those that XPipe supports on Windows, without the ones that need an SSH
//! server on this PC (MobaXterm, SecureCRT and Xshell), and those of macOS.

#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use serde::{Deserialize, Serialize};

#[cfg(windows)]
use crate::ide::encode;
#[cfg(not(windows))]
use crate::{ide, quote};
use crate::{paths, terminal::TerminalError, workspace::Settings};

/// Color of the tabs of production systems.
#[cfg(windows)]
const PRODUCTION_TAB: &str = "#C42B1C";
#[cfg(windows)]
const CREATE_NEW_CONSOLE: u32 = 0x10;
/// Where the script goes in the command of the user, as in XPipe.
const PLACE: &str = "$CMD";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Terminal {
    #[cfg_attr(windows, default)]
    WindowsTerminal,
    /// Terminal.app.
    #[cfg_attr(not(windows), default)]
    MacTerminal,
    ITerm,
    Ghostty,
    WezTerm,
    Alacritty,
    Tabby,
    Warp,
    Wave,
    /// A window of the default console of Windows.
    Console,
    /// [`Settings::terminal_command`].
    Custom,
}

/// The terminal that the user has chosen, and the window to use if it is Windows Terminal.
pub struct Opener {
    terminal: Terminal,
    custom: String,
    #[cfg_attr(not(windows), expect(dead_code, reason = "only Windows Terminal has named windows"))]
    window: String,
}

/// The terminals that can be chosen on this Mac.
// shortcut: no Warp, which has no documented way to run a command; until then there is the custom command.
#[cfg(not(windows))]
pub fn terminals() -> Vec<Terminal> {
    use Terminal::*;
    let all = [MacTerminal, ITerm, Ghostty, WezTerm, Alacritty, Tabby, Custom];
    all.into_iter().filter(|t| *t == Custom || t.program().is_some()).collect()
}

/// The terminals that can be chosen on this PC.
#[cfg(windows)]
pub fn terminals() -> Vec<Terminal> {
    use Terminal::*;
    let all = [WindowsTerminal, WezTerm, Alacritty, Tabby, Warp, Wave, Console, Custom];
    all.into_iter().filter(|t| matches!(t, WindowsTerminal | Console | Custom) || t.program().is_some()).collect()
}

impl Terminal {
    pub fn name(self) -> &'static str {
        match self {
            Self::WindowsTerminal => "Windows Terminal",
            Self::MacTerminal => "Terminal",
            Self::ITerm => "iTerm",
            Self::Ghostty => "Ghostty",
            Self::WezTerm => "WezTerm",
            Self::Alacritty => "Alacritty",
            Self::Tabby => "Tabby",
            Self::Warp => "Warp",
            Self::Wave => "Wave",
            Self::Console => "Console",
            Self::Custom => "Custom",
        }
    }

    /// The application, or the program inside it for those that take a command.
    #[cfg(not(windows))]
    fn program(self) -> Option<PathBuf> {
        let inside = |program: &str| Some(ide::application(self.name())?.join("Contents/MacOS").join(program));
        match self {
            Self::MacTerminal | Self::ITerm | Self::Ghostty => ide::application(self.name()),
            Self::WezTerm => inside("wezterm"),
            Self::Alacritty => inside("alacritty"),
            Self::Tabby => inside("Tabby"),
            Self::WindowsTerminal | Self::Warp | Self::Wave | Self::Console | Self::Custom => None,
        }
        .filter(|p| p.exists())
    }

    // ponytail: only the usual folders and the PATH; for a terminal installed elsewhere there is the custom command.
    #[cfg(windows)]
    fn program(self) -> Option<PathBuf> {
        let in_folder = |base: &str, program: &str| {
            Some(PathBuf::from(std::env::var_os(base)?).join(program)).filter(|p| p.is_file())
        };
        let in_path = |program: &str| {
            let path = std::env::var_os("PATH")?;
            std::env::split_paths(&path).filter(|d| d.is_absolute()).map(|d| d.join(program)).find(|p| p.is_file())
        };
        match self {
            Self::WezTerm => {
                in_folder("ProgramFiles", r"WezTerm\wezterm-gui.exe").or_else(|| in_path("wezterm-gui.exe"))
            }
            Self::Alacritty => {
                in_folder("ProgramFiles", r"Alacritty\alacritty.exe").or_else(|| in_path("alacritty.exe"))
            }
            Self::Tabby => in_folder("LOCALAPPDATA", r"Programs\Tabby\Tabby.exe")
                .or_else(|| in_folder("ProgramFiles", r"Tabby\Tabby.exe")),
            Self::Warp => in_folder("LOCALAPPDATA", r"Programs\Warp\warp.exe")
                .or_else(|| in_folder("ProgramFiles", r"Warp\warp.exe")),
            // Its `wsh` works only for the programs started from Wave.
            Self::Wave => std::env::var_os("WAVETERM_JWT").and_then(|_| in_path("wsh.exe")),
            Self::WindowsTerminal | Self::MacTerminal | Self::ITerm | Self::Ghostty | Self::Console | Self::Custom => {
                None
            }
        }
    }
}

impl Settings {
    /// The chosen terminal. `window` is the name of a window of Windows Terminal; the others do not use it.
    pub fn opener(&self, window: &str) -> Opener {
        Opener { terminal: self.terminal, custom: self.terminal_command.clone(), window: window.into() }
    }
}

impl Opener {
    /// Runs `argv`, always a command of `shellgate`, in a new tab or window.
    pub(crate) fn open(&self, title: &str, production: bool, argv: &[String]) -> Result<(), TerminalError> {
        let mut command = self.command(title, production, argv)?;
        let program = command.get_program().to_string_lossy().into_owned();
        command.spawn().map(drop).map_err(|source| TerminalError::Start { program, source })
    }

    /// Neither the title nor the color of production: the terminals of macOS do not take them in the same way.
    #[cfg(not(windows))]
    fn command(&self, title: &str, _: bool, argv: &[String]) -> Result<Command, TerminalError> {
        let installed = || self.terminal.program().ok_or(TerminalError::Missing(self.terminal.name()));
        let mut command = Command::new(ide::OPEN);
        match self.terminal {
            Terminal::MacTerminal | Terminal::ITerm => {
                command.arg("-a").arg(installed()?).arg(write_script(argv)?);
            }
            Terminal::Ghostty => {
                command.arg("-na").arg(installed()?).args(["--args", "-e"]).arg(write_script(argv)?);
            }
            Terminal::WezTerm => {
                command = Command::new(installed()?);
                command.args(["start", "--"]).args(argv);
            }
            Terminal::Alacritty => {
                command = Command::new(installed()?);
                command.arg(format!("--title={title}")).arg("-e").args(argv);
            }
            Terminal::Tabby => {
                command = Command::new(installed()?);
                command.arg("run").arg(write_script(argv)?);
            }
            Terminal::Custom => {
                let (program, arguments) = custom(&self.custom).ok_or(TerminalError::NoCommand)?;
                let script = quote::quote(&write_script(argv)?.to_string_lossy());
                command = Command::new("/bin/sh");
                command.arg("-c").arg(format!("exec {} {}", quote::quote(program), arguments.replace(PLACE, &script)));
            }
            Terminal::WindowsTerminal | Terminal::Warp | Terminal::Wave | Terminal::Console => {
                return Err(TerminalError::Missing(self.terminal.name()));
            }
        }
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        Ok(command)
    }

    #[cfg(windows)]
    fn command(&self, title: &str, production: bool, argv: &[String]) -> Result<Command, TerminalError> {
        let (program, arguments) = argv.split_first().expect("there is always a program");
        let installed = || self.terminal.program().ok_or(TerminalError::Missing(self.terminal.name()));
        let mut command = match self.terminal {
            Terminal::WindowsTerminal => {
                let mut command = Command::new("wt.exe");
                command.args(["-w", &self.window, "new-tab", "--title", &escape(title)]);
                if production {
                    command.args(["--tabColor", PRODUCTION_TAB]);
                }
                command.args(argv.iter().map(|a| escape(a)));
                return Ok(command);
            }
            Terminal::Console => {
                let mut command = Command::new(program);
                // The new console has its own input and output, not those of this program.
                command.args(arguments).creation_flags(CREATE_NEW_CONSOLE).inherit_handles(false);
                return Ok(command);
            }
            Terminal::WezTerm => {
                let mut command = Command::new(installed()?);
                command.args(["start", "--"]).args(argv);
                command
            }
            Terminal::Wave => {
                let mut command = Command::new(installed()?);
                command.args(["run", "--forceexit", "--delay", "0", "--"]).args(argv);
                command
            }
            Terminal::Alacritty => {
                let mut command = Command::new(installed()?);
                let script = write_script(argv)?;
                // It does not quote what it runs, so it gets a name without spaces, in its folder.
                command.arg(format!("--title={title}")).arg("--working-directory").args(script.parent());
                command.args(["-e", "cmd.exe", "/c"]).args(script.file_name());
                command
            }
            Terminal::Tabby => {
                let mut command = Command::new(installed()?);
                command.arg("run").arg(write_script(argv)?);
                command
            }
            Terminal::Warp => {
                let mut command = Command::new(installed()?);
                command.arg(format!("warp://action/new_tab?path={}", encode(&write_script(argv)?.to_string_lossy())));
                command
            }
            Terminal::Custom => {
                let (program, arguments) = custom(&self.custom).ok_or(TerminalError::NoCommand)?;
                let mut command = Command::new(program);
                let script = format!("\"{}\"", write_script(argv)?.display());
                command.raw_arg(arguments.replace(PLACE, &script));
                command
            }
            Terminal::MacTerminal | Terminal::ITerm | Terminal::Ghostty => {
                return Err(TerminalError::Missing(self.terminal.name()));
            }
        };
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        Ok(command)
    }
}

/// The program and the arguments, which have [`PLACE`] without quotes.
fn custom(command: &str) -> Option<(&str, String)> {
    let command = command.trim();
    let (program, arguments) = match command.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"')?,
        None => command.split_once(' ').unwrap_or((command, "")),
    };
    if program.is_empty() {
        return None;
    }
    let arguments = arguments.trim().replace(&format!("\"{PLACE}\""), PLACE);
    Some((program, if arguments.contains(PLACE) { arguments } else { format!("{arguments} {PLACE}") }))
}

/// Terminal.app and iTerm run the files with this extension.
const SCRIPT: &str = if cfg!(windows) { "cmd" } else { "command" };

/// A script for the terminals that do not take a command with its arguments. Its name comes from its text: the same
/// connection has always the same one, and two that open together do not change each other's.
fn write_script(argv: &[String]) -> Result<PathBuf, TerminalError> {
    let text = script(argv)?;
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    let path = folder()?.join(format!("{:016x}.{SCRIPT}", hasher.finish()));
    paths::write_atomic(&path, &text)?;
    #[cfg(not(windows))]
    std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o700))
        .map_err(|source| paths::PathsError::Write { path: path.clone(), source })?;
    Ok(path)
}

fn folder() -> Result<PathBuf, TerminalError> {
    Ok(paths::cache_dir()?.join(Path::new("terminals")))
}

#[cfg(not(windows))]
fn script(argv: &[String]) -> Result<String, TerminalError> {
    match argv.iter().find(|a| a.contains(char::is_control)) {
        Some(bad) => Err(TerminalError::Unsafe(bad.escape_debug().to_string())),
        None => Ok(format!("#!/bin/sh\nexec {}\n", quote::join(argv))),
    }
}

#[cfg(windows)]
fn script(argv: &[String]) -> Result<String, TerminalError> {
    let words = argv.iter().map(|a| batch(a)).collect::<Result<Vec<_>, _>>()?;
    Ok(format!("@echo off\r\n\"%SystemRoot%\\System32\\chcp.com\" 65001 >nul\r\n{}\r\n", words.join(" ")))
}

/// Between quotes `cmd` only expands `%`. A quote would end them, and there is no safe way to write it.
#[cfg(windows)]
fn batch(argument: &str) -> Result<String, TerminalError> {
    if argument.contains(|c: char| c == '"' || c.is_control()) {
        return Err(TerminalError::Unsafe(argument.escape_debug().to_string()));
    }
    // Those at the end would escape the quote for the program.
    let slashes = argument.len() - argument.trim_end_matches('\\').len();
    Ok(format!("\"{}{}\"", argument.replace('%', "%%"), r"\".repeat(slashes)))
}

/// Windows Terminal splits its arguments at every semicolon.
#[cfg(windows)]
fn escape(argument: &str) -> String {
    argument.replace(';', r"\;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(windows))]
    #[test]
    fn a_script_gives_the_arguments_as_they_are() {
        let hostile = ["a b", "$HOME", "x&echo y", "`id`;$(id)", r"C:\end\", "it's", "\"q\"", "però", "", "-n"];
        let mut argv: Vec<String> = ["/usr/bin/printf", "%s\\n"].map(String::from).into();
        argv.extend(hostile.map(String::from));
        let output = Command::new("/bin/sh").arg("-c").arg(script(&argv).unwrap()).output().unwrap();
        assert_eq!(String::from_utf8(output.stdout).unwrap().lines().collect::<Vec<_>>(), hostile);
        assert!(matches!(script(&["a\nid".into()]), Err(TerminalError::Unsafe(_))));
    }

    #[cfg(not(windows))]
    #[test]
    fn terminals_of_macos_take_a_script() {
        use std::os::unix::fs::PermissionsExt;
        let argv = ["/a b/shellgate", "exec", "x;y"].map(String::from);
        let command = Settings::default().opener("0").command("x", true, &argv).unwrap();
        let arguments: Vec<_> = command.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(command.get_program() == ide::OPEN && arguments[1].ends_with("/Terminal.app"));
        let file = std::fs::metadata(&arguments[2]).unwrap();
        assert!(arguments[2].ends_with(".command") && file.permissions().mode() & 0o777 == 0o700);
        let custom = Settings {
            terminal: Terminal::Custom,
            terminal_command: "/bin/cat \"$CMD\"".into(),
            ..Settings::default()
        };
        let mut command = custom.opener("0").command("x", false, &argv).unwrap();
        let output = command.stdout(Stdio::piped()).spawn().unwrap().wait_with_output().unwrap();
        assert_eq!(output.stdout, b"#!/bin/sh\nexec '/a b/shellgate' 'exec' 'x;y'\n");
    }

    #[cfg(windows)]
    #[test]
    fn a_script_gives_the_arguments_as_they_are() {
        let dir = tempfile::tempdir().unwrap();
        let hostile = ["a b", "%PATH%", "x&echo y", "^|<>()", r"C:\end\", "!v!", "però", "", "a;b"];
        // PowerShell reads its command line like any other program, and says what it got.
        let probe = dir.path().join("probe.ps1");
        std::fs::write(&probe, "[IO.File]::WriteAllLines($env:PROBE_OUT, [string[]]$args)").unwrap();
        let powershell =
            format!(r"{}\System32\WindowsPowerShell\v1.0\powershell.exe", std::env::var("SystemRoot").unwrap());
        let mut argv: Vec<String> =
            [&powershell, "-NoProfile", "-ExecutionPolicy", "Bypass", "-File"].map(String::from).into();
        argv.push(probe.to_string_lossy().into_owned());
        argv.extend(hostile.map(String::from));
        let (file, out) = (dir.path().join("run.cmd"), dir.path().join("out.txt"));
        std::fs::write(&file, script(&argv).unwrap()).unwrap();
        let status = Command::new("cmd.exe").arg("/c").arg(&file).env("PROBE_OUT", &out).status().unwrap();
        assert!(status.success());
        let got = std::fs::read_to_string(&out).unwrap();
        assert_eq!(got.lines().collect::<Vec<_>>(), hostile);
    }

    #[cfg(windows)]
    #[test]
    fn a_script_refuses_what_it_cannot_quote() {
        for bad in ["a\"&calc", "a\r\ncalc", "\0"] {
            assert!(matches!(script(&[bad.into()]), Err(TerminalError::Unsafe(_))));
        }
    }

    #[test]
    fn a_custom_command_takes_the_script() {
        assert_eq!(custom("term -e $CMD"), Some(("term", "-e $CMD".into())));
        assert_eq!(custom(r#""C:\My Term\t.exe" -e "$CMD" -x"#), Some((r"C:\My Term\t.exe", "-e $CMD -x".into())));
        assert_eq!(custom(" term "), Some(("term", " $CMD".into())));
        assert_eq!(custom("  "), None);
        assert_eq!(custom(r#""term"#), None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_terminal_does_not_split_a_name() {
        let opener = Settings::default().opener("0");
        let command = opener.command("a;b", true, &["shellgate.exe".into(), "exec".into(), "x;y".into()]).unwrap();
        let expected =
            ["-w", "0", "new-tab", "--title", r"a\;b", "--tabColor", PRODUCTION_TAB, "shellgate.exe", "exec", r"x\;y"];
        assert_eq!(command.get_program(), "wt.exe");
        assert_eq!(command.get_args().collect::<Vec<_>>(), expected);
    }

    #[cfg(windows)]
    #[test]
    fn a_console_has_its_own_input_and_output() {
        let dir = tempfile::tempdir().unwrap();
        let (file, out) = (dir.path().join("console.ps1"), dir.path().join("out.txt"));
        let text = "\"$([Console]::IsInputRedirected) $([Console]::IsOutputRedirected)\" | Set-Content $args[0]";
        std::fs::write(&file, text).unwrap();
        let settings = Settings { terminal: Terminal::Console, ..Settings::default() };
        let mut argv: Vec<String> =
            ["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File"].map(String::from).into();
        argv.extend([&file, &out].map(|p| p.to_string_lossy().into_owned()));
        let mut command = settings.opener("0").command("x", false, &argv).unwrap();
        assert!(command.status().unwrap().success());
        assert_eq!(std::fs::read_to_string(&out).unwrap().trim(), "False False");
    }
}
