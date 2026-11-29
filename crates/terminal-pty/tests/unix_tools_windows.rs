//! Windows: the installed Unix tools are found and their commands run in
//! cmd with the PATH Termalith gives its local terminals (ADR-046). GitHub's
//! Windows runners have Git for Windows, so CI must find something.

#![cfg(windows)]

use std::process::Command;

use terminal_pty::ShellSpec;
use terminal_pty::unix_tools::{find_installed, with_unix_tools};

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
    let spec = with_unix_tools(ShellSpec::new("cmd.exe"), &tools);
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
    // Windows' own commands still work.
    let ver = Command::new("cmd.exe")
        .args(["/d", "/c", "ver"])
        .env("PATH", &path)
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&ver.stdout).contains("Windows"));
}
