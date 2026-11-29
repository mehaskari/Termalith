//! Unix commands in Termalith's local PowerShell and cmd terminals on
//! Windows (M-015 step A, ADR-046): an installed tool folder is added to
//! the PATH of those terminals only; the system PATH is never changed.
//!
//! Microsoft Coreutils goes before `System32`, as its own installer does
//! (its `find` and `sort` are compatible ports and clashing commands are not
//! linked). Git for Windows and MSYS2 go after it, so Windows' own `find`,
//! `sort` and `more` keep working.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::ShellSpec;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnixToolsKind {
    MicrosoftCoreutils,
    /// Microsoft Coreutils shipped with Termalith (M-015 step B).
    BuiltIn,
    GitForWindows,
    Msys2,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnixTools {
    pub kind: UnixToolsKind,
    /// The folder with `ls.exe` and the other commands.
    pub dir: PathBuf,
}

impl UnixTools {
    pub fn name(&self) -> &'static str {
        match self.kind {
            UnixToolsKind::MicrosoftCoreutils => "Microsoft Coreutils",
            UnixToolsKind::BuiltIn => "Microsoft Coreutils (built in)",
            UnixToolsKind::GitForWindows => "Git for Windows",
            UnixToolsKind::Msys2 => "MSYS2",
        }
    }

    /// Whether the folder goes before Windows' own `System32`.
    pub fn before_system(&self) -> bool {
        matches!(
            self.kind,
            UnixToolsKind::MicrosoftCoreutils | UnixToolsKind::BuiltIn
        )
    }
}

/// Where the tools usually are, best first, from environment values.
pub fn candidates(get: impl Fn(&str) -> Option<OsString>) -> Vec<(UnixToolsKind, PathBuf)> {
    let mut out = Vec::new();
    let mut add = |kind, base: Option<OsString>, rest: &[&str]| {
        if let Some(base) = base.filter(|b| !b.is_empty()) {
            let mut p = PathBuf::from(base);
            for r in rest {
                p.push(r);
            }
            if !out.iter().any(|(_, q)| q == &p) {
                out.push((kind, p));
            }
        }
    };
    use UnixToolsKind::*;
    for pf in ["ProgramW6432", "ProgramFiles"] {
        add(MicrosoftCoreutils, get(pf), &["coreutils", "bin"]);
    }
    for pf in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"] {
        add(GitForWindows, get(pf), &["Git", "usr", "bin"]);
    }
    add(
        GitForWindows,
        get("LOCALAPPDATA"),
        &["Programs", "Git", "usr", "bin"],
    );
    let drive = get("SystemDrive").map(|d| {
        let mut d = d;
        d.push("\\");
        d
    });
    add(Msys2, drive, &["msys64", "usr", "bin"]);
    out
}

/// The first candidate folder that has `ls.exe`.
pub fn find(
    get: impl Fn(&str) -> Option<OsString>,
    is_file: impl Fn(&Path) -> bool,
) -> Option<UnixTools> {
    candidates(get)
        .into_iter()
        .find(|(_, dir)| is_file(&dir.join("ls.exe")))
        .map(|(kind, dir)| UnixTools { kind, dir })
}

/// The installed tools on this computer (Windows only).
pub fn find_installed() -> Option<UnixTools> {
    if !cfg!(windows) {
        return None;
    }
    find(|k| std::env::var_os(k), Path::is_file)
}

/// Which tools to use: an installed Microsoft Coreutils (kept up to date by
/// the user), else the built-in copy, else Git for Windows or MSYS2.
pub fn choose(
    installed: Option<UnixTools>,
    built_in: impl FnOnce() -> Option<UnixTools>,
) -> Option<UnixTools> {
    match installed {
        Some(t) if t.kind == UnixToolsKind::MicrosoftCoreutils => Some(t),
        other => built_in().or(other),
    }
}

/// Makes the built-in Microsoft Coreutils usable: copies `exe` (shipped in
/// the app's resources, read-only) to `dest/coreutils.exe` when it changed,
/// and links every command it lists (`list`, normally `coreutils --list`)
/// as `dest/bin/<name>.exe`. Hard links cost no space; where they fail the
/// command is copied. Returns the folder for the PATH.
pub fn prepare_built_in(
    exe: &Path,
    dest: &Path,
    list: impl FnOnce(&Path) -> std::io::Result<Vec<String>>,
) -> std::io::Result<UnixTools> {
    use std::fs;
    fs::create_dir_all(dest)?;
    let target = dest.join("coreutils.exe");
    let bin = dest.join("bin");
    let source_len = fs::metadata(exe)?.len();
    let fresh = fs::metadata(&target).map(|m| m.len()).ok() != Some(source_len);
    if fresh {
        // Old links point at the old file: start the folder again.
        let _ = fs::remove_dir_all(&bin);
        let tmp = dest.join("coreutils.exe.tmp");
        fs::copy(exe, &tmp)?;
        fs::rename(&tmp, &target)?;
    }
    // Links already made for this copy: nothing to list or link.
    let linked = fs::read_dir(&bin).is_ok_and(|mut d| d.next().is_some());
    if !fresh && linked {
        return Ok(UnixTools {
            kind: UnixToolsKind::BuiltIn,
            dir: bin,
        });
    }
    fs::create_dir_all(&bin)?;
    for name in list(&target)? {
        let name = name.trim();
        // Only plain command names; never paths or the manager.
        if name.is_empty()
            || name == "coreutils-manager"
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            continue;
        }
        let link = bin.join(format!("{name}.exe"));
        if link.exists() {
            continue;
        }
        if fs::hard_link(&target, &link).is_err() {
            fs::copy(&target, &link)?;
        }
    }
    Ok(UnixTools {
        kind: UnixToolsKind::BuiltIn,
        dir: bin,
    })
}

/// The command names a multicall `coreutils.exe` knows (`--list`).
pub fn list_commands(exe: &Path) -> std::io::Result<Vec<String>> {
    let out = std::process::Command::new(exe).arg("--list").output()?;
    if !out.status.success() {
        return Err(std::io::Error::other("coreutils --list failed"));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::to_owned)
        .collect())
}

/// `path` with `dir` added: before the `System32` entry when `before_system`
/// (first if there is none), otherwise at the end. Unchanged when `dir` is
/// already there (compared without case, as Windows does).
pub fn path_with(path: &str, dir: &str, before_system: bool) -> String {
    let same = |a: &str, b: &str| {
        a.trim_end_matches('\\')
            .eq_ignore_ascii_case(b.trim_end_matches('\\'))
    };
    let mut parts: Vec<&str> = path.split(';').filter(|p| !p.is_empty()).collect();
    if parts.iter().any(|p| same(p, dir)) {
        return path.to_owned();
    }
    if before_system {
        let at = parts
            .iter()
            .position(|p| {
                let p = p.to_ascii_lowercase();
                p.trim_end_matches('\\').ends_with("\\system32")
            })
            .unwrap_or(0);
        parts.insert(at, dir);
    } else {
        parts.push(dir);
    }
    parts.join(";")
}

/// PowerShell and cmd get the tools; Git Bash, WSL and others have their own.
pub fn wants_unix_tools(shell: &ShellSpec) -> bool {
    // The program name after the last separator, the same on every system.
    let program = shell
        .program
        .as_os_str()
        .to_string_lossy()
        .to_ascii_lowercase();
    let name = program.rsplit(['\\', '/']).next().unwrap_or("");
    let stem = name.strip_suffix(".exe").unwrap_or(name);
    matches!(stem, "cmd" | "powershell" | "pwsh")
}

/// `shell` with the tools on its PATH (the current PATH as the base).
pub fn with_unix_tools(shell: ShellSpec, tools: &UnixTools) -> ShellSpec {
    let current = std::env::var("PATH")
        .or_else(|_| std::env::var("Path"))
        .unwrap_or_default();
    let dir = tools.dir.to_string_lossy();
    let path = path_with(&current, &dir, tools.before_system());
    shell.env("PATH", path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(k: &str) -> Option<OsString> {
        match k {
            "ProgramFiles" | "ProgramW6432" => Some("C:\\Program Files".into()),
            "ProgramFiles(x86)" => Some("C:\\Program Files (x86)".into()),
            "LOCALAPPDATA" => Some("C:\\Users\\a\\AppData\\Local".into()),
            "SystemDrive" => Some("C:".into()),
            _ => None,
        }
    }

    fn s(p: &Path) -> String {
        p.to_string_lossy().replace('/', "\\")
    }

    #[test]
    fn prefers_microsoft_coreutils_then_git_then_msys2() {
        let c: Vec<String> = candidates(env).iter().map(|(_, p)| s(p)).collect();
        // ProgramW6432 and ProgramFiles are the same folder here.
        assert_eq!(c.len(), 5, "{c:?}");
        assert!(c[0].ends_with("coreutils\\bin"));
        assert!(c[1].contains("Git") && c[1].ends_with("usr\\bin"));
        assert!(c[4].contains("msys64"));
        let found = find(env, |p| s(p).contains("Git") && s(p).ends_with("ls.exe")).unwrap();
        assert_eq!(found.kind, UnixToolsKind::GitForWindows);
        assert!(!found.before_system());
        let ms = find(env, |p| s(p).contains("coreutils")).unwrap();
        assert!(ms.before_system());
        assert_eq!(ms.name(), "Microsoft Coreutils");
        assert!(find(env, |_| false).is_none());
        assert!(candidates(|_| None).is_empty());
    }

    #[test]
    fn installed_microsoft_coreutils_wins_then_built_in_then_git() {
        let tool = |kind| UnixTools {
            kind,
            dir: PathBuf::from("x"),
        };
        let built_in = || Some(tool(UnixToolsKind::BuiltIn));
        let pick = |installed| choose(installed, built_in).map(|t| t.kind);
        use UnixToolsKind::*;
        assert_eq!(
            pick(Some(tool(MicrosoftCoreutils))),
            Some(MicrosoftCoreutils)
        );
        assert_eq!(pick(Some(tool(GitForWindows))), Some(BuiltIn));
        assert_eq!(pick(None), Some(BuiltIn));
        assert_eq!(
            choose(Some(tool(GitForWindows)), || None).map(|t| t.kind),
            Some(GitForWindows)
        );
        assert!(tool(BuiltIn).before_system());
    }

    #[test]
    fn the_built_in_copy_is_prepared_once_with_a_link_per_command() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("shipped.exe");
        std::fs::write(&exe, b"multicall").unwrap();
        let dest = dir.path().join("data");
        let names = || {
            Ok(vec![
                "ls".to_owned(),
                "grep".into(),
                "coreutils-manager".into(),
                "[".into(),
                "../evil".into(),
            ])
        };
        let tools = prepare_built_in(&exe, &dest, |_| names()).unwrap();
        assert_eq!(tools.kind, UnixToolsKind::BuiltIn);
        assert!(tools.dir.join("ls.exe").is_file());
        assert!(tools.dir.join("grep.exe").is_file());
        assert!(!tools.dir.join("coreutils-manager.exe").exists());
        assert!(!tools.dir.join("[.exe").exists());
        assert!(!dest.join("evil.exe").exists());
        // Unchanged: nothing is copied or listed again and links stay.
        prepare_built_in(&exe, &dest, |_| panic!("listed again")).unwrap();
        assert!(tools.dir.join("ls.exe").is_file());
        // A new version replaces the copy and the links.
        std::fs::write(&exe, b"multicall v2").unwrap();
        let again = prepare_built_in(&exe, &dest, |_| Ok(vec!["cat".to_owned()])).unwrap();
        assert!(again.dir.join("cat.exe").is_file());
        assert!(!again.dir.join("ls.exe").exists(), "old links removed");
        assert_eq!(
            std::fs::read(again.dir.join("cat.exe")).unwrap(),
            b"multicall v2"
        );
    }

    #[test]
    fn path_order_follows_the_source() {
        let path = "C:\\Python;C:\\WINDOWS\\system32;C:\\WINDOWS;C:\\Tools";
        assert_eq!(
            path_with(path, "C:\\Program Files\\coreutils\\bin", true),
            "C:\\Python;C:\\Program Files\\coreutils\\bin;C:\\WINDOWS\\system32;C:\\WINDOWS;C:\\Tools"
        );
        assert_eq!(
            path_with(path, "C:\\Program Files\\Git\\usr\\bin", false),
            format!("{path};C:\\Program Files\\Git\\usr\\bin")
        );
        assert_eq!(
            path_with("C:\\Tools", "D:\\cu\\bin", true),
            "D:\\cu\\bin;C:\\Tools",
            "first when there is no System32"
        );
        let has = "c:\\program files\\coreutils\\bin\\;C:\\WINDOWS\\system32";
        assert_eq!(
            path_with(has, "C:\\Program Files\\coreutils\\bin", true),
            has,
            "already there"
        );
    }

    #[test]
    fn only_powershell_and_cmd_get_the_tools() {
        for (program, wants) in [
            ("C:\\WINDOWS\\system32\\cmd.exe", true),
            ("C:\\Program Files\\PowerShell\\7\\pwsh.exe", true),
            ("powershell.exe", true),
            ("C:\\Program Files\\Git\\bin\\bash.exe", false),
            ("C:\\WINDOWS\\system32\\wsl.exe", false),
            ("/bin/zsh", false),
        ] {
            assert_eq!(
                wants_unix_tools(&ShellSpec::new(program)),
                wants,
                "{program}"
            );
        }
        let tools = UnixTools {
            kind: UnixToolsKind::GitForWindows,
            dir: PathBuf::from("C:\\Git\\usr\\bin"),
        };
        let spec = with_unix_tools(ShellSpec::new("cmd.exe"), &tools);
        let path = spec
            .env
            .iter()
            .find(|(k, _)| k == "PATH")
            .map(|(_, v)| v.to_string_lossy().into_owned())
            .unwrap();
        assert!(path.ends_with("C:\\Git\\usr\\bin"), "{path}");
    }
}
