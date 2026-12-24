//! A diagnostic report to attach to a bug report: versions, platform,
//! settings and session counts, and recent error reports, with secrets and
//! personal details removed. Session names, hosts and user names are never
//! included; whatever text is included (error messages) goes through
//! [`redact`] first, and so does the finished report.

use std::collections::BTreeMap;
use std::path::Path;

use crate::{CrashReport, MasterStatus, SessionRecord, Settings};

/// Crash reports included, newest first.
const MAX_CRASHES: usize = 5;
/// Lines of each crash report's text included.
const MAX_CRASH_LINES: usize = 25;

/// What the report is made of; collected by the app.
pub struct DiagnosticsInput<'a> {
    pub version: &'a str,
    pub os: &'a str,
    pub arch: &'a str,
    pub portable: bool,
    pub secrets_available: bool,
    pub agent_available: bool,
    pub master: MasterStatus,
    pub settings: &'a Settings,
    pub sessions: &'a [SessionRecord],
    pub crashes: &'a [CrashReport],
    /// Replaced by `~` wherever it appears.
    pub home: Option<&'a Path>,
    /// Seconds since the Unix epoch.
    pub now: u64,
}

fn yes(b: bool) -> &'static str {
    if b { "on" } else { "off" }
}

/// The report as plain text, already redacted.
pub fn diagnostics_report(d: &DiagnosticsInput<'_>) -> String {
    let mut out = String::new();
    let mut line = |s: String| {
        out.push_str(&s);
        out.push('\n');
    };
    line("Termalith diagnostic report".into());
    line(format!("Generated: {}", utc(d.now)));
    line(String::new());
    line(format!("Version: {}", d.version));
    line(format!("System: {} {}", d.os, d.arch));
    line(format!("Portable mode: {}", yes(d.portable)));
    line(format!(
        "Password store: {}",
        if d.secrets_available {
            "available"
        } else {
            "not available"
        }
    ));
    line(format!(
        "Master password: {}",
        match (d.master.protected, d.master.locked) {
            (false, _) => "off",
            (true, true) => "on, locked",
            (true, false) => "on, unlocked",
        }
    ));
    if d.master.unsealed > 0 {
        line(format!(
            "Saved passwords not encrypted with it: {}",
            d.master.unsealed
        ));
    }
    line(format!(
        "SSH agent: {}",
        if d.agent_available {
            "found"
        } else {
            "not found"
        }
    ));

    let s = d.settings;
    line(String::new());
    line("Settings".into());
    line(format!(
        "  theme {:?}, terminal colors {}, font size {}, line height {} %, custom font {}",
        s.theme,
        s.terminal_scheme,
        s.font_size,
        s.line_height,
        yes(!s.font_family.trim().is_empty())
    ));
    line(format!(
        "  cursor {:?}, blink {}, scrollback {}",
        s.cursor_style,
        yes(s.cursor_blink),
        s.scrollback
    ));
    line(format!(
        "  copy on select {}, right-click paste {}, paste warning {}, ask before closing {}",
        yes(s.copy_on_select),
        yes(s.right_click_paste),
        yes(s.paste_warning),
        yes(s.confirm_close)
    ));
    line(format!(
        "  reconnect {}, embedded RDP/VNC {}, server monitor {}, log terminals {}, update check {}",
        yes(s.auto_reconnect),
        yes(s.embedded_rdp),
        yes(s.server_monitor),
        yes(s.log_sessions),
        yes(s.update_check)
    ));
    line(format!(
        "  keyword colors {} (own words: {} red, {} yellow, {} green), lock after {} min, default shell {}",
        yes(s.highlight_output),
        s.highlight_bad.len(),
        s.highlight_warn.len(),
        s.highlight_good.len(),
        s.auto_lock_minutes,
        if s.default_shell.is_some() {
            "chosen"
        } else {
            "system"
        }
    ));
    line(format!(
        "  proxy {}",
        match &s.proxy {
            None => "none".to_owned(),
            Some(p) => format!(
                "{:?}{}",
                p.kind,
                if p.username.is_some() {
                    " with login"
                } else {
                    ""
                }
            ),
        }
    ));

    line(String::new());
    let mut by_kind: BTreeMap<String, usize> = BTreeMap::new();
    for r in d.sessions {
        *by_kind
            .entry(format!("{:?}", r.input.protocol).to_lowercase())
            .or_default() += 1;
    }
    let kinds: Vec<String> = by_kind.iter().map(|(k, n)| format!("{k} {n}")).collect();
    line(format!(
        "Sessions: {}{}",
        d.sessions.len(),
        if kinds.is_empty() {
            String::new()
        } else {
            format!(" ({})", kinds.join(", "))
        }
    ));
    let count = |f: &dyn Fn(&SessionRecord) -> bool| d.sessions.iter().filter(|r| f(r)).count();
    line(format!(
        "  saved password {}, jump host {}, files only {}, Mosh {}, old SSH algorithms {}, Telnet auto login {}, implicit FTPS {}, shared {}",
        count(&|r| r.has_saved_secret),
        count(&|r| r.input.jump_via.is_some()),
        count(&|r| r.input.files_only),
        count(&|r| r.input.mosh),
        count(&|r| r.input.legacy_ssh),
        count(&|r| r.input.telnet_login),
        count(&|r| r.input.implicit_tls),
        count(&|r| r.shared.is_some()),
    ));

    line(String::new());
    if d.crashes.is_empty() {
        line("Error reports: none".into());
    } else {
        let mut crashes: Vec<&CrashReport> = d.crashes.iter().collect();
        crashes.sort_by_key(|c| std::cmp::Reverse(c.time));
        line(format!(
            "Error reports: {} (newest {} shown)",
            crashes.len(),
            crashes.len().min(MAX_CRASHES)
        ));
        for c in crashes.into_iter().take(MAX_CRASHES) {
            line(format!("--- {} {:?}: {}", utc(c.time), c.kind, c.summary));
            for l in c.text.lines().take(MAX_CRASH_LINES) {
                line(format!("    {l}"));
            }
        }
    }
    redact(&out, d.home)
}

/// `YYYY-MM-DD HH:MM UTC` for seconds since the Unix epoch.
fn utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Civil date from days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02} UTC",
        rem / 3600,
        (rem % 3600) / 60
    )
}

/// File extensions that make a dotted word a file name, not a host.
const FILE_EXTENSIONS: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "json", "toml", "md", "html", "css", "txt", "log", "exe",
    "dll", "so", "dylib", "app", "png", "db", "sqlite", "yml", "yaml", "lock", "py", "sh",
];

/// Removes secrets and personal details from free text: private key blocks,
/// `password=…`-style values, long tokens, IP addresses, `user@host` and
/// e-mail addresses, host names, and the user's home folder and user name in
/// paths.
pub fn redact(text: &str, home: Option<&Path>) -> String {
    let mut text = remove_key_blocks(text);
    if let Some(home) = home.and_then(|h| h.to_str()).filter(|h| h.len() > 1) {
        text = text.replace(home, "~");
    }
    let mut out = String::with_capacity(text.len());
    for piece in text.split_inclusive(|c: char| c.is_whitespace()) {
        let (word, space) = match piece.char_indices().last() {
            Some((i, c)) if c.is_whitespace() => (&piece[..i], &piece[i..]),
            _ => (piece, ""),
        };
        out.push_str(&redact_word(word));
        out.push_str(space);
    }
    out
}

fn remove_key_blocks(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("-----BEGIN ") {
        out.push_str(&rest[..start]);
        let after = &rest[start..];
        match after
            .find("-----END ")
            .and_then(|e| after[e + 9..].find("-----").map(|close| e + 9 + close + 5))
        {
            Some(end) => {
                out.push_str("[key removed]");
                rest = &after[end..];
            }
            None => {
                out.push_str("[key removed]");
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

fn redact_word(word: &str) -> String {
    // Keep surrounding punctuation: quotes, brackets, commas.
    let trim = |c: char| "\"'`()[]{}<>,;".contains(c);
    let core = word.trim_matches(trim);
    if core.is_empty() {
        return word.to_owned();
    }
    let start = word.find(core).unwrap_or(0);
    let (before, after) = (&word[..start], &word[start + core.len()..]);
    let replaced = redact_core(core);
    format!("{before}{replaced}{after}")
}

fn redact_core(core: &str) -> String {
    // key=value and "key":"value" pairs with a secret-looking key.
    if let Some((key, value)) = core.split_once('=') {
        if is_secret_key(key) && !value.is_empty() {
            return format!("{key}=[removed]");
        }
        return format!("{}={}", redact_core(key), redact_core(value));
    }
    if let Some((key, value)) = core.split_once(':') {
        let name = key.trim_end_matches(['"', '\'']);
        // Not code paths such as `keys::load`.
        let is_name = name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-".contains(c));
        if is_name && is_secret_key(name) && !value.is_empty() && !value.starts_with(':') {
            return format!("{key}:[removed]");
        }
    }
    // user@host, e-mail addresses.
    if let Some((user, host)) = core.split_once('@')
        && !user.is_empty()
        && !host.is_empty()
    {
        return "[user@host]".into();
    }
    // Paths: user names in home folders.
    if core.contains('/') || core.contains('\\') {
        return redact_path(core);
    }
    if is_ip(core) {
        return "[ip]".into();
    }
    if is_host(core) {
        return "[host]".into();
    }
    if is_token(core) {
        return "[token]".into();
    }
    core.to_owned()
}

fn is_secret_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    ["pass", "pwd", "secret", "token", "key", "auth", "cookie"]
        .iter()
        .any(|w| k.contains(w))
}

fn redact_path(path: &str) -> String {
    let mut parts: Vec<String> = path
        .split_inclusive(['/', '\\'])
        .map(str::to_owned)
        .collect();
    for i in 0..parts.len() {
        let name = parts[i].trim_end_matches(['/', '\\']).to_ascii_lowercase();
        if (name == "users" || name == "home") && i + 1 < parts.len() {
            let sep: String = parts[i + 1]
                .chars()
                .last()
                .filter(|c| *c == '/' || *c == '\\')
                .map(String::from)
                .unwrap_or_default();
            parts[i + 1] = format!("[user]{sep}");
        }
    }
    parts
        .into_iter()
        .map(|p| {
            // Hosts and addresses inside URLs and remote paths.
            let (name, sep) = match p.char_indices().last() {
                Some((i, c)) if c == '/' || c == '\\' => (p[..i].to_owned(), p[i..].to_owned()),
                _ => (p.clone(), String::new()),
            };
            let name = if is_ip(&name) {
                "[ip]".to_owned()
            } else if is_host(&name) {
                "[host]".to_owned()
            } else if is_token(&name) {
                "[token]".to_owned()
            } else {
                name
            };
            format!("{name}{sep}")
        })
        .collect()
}

/// IPv4 (optionally with a port) or IPv6.
fn is_ip(s: &str) -> bool {
    let v4 = s.rsplit_once(':').map_or(s, |(a, port)| {
        if port.chars().all(|c| c.is_ascii_digit()) && a.contains('.') {
            a
        } else {
            s
        }
    });
    let parts: Vec<&str> = v4.split('.').collect();
    if parts.len() == 4
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 3 && p.parse::<u16>().is_ok_and(|n| n <= 255))
    {
        return true;
    }
    let v6 = s.trim_start_matches('[').split(']').next().unwrap_or(s);
    // A zone id (`%en0`) follows the address.
    let v6 = v6.split('%').next().unwrap_or(v6);
    v6.matches(':').count() >= 2
        && v6
            .chars()
            .all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.')
        && v6.chars().any(|c| c.is_ascii_hexdigit())
}

/// A dotted host name such as `ftp.example.com` (not a file name or version).
fn is_host(s: &str) -> bool {
    let name = s.rsplit_once(':').map_or(s, |(h, port)| {
        if port.chars().all(|c| c.is_ascii_digit()) {
            h
        } else {
            s
        }
    });
    let labels: Vec<&str> = name.split('.').collect();
    let Some(tld) = labels.last() else {
        return false;
    };
    labels.len() >= 2
        && labels.iter().all(|l| {
            !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
        && (2..=24).contains(&tld.len())
        && tld.chars().all(|c| c.is_ascii_alphabetic())
        && !FILE_EXTENSIONS.contains(&tld.to_ascii_lowercase().as_str())
        && labels.iter().any(|l| l.chars().any(|c| c.is_ascii_alphabetic()))
        // Code paths such as std::io or app_core::connect are not hosts.
        && !name.contains("::")
}

/// A long random-looking string: an API key, token or hash.
fn is_token(s: &str) -> bool {
    s.len() >= 24
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "+/=_-".contains(c))
        && s.chars().any(|c| c.is_ascii_digit())
        && s.chars().any(|c| c.is_ascii_alphabetic())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::{AuthMethod, SessionId, SessionInput, SessionProtocol};
    use crate::{CrashKind, Settings};

    #[test]
    fn removes_json_secrets_but_not_code_paths() {
        let secret = format!("s{}", std::process::id());
        let r = redact(
            &format!(
                "{{\"password\":\"{secret}\",\"port\":22}} token:{secret} keys::load at auth.rs:12"
            ),
            None,
        );
        assert!(!r.contains(&secret), "{r}");
        assert!(r.contains("keys::load at auth.rs:12"), "{r}");
    }

    #[test]
    fn removes_secrets_and_personal_details() {
        let key = format!(
            "-----BEGIN OPENSSH PRIVATE KEY-----\n{}\n-----END OPENSSH PRIVATE KEY-----",
            "b3BlbnNzaC1rZXktdjEAAAAA".repeat(3)
        );
        let token = format!("{}{}", "AKIA", "Z9X8C7V6B5N4M3L2K1J0QWE");
        let text = format!(
            "login failed for admin@10.0.0.5 (bob@example.com) at sw1.corp.example.org:22\n\
             password={} token: {token}\n{key}\n\
             open /Users/jane/Documents/x.txt and C:\\Users\\jane\\AppData\\x.log\n\
             proxy 192.168.1.10:3128 and fe80::1%en0 and [2001:db8::1]\n\
             src/app.rs:12 in app_core::connect, version 0.6.1, file config.toml",
            std::process::id()
        );
        let home = Path::new("/home/jane");
        let r = redact(&format!("{text}\n/home/jane/.ssh/id_rsa"), Some(home));
        for gone in [
            "admin@",
            "10.0.0.5",
            "bob@example.com",
            "sw1.corp.example.org",
            &std::process::id().to_string(),
            &token,
            "PRIVATE KEY",
            "jane",
            "192.168.1.10",
            "fe80::1",
            "2001:db8::1",
        ] {
            assert!(!r.contains(gone), "{gone} left in:\n{r}");
        }
        for kept in [
            "login failed for",
            "password=[removed]",
            "[key removed]",
            "/Users/[user]/Documents/x.txt",
            "C:\\Users\\[user]\\AppData\\x.log",
            "~/.ssh/id_rsa",
            "src/app.rs:12",
            "app_core::connect",
            "0.6.1",
            "config.toml",
            "[ip]",
            "[host]",
        ] {
            assert!(r.contains(kept), "{kept} missing in:\n{r}");
        }
    }

    #[test]
    fn dates_are_utc() {
        assert_eq!(utc(0), "1970-01-01 00:00 UTC");
        assert_eq!(utc(1_795_788_000), "2026-11-27 14:00 UTC");
        assert_eq!(utc(951_782_400), "2000-02-29 00:00 UTC");
    }

    fn session(name: &str, protocol: SessionProtocol) -> SessionRecord {
        SessionRecord {
            id: SessionId::parse("ses-0123456789abcdef01234567").unwrap(),
            input: SessionInput {
                name: name.into(),
                host: format!("{name}.internal.example.net"),
                port: 22,
                username: "operator".into(),
                auth: AuthMethod::Password,
                folder: Some("Customers/Acme".into()),
                jump_via: None,
                protocol,
                domain: None,
                tags: vec!["secret-project".into()],
                forward_agent: false,
                x11_forward: false,
                startup_command: Some("sudo -i".into()),
                files_only: false,
                mosh: false,
                appearance: None,
                icon: None,
                s3: None,
                legacy_ssh: false,
                telnet_login: false,
                implicit_tls: false,
                credential_id: None,
                serial: None,
                keepalive_seconds: None,
                direct: false,
            },
            has_saved_secret: true,
            favorite: false,
            credential: None,
            updated_at: 0,
            shared: None,
            position: None,
        }
    }

    #[test]
    fn the_report_counts_sessions_without_naming_them() {
        let sessions = [
            session("core-router", SessionProtocol::Ssh),
            session("old-switch", SessionProtocol::Telnet),
        ];
        let crashes = [CrashReport {
            id: "x".into(),
            kind: CrashKind::Backend,
            time: 1_795_788_000,
            summary: "panic at connect".into(),
            text: "could not reach backup.example.com from 10.1.2.3".into(),
        }];
        let settings = Settings::default();
        let r = diagnostics_report(&DiagnosticsInput {
            version: "0.6.1",
            os: "macos",
            arch: "aarch64",
            portable: false,
            secrets_available: true,
            agent_available: false,
            master: MasterStatus {
                protected: true,
                locked: false,
                unsealed: 2,
            },
            settings: &settings,
            sessions: &sessions,
            crashes: &crashes,
            home: None,
            now: 1_795_788_000,
        });
        assert!(r.contains("Version: 0.6.1"));
        assert!(r.contains("Master password: on, unlocked"));
        assert!(r.contains("Saved passwords not encrypted with it: 2"));
        assert!(r.contains("Sessions: 2 (ssh 1, telnet 1)"), "{r}");
        assert!(r.contains("saved password 2"));
        assert!(r.contains("panic at connect"));
        for gone in [
            "core-router",
            "old-switch",
            "internal.example.net",
            "operator",
            "Acme",
            "secret-project",
            "sudo",
            "backup.example.com",
            "10.1.2.3",
        ] {
            assert!(!r.contains(gone), "{gone} in report:\n{r}");
        }
    }
}
