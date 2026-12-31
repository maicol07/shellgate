//! The development environments of this PC.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use crate::repo::{Location, RepoError};

/// The IDEs that share the launcher of JetBrains: name and program.
const JETBRAINS: [(&str, &str); 9] = [
    ("Android Studio", "studio64.exe"),
    ("CLion", "clion64.exe"),
    ("GoLand", "goland64.exe"),
    ("IntelliJ IDEA", "idea64.exe"),
    ("PhpStorm", "phpstorm64.exe"),
    ("PyCharm", "pycharm64.exe"),
    ("Rider", "rider64.exe"),
    ("RustRover", "rustrover64.exe"),
    ("WebStorm", "webstorm64.exe"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ide {
    pub name: &'static str,
    program: PathBuf,
}

/// What is installed, by name.
pub fn ides() -> Vec<Ide> {
    let base = |variable: &str, rest: &str| Some(PathBuf::from(std::env::var_os(variable)?).join(rest));
    let programs = base("LOCALAPPDATA", "Programs");
    let mut found = Vec::new();
    let folders = [programs.clone(), base("ProgramFiles", "JetBrains"), base("ProgramFiles", "Android")];
    for folder in folders.iter().flatten().filter_map(|f| std::fs::read_dir(f).ok()).flatten().flatten() {
        let bin = folder.path().join("bin");
        found.extend(JETBRAINS.map(|(name, program)| Ide { name, program: bin.join(program) }));
    }
    for (name, base, rest) in [
        ("OpenIDEA", &programs, r"OpenIDEA\openidea.exe"),
        ("Visual Studio Code", &programs, r"Microsoft VS Code\Code.exe"),
        ("Visual Studio Code", &base("ProgramFiles", ""), r"Microsoft VS Code\Code.exe"),
    ] {
        found.extend(base.iter().map(|b| Ide { name, program: b.join(rest) }));
    }
    found.retain(|ide| ide.program.is_file());
    // The newest version first, as its folder has the higher number.
    found.sort_by(|a, b| a.name.cmp(b.name).then(b.program.cmp(&a.program)));
    found.dedup_by_key(|ide| ide.name);
    found
}

impl Ide {
    pub fn open(&self, location: &Location) -> Result<(), RepoError> {
        let mut command = Command::new(&self.program);
        command.args(self.arguments(location));
        // Otherwise whoever reads the output of this program waits for the IDE to end.
        #[cfg(windows)]
        std::os::windows::process::CommandExt::inherit_handles(&mut command, false);
        let program = self.program.to_string_lossy().into_owned();
        command.spawn().map(drop).map_err(|source| RepoError::Start { program, source })
    }

    /// VS Code runs inside the distribution; the others read its files from Windows.
    fn arguments(&self, location: &Location) -> Vec<PathBuf> {
        match &location.distribution {
            Some(distribution) if self.is_vs_code() => {
                let uri = format!("vscode-remote://wsl+{}{}", encode(distribution), encode(&location.path));
                vec!["--folder-uri".into(), uri.into()]
            }
            _ => vec![location.folder()],
        }
    }

    fn is_vs_code(&self) -> bool {
        self.program.file_name() == Some(Path::new("Code.exe").as_os_str())
    }
}

pub(crate) fn encode(text: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"/._~-".contains(&b);
    text.bytes().map(|b| if plain(b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_a_folder_of_wsl() {
        let location = Location { distribution: Some("NixOS".into()), path: "/home/me/my app".into() };
        let arguments = |program: &str| Ide { name: "", program: program.into() }.arguments(&location);
        let uri = "vscode-remote://wsl+NixOS/home/me/my%20app";
        assert_eq!(arguments(r"C:\x\Code.exe"), [PathBuf::from("--folder-uri"), uri.into()]);
        assert_eq!(arguments(r"C:\x\idea64.exe"), [PathBuf::from(r"\\wsl.localhost\NixOS\home\me\my app")]);
    }
}
