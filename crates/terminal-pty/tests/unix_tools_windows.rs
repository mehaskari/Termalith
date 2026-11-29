//! Windows: the installed Unix tools are found and their commands run in
//! cmd with the PATH Termalith gives its local terminals (ADR-046). GitHub's
//! Windows runners have Git for Windows, so CI must find something.

#![cfg(windows)]

use std::process::Command;

use terminal_pty::ShellSpec;
use terminal_pty::unix_tools::{
    UnixTools, find_installed, list_commands, prepare_built_in, with_unix_tools,
};

/// Runs `ls --version`, `wc -w` and Windows' `ver` from cmd with the PATH a
/// Termalith terminal gets for `tools`.
fn commands_run(tools: &UnixTools) {
    let spec = with_unix_tools(ShellSpec::new("cmd.exe"), tools);
    let path = spec
        .env
        .iter()
        .find(|(k, _)| k == "PATH")
        .map(|(_, v)| v.clone())
        .expect("PATH set");
    let out = Command::new("cmd.exe")
        .args(["/d", "/c", "ls --version && echo a b | wc -w"])
        .env("PATH", &path)
        .output()
        .expect("cmd runs");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{text}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(text.to_lowercase().contains("ls"), "{text}");
    assert!(
        text.lines().any(|l| l.trim() == "2"),
        "wc -w output in {text}"
    );
    let ver = Command::new("cmd.exe")
        .args(["/d", "/c", "ver"])
        .env("PATH", &path)
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&ver.stdout).contains("Windows"));
}

/// TERMALITH_TEST_COREUTILS: a downloaded coreutils.exe (CI, pinned).
#[test]
fn built_in_coreutils_is_linked_and_runs() {
    let Some(exe) = std::env::var_os("TERMALITH_TEST_COREUTILS") else {
        eprintln!("TERMALITH_TEST_COREUTILS not set; skipped");
        return;
    };
    let dest = std::env::temp_dir().join(format!("termalith-cu-{}", std::process::id()));
    let tools = prepare_built_in(std::path::Path::new(&exe), &dest, list_commands).unwrap();
    let links = std::fs::read_dir(&tools.dir).unwrap().count();
    eprintln!("{links} command links in {}", tools.dir.display());
    assert!(links > 50, "only {links} links");
    commands_run(&tools);
    let _ = std::fs::remove_dir_all(&dest);
}

#[test]
fn installed_unix_tools_run_in_cmd() {
    let Some(tools) = find_installed() else {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI runners have Git for Windows; nothing was found"
        );
        eprintln!("no Unix tools installed; skipped");
        return;
    };
    eprintln!("found {} in {}", tools.name(), tools.dir.display());
    commands_run(&tools);
}
