//! Import of MobaXterm session exports (`.mxtsessions`).
//!
//! The file is INI-like: `[Bookmarks…]` sections with `SubRep=` (folder,
//! nested as `A\\B`) and one `name= #icon#type%host%port%user%…` line per
//! session. The number right after `#` is only the session's icon (users
//! can change it); the session type is the first `%` field: 0 SSH,
//! 1 Telnet, 4 RDP, 5 VNC, 6 FTP, 7 SFTP, 8 serial. Only host, port and
//! user are used; fonts, colours and terminal options are MobaXterm's own.
//! Passwords are never in these files.

use crate::AppError;
use crate::sessions::{AuthMethod, SessionInput, SessionProtocol};
use crate::{ImportCandidate, ImportReport, SessionStore, import_candidates};

/// Whether `text` looks like a MobaXterm export.
pub fn is_mobaxterm(text: &str) -> bool {
    text.lines().any(|l| {
        l.trim_start_matches('\u{feff}')
            .trim()
            .starts_with("[Bookmarks")
    })
}

/// MobaXterm's session type (first `%` field) as a Termalith session:
/// protocol and whether it is a file browser only.
fn session_kind(code: &str) -> Result<(SessionProtocol, bool), &'static str> {
    match code.trim() {
        "0" => Ok((SessionProtocol::Ssh, false)),
        "1" => Ok((SessionProtocol::Telnet, false)),
        "4" => Ok((SessionProtocol::Rdp, false)),
        "5" => Ok((SessionProtocol::Vnc, false)),
        "6" => Ok((SessionProtocol::Ftp, false)),
        "7" => Ok((SessionProtocol::Ssh, true)),
        "8" => Err("serial sessions are opened with Serial in Termalith"),
        "2" => Err("Rsh sessions are not supported"),
        "3" => Err("XDMCP sessions are not supported"),
        "9" | "10" => Err("local file and shell sessions are not imported"),
        "11" => Err("browser sessions are not imported"),
        _ => Err("this MobaXterm session type is not supported"),
    }
}

/// Parses sessions; returns the candidates and notes about entries that
/// cannot be imported. SSH sessions without a user name get the computer's
/// user name, as the `ssh` command would.
pub fn parse_mobaxterm(text: &str) -> (Vec<ImportCandidate>, Vec<String>) {
    let local_user = std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_default();
    parse_mobaxterm_with(text, &local_user)
}

/// [`parse_mobaxterm`] with the user name for SSH sessions that have none.
pub fn parse_mobaxterm_with(text: &str, local_user: &str) -> (Vec<ImportCandidate>, Vec<String>) {
    let mut folder: Option<String> = None;
    let mut out: Vec<ImportCandidate> = Vec::new();
    let mut notes = Vec::new();
    let mut without_user = Vec::new();
    for raw in text.lines() {
        let line = raw.trim_start_matches('\u{feff}').trim();
        if line.starts_with('[') {
            folder = None;
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if key.eq_ignore_ascii_case("SubRep") {
            let parts: Vec<&str> = value
                .split('\\')
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .collect();
            folder = (!parts.is_empty()).then(|| parts.join("/"));
            continue;
        }
        if key.eq_ignore_ascii_case("ImgNum") || !value.starts_with('#') || key.is_empty() {
            continue;
        }
        // "Prod/DB/name" in notes, so same names in other folders are told apart.
        let label = match &folder {
            Some(f) => format!("{f}/{key}"),
            None => key.to_owned(),
        };
        // `#icon#type%host%port%user%…`
        let parts: Vec<&str> = value.splitn(3, '#').collect();
        let Some(rest) = parts.get(2) else {
            continue;
        };
        let fields: Vec<&str> = rest.split('%').collect();
        let (protocol, files_only) = match session_kind(fields.first().copied().unwrap_or("")) {
            Ok(kind) => kind,
            Err(why) => {
                notes.push(format!("{label}: {why}"));
                continue;
            }
        };
        let host = fields.get(1).copied().unwrap_or("").trim().to_owned();
        let default_port = match protocol {
            SessionProtocol::Ssh => 22,
            SessionProtocol::Rdp => 3389,
            SessionProtocol::Vnc => 5900,
            SessionProtocol::Telnet => 23,
            SessionProtocol::Ftp | SessionProtocol::Ftps => 21,
            SessionProtocol::S3 => 443,
        };
        let port = fields
            .get(2)
            .and_then(|p| p.trim().parse::<u16>().ok())
            .filter(|p| *p > 0)
            .unwrap_or(default_port);
        // MobaXterm writes "<default>" (or nothing) when no user is set.
        let mut user = fields.get(3).copied().unwrap_or("").trim().to_owned();
        if user.eq_ignore_ascii_case("<default>") {
            user.clear();
        }
        if protocol == SessionProtocol::Ssh && user.is_empty() && !local_user.trim().is_empty() {
            user = local_user.trim().to_owned();
            without_user.push(label.clone());
        }
        let input = SessionInput {
            name: key.to_owned(),
            host,
            port,
            username: user,
            auth: AuthMethod::Password,
            folder: folder.clone(),
            jump_via: None,
            protocol,
            domain: None,
            tags: Vec::new(),
            forward_agent: false,
            x11_forward: false,
            startup_command: None,
            files_only,
            mosh: false,
            appearance: None,
            icon: None,
            s3: None,
            legacy_ssh: false,
            telnet_login: false,
            implicit_tls: false,
        };
        if let Err(e) = input.validate() {
            notes.push(format!("{label}: {e}"));
            continue;
        }
        // The same name may be used in several folders; only a repeat in
        // the same folder is a duplicate.
        if out.iter().any(|c| {
            c.alias.eq_ignore_ascii_case(key)
                && c.input.folder.as_deref().map(str::to_lowercase)
                    == folder.as_deref().map(str::to_lowercase)
        }) {
            notes.push(format!("{label}: duplicate name in this folder"));
            continue;
        }
        out.push(ImportCandidate {
            alias: key.to_owned(),
            input,
            warnings: Vec::new(),
            jump_alias: None,
        });
    }
    if !without_user.is_empty() {
        notes.push(format!(
            "{} SSH session(s) had no user name in MobaXterm and got \"{}\"; change it in the session if needed: {}",
            without_user.len(),
            local_user.trim(),
            without_user.join(", ")
        ));
    }
    (out, notes)
}

/// Imports every session from a MobaXterm export. Existing names are
/// skipped; entries that cannot be imported are listed in the report.
pub fn import_mobaxterm(store: &SessionStore, text: &str) -> Result<ImportReport, AppError> {
    if text.len() > crate::settings::MAX_IMPORT_BYTES {
        return Err(AppError::invalid("import", "file is too large"));
    }
    let (candidates, notes) = parse_mobaxterm(text);
    let mut report = import_candidates(store, &candidates, &[])?;
    report.not_imported = notes;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Icons (first number) chosen by the user differ from the defaults; the
    // type is the first % field.
    const SAMPLE: &str = "\u{feff}[Bookmarks]
SubRep=
ImgNum=42
web01= #109#0%192.168.1.10%22%root%%-1%-1%%%22%%0%0%0%%%-1%0%0%0%%1080%%0%0%1#MobaFont%10%0%0%0%15%236,236,236%30,30,30%180,180,192%0%-1%0%%xterm%-1%-1%_Std_Colors_0_%80%24%0%1%-1%<none>%%0#0# #-1
telnet box= #98#1%10.0.0.2%23%%%2%%%%%0%0%%1080%#MobaFont%10#0# #-1
core-sw= #149#0%10.0.0.1%22%<default>%%-1%-1%%%%%0%0%0%%%-1#MobaFont#0# #-1

[Bookmarks_1]
SubRep=Prod\\DB
ImgNum=41
db primary= #109#0%10.0.0.9%2222%postgres%%-1%-1%%%%%0%0%0%%%-1%0%0%0%%1080%%0%0%1#MobaFont#0# #-1
win= #91#4%win.corp.local%3389%admin%0%-1%-1%%%%%0%0%0%%%-1#MobaFont#0# #-1
vnc lab= #128#5%192.168.1.40%5901%%%-1#MobaFont#0# #-1
web01= #109#0%10.9.9.9%22%root%#MobaFont#0# #-1
web01= #109#0%10.9.9.10%22%root%#MobaFont#0# #-1
router= #22#1%10.0.0.254%23%%%2#MobaFont#0# #-1
files= #140#7%files.corp.local%22%deploy%#MobaFont#0# #-1
mirror= #130#6%ftp.example.org%21%%#MobaFont#0# #-1
console= #131#8%COM3%9600%#MobaFont#0# #-1
";

    #[test]
    fn reads_types_from_the_type_field_not_the_icon() {
        assert!(is_mobaxterm(SAMPLE));
        assert!(!is_mobaxterm("{\"format\":\"termalith-sessions\"}"));
        let (c, notes) = parse_mobaxterm_with(SAMPLE, "me");
        let label = |x: &ImportCandidate| match &x.input.folder {
            Some(f) => format!("{f}/{}", x.alias),
            None => x.alias.clone(),
        };
        let names: Vec<String> = c.iter().map(label).collect();
        assert_eq!(
            names,
            [
                "web01",
                "telnet box",
                "core-sw",
                "Prod/DB/db primary",
                "Prod/DB/win",
                "Prod/DB/vnc lab",
                "Prod/DB/web01",
                "Prod/DB/router",
                "Prod/DB/files",
                "Prod/DB/mirror",
            ]
        );
        let by = |n: &str| c.iter().find(|x| label(x) == n).unwrap();
        let web = &by("web01").input;
        assert_eq!(
            (web.host.as_str(), web.port, web.username.as_str()),
            ("192.168.1.10", 22, "root")
        );
        assert_eq!(by("telnet box").input.protocol, SessionProtocol::Telnet);
        assert_eq!(
            by("Prod/DB/router").input.protocol,
            SessionProtocol::Telnet,
            "custom icon"
        );
        let sw = &by("core-sw").input;
        assert_eq!(
            (sw.protocol, sw.username.as_str()),
            (SessionProtocol::Ssh, "me"),
            "custom icon, <default> user"
        );
        assert_eq!(by("Prod/DB/db primary").input.port, 2222);
        assert_eq!(by("Prod/DB/win").input.protocol, SessionProtocol::Rdp);
        assert_eq!(by("Prod/DB/vnc lab").input.port, 5901);
        let files = &by("Prod/DB/files").input;
        assert!(files.files_only && files.protocol == SessionProtocol::Ssh);
        assert_eq!(by("Prod/DB/mirror").input.protocol, SessionProtocol::Ftp);
        assert!(
            notes.iter().any(|n| n.starts_with("Prod/DB/console:")),
            "{notes:?}"
        );
        assert!(
            notes
                .iter()
                .any(|n| n == "Prod/DB/web01: duplicate name in this folder"),
            "{notes:?}"
        );
        assert!(
            notes.iter().any(|n| n.contains("core-sw")),
            "user note: {notes:?}"
        );
    }

    #[test]
    fn import_creates_same_names_in_different_folders_once() {
        let store = SessionStore::open_in_memory().unwrap();
        let (_, _) = parse_mobaxterm(SAMPLE);
        let r = import_mobaxterm(&store, SAMPLE).unwrap();
        assert_eq!(r.created.len(), 10, "{:?}", r.not_imported);
        let again = import_mobaxterm(&store, SAMPLE).unwrap();
        assert!(again.created.is_empty());
        assert_eq!(again.skipped.len(), 10);
        let webs = store
            .list()
            .unwrap()
            .into_iter()
            .filter(|s| s.input.name == "web01")
            .count();
        assert_eq!(webs, 2, "one per folder");
    }

    #[test]
    fn sessions_from_older_imports_are_not_imported_twice() {
        // Before 0.7.1 subfolders were written "Prod / DB".
        let store = SessionStore::open_in_memory().unwrap();
        let mut old = parse_mobaxterm_with(SAMPLE, "me").0[3].input.clone();
        assert_eq!(old.name, "db primary");
        old.folder = Some("Prod / DB".into());
        store.create(&old).unwrap();
        let r = import_mobaxterm(&store, SAMPLE).unwrap();
        assert!(
            r.skipped.iter().any(|s| s == "db primary"),
            "{:?}",
            r.skipped
        );
        assert_eq!(
            store
                .list()
                .unwrap()
                .iter()
                .filter(|s| s.input.name == "db primary")
                .count(),
            1
        );
    }
}
