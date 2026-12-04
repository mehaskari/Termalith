//! A local X server for SSH X11 forwarding on Windows (M-014). Windows has
//! no X server; when none is running, Termalith starts an installed VcXsrv
//! or Xming, or else the yserver shipped with the Windows installers (MIT,
//! step B, ADR-047; needs Windows 11 and Vulkan 1.3). These listen on TCP on
//! every interface, so instead of the common `-ac` (no access control) they
//! get a random per-run MIT cookie in an `-auth` file, and only Termalith,
//! which holds the cookie, can connect; the server must accept that cookie
//! in an X11 handshake before it is used. The file is removed when
//! Termalith quits.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::AppError;

/// Display :0 listens on TCP port 6000.
pub const DISPLAY_PORT: u16 = 6000;

/// Name of the yserver shipped with the Windows installers.
pub const BUILT_IN_NAME: &str = "yserver (built in)";

/// An X server Termalith can start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XServerProgram {
    pub name: &'static str,
    pub path: PathBuf,
}

/// Where the supported X servers install themselves.
const CANDIDATES: &[(&str, &str)] = &[
    ("VcXsrv", r"%ProgramFiles%\VcXsrv\vcxsrv.exe"),
    ("VcXsrv", r"%ProgramFiles(x86)%\VcXsrv\vcxsrv.exe"),
    ("Xming", r"%ProgramFiles(x86)%\Xming\Xming.exe"),
    ("Xming", r"%ProgramFiles%\Xming\Xming.exe"),
];

/// Replaces `%NAME%` with the variable's value; `None` when one is unset.
fn expand(location: &str, var: &impl Fn(&str) -> Option<String>) -> Option<String> {
    let mut out = String::new();
    let mut rest = location;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let end = after.find('%')?;
        out.push_str(&var(&after[..end]).filter(|v| !v.is_empty())?);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// The first installed X server, in order of preference.
pub fn find_program(
    var: impl Fn(&str) -> Option<String>,
    exists: impl Fn(&Path) -> bool,
) -> Option<XServerProgram> {
    CANDIDATES.iter().find_map(|(name, location)| {
        let path = PathBuf::from(expand(location, &var)?);
        exists(&path).then_some(XServerProgram { name, path })
    })
}

/// An Xauthority file with one wildcard entry (any host) for display `:0`.
pub fn xauthority(cookie: &[u8]) -> Vec<u8> {
    fn field(out: &mut Vec<u8>, data: &[u8]) {
        out.extend_from_slice(&(data.len() as u16).to_be_bytes());
        out.extend_from_slice(data);
    }
    let mut out = Vec::new();
    out.extend_from_slice(&0xffffu16.to_be_bytes()); // FamilyWild
    field(&mut out, b"");
    field(&mut out, b"0");
    field(&mut out, b"MIT-MAGIC-COOKIE-1");
    field(&mut out, cookie);
    out
}

/// The arguments for display :0 with the given auth file: one window per X
/// application, shared clipboard.
pub fn arguments(program: &XServerProgram, auth: &Path) -> Vec<String> {
    if program.name == BUILT_IN_NAME {
        // Rootless with a shared clipboard is yserver's default.
        return vec![
            ":0".to_owned(),
            "-auth".to_owned(),
            auth.display().to_string(),
        ];
    }
    let mut args = vec![
        ":0".to_owned(),
        "-multiwindow".to_owned(),
        "-clipboard".to_owned(),
    ];
    if program.name == "VcXsrv" {
        args.push("-wgl".to_owned());
    }
    args.push("-auth".to_owned());
    args.push(auth.display().to_string());
    args
}

/// Whether something accepts connections on display :0.
pub fn display_open() -> bool {
    TcpStream::connect_timeout(
        &SocketAddr::from(([127, 0, 0, 1], DISPLAY_PORT)),
        Duration::from_millis(300),
    )
    .is_ok()
}

/// Connects to the X server at `addr` and offers `cookie` (MIT-MAGIC-
/// COOKIE-1) in the X11 connection setup; true when it accepts.
pub fn x11_accepts(addr: SocketAddr, cookie: &[u8]) -> std::io::Result<bool> {
    let timeout = Duration::from_secs(3);
    let mut s = TcpStream::connect_timeout(&addr, timeout)?;
    s.set_read_timeout(Some(timeout))?;
    s.set_write_timeout(Some(timeout))?;
    let name = b"MIT-MAGIC-COOKIE-1";
    let pad = |n: usize| (4 - n % 4) % 4;
    let mut req = vec![b'l', 0];
    req.extend_from_slice(&11u16.to_le_bytes());
    req.extend_from_slice(&0u16.to_le_bytes());
    req.extend_from_slice(&(name.len() as u16).to_le_bytes());
    req.extend_from_slice(&(cookie.len() as u16).to_le_bytes());
    req.extend_from_slice(&[0, 0]);
    req.extend_from_slice(name);
    req.extend(std::iter::repeat_n(0, pad(name.len())));
    req.extend_from_slice(cookie);
    req.extend(std::iter::repeat_n(0, pad(cookie.len())));
    s.write_all(&req)?;
    let mut status = [0u8; 1];
    s.read_exact(&mut status)?;
    // 1 Success, 0 Failed, 2 Authenticate.
    Ok(status[0] == 1)
}

struct Started {
    child: Child,
    cookie: Vec<u8>,
    auth: PathBuf,
}

/// The one X server Termalith may start in this process.
pub static LOCAL_X_SERVER: std::sync::LazyLock<LocalXServer> =
    std::sync::LazyLock::new(LocalXServer::default);

/// The X server Termalith started, if any; stopped when dropped.
#[derive(Default)]
pub struct LocalXServer {
    started: Mutex<Option<Started>>,
    /// The shipped yserver.exe, set at startup on Windows.
    built_in: Mutex<Option<PathBuf>>,
}

/// What X11 forwarding should connect to on Windows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XTarget {
    /// The user's own X server on :0 (Termalith knows no cookie).
    Running,
    /// The one Termalith started, with its cookie.
    Started { cookie: Vec<u8> },
}

impl LocalXServer {
    /// Where the shipped yserver is (Windows installers), if any.
    pub fn set_built_in(&self, exe: Option<PathBuf>) {
        *self.built_in.lock().unwrap_or_else(|e| e.into_inner()) = exe;
    }

    /// The servers to try: installed ones first, then the built-in one.
    fn programs(&self) -> Vec<XServerProgram> {
        let mut out: Vec<XServerProgram> = find_program(|v| std::env::var(v).ok(), Path::exists)
            .into_iter()
            .collect();
        if let Some(exe) = self
            .built_in
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .filter(|p| p.is_file())
        {
            out.push(XServerProgram {
                name: BUILT_IN_NAME,
                path: exe,
            });
        }
        out
    }

    /// Whether a built-in X server is shipped (Settings and docs).
    pub fn has_built_in(&self) -> bool {
        self.built_in
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|p| p.is_file())
    }

    /// Uses an X server on :0, or starts an installed one (blocking: call
    /// off the async runtime). `dir` holds the auth file.
    pub fn ensure(&self, dir: &Path) -> Result<XTarget, AppError> {
        let mut started = self.started.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = started.as_mut() {
            if matches!(s.child.try_wait(), Ok(None)) {
                return Ok(XTarget::Started {
                    cookie: s.cookie.clone(),
                });
            }
            let _ = std::fs::remove_file(&s.auth);
            *started = None;
        }
        if display_open() {
            return Ok(XTarget::Running);
        }
        let programs = self.programs();
        if programs.is_empty() {
            return Err(AppError::invalid(
                "X11 forwarding",
                "no X server is running and none is installed; install VcXsrv (free) or X410 and try again",
            ));
        }
        let mut cookie = vec![0u8; 16];
        getrandom::fill(&mut cookie).map_err(|e| AppError::Db(e.to_string()))?;
        std::fs::create_dir_all(dir).map_err(|e| AppError::Db(e.to_string()))?;
        let auth = dir.join("termalith-x11.auth");
        std::fs::write(&auth, xauthority(&cookie)).map_err(|e| AppError::Db(e.to_string()))?;
        let mut failures = Vec::new();
        let mut running = None;
        for program in &programs {
            match start(program, &auth, &cookie) {
                Ok(child) => {
                    running = Some(child);
                    break;
                }
                Err(why) => failures.push(format!("{}: {why}", program.name)),
            }
        }
        let Some(child) = running else {
            let _ = std::fs::remove_file(&auth);
            let mut why = failures.join("; ");
            if programs.iter().any(|p| p.name == BUILT_IN_NAME) {
                why.push_str(" (the built-in yserver needs Windows 11 and a Vulkan 1.3 graphics driver; VcXsrv works without)");
            }
            return Err(AppError::invalid(
                "X11 forwarding",
                format!("no X server could be started: {why}"),
            ));
        };
        let s = Started {
            child,
            cookie,
            auth,
        };
        let target = XTarget::Started {
            cookie: s.cookie.clone(),
        };
        *started = Some(s);
        Ok(target)
    }

    /// Stops the X server Termalith started.
    pub fn stop(&self) {
        if let Some(mut s) = self
            .started
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = s.child.kill();
            let _ = s.child.wait();
            let _ = std::fs::remove_file(&s.auth);
        }
    }
}

/// The last error line an X server wrote, without its timestamp and
/// module prefix, and capped in length.
pub fn last_error(log: &str) -> Option<String> {
    let line = log
        .lines()
        .rev()
        .find(|l| l.contains("ERROR") || l.to_ascii_lowercase().contains("error"))?;
    // "[time ERROR module] message" or "ERROR: message": keep the message.
    let message = line
        .split_once("] ")
        .map_or(line, |(_, m)| m)
        .trim_start_matches("ERROR")
        .trim_start_matches(':')
        .trim();
    let message = message.strip_prefix("yserver: ").unwrap_or(message);
    let capped: String = message
        .chars()
        .filter(|c| !c.is_control())
        .take(240)
        .collect();
    (!capped.is_empty()).then_some(capped)
}

/// How long a started X server may take to open display :0.
const START_WAIT: Duration = Duration::from_secs(30);

/// Starts `program` on :0 with `auth` and waits until it accepts `cookie`.
fn start(program: &XServerProgram, auth: &Path, cookie: &[u8]) -> Result<Child, String> {
    // Its error output goes to a log next to the auth file, so a failure
    // can say why (e.g. yserver's "No Vulkan driver").
    let log = auth.with_file_name("termalith-x11.log");
    let stderr = std::fs::File::create(&log).map_or_else(|_| Stdio::null(), Stdio::from);
    let mut child = Command::new(&program.path)
        .args(arguments(program, auth))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(stderr)
        .spawn()
        .map_err(|e| format!("could not start: {e}"))?;
    let why = |what: &str| match last_error(&std::fs::read_to_string(&log).unwrap_or_default()) {
        Some(line) => format!("{what}: {line}"),
        None => what.to_owned(),
    };
    // Software Vulkan on a slow machine can take more than 10 s.
    let deadline = Instant::now() + START_WAIT;
    let addr = SocketAddr::from(([127, 0, 0, 1], DISPLAY_PORT));
    loop {
        if !matches!(child.try_wait(), Ok(None)) {
            return Err(why("stopped right after starting"));
        }
        if display_open() {
            break;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            return Err(why(&format!(
                "did not open display :0 within {} s",
                START_WAIT.as_secs()
            )));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    match x11_accepts(addr, cookie) {
        Ok(true) => Ok(child),
        Ok(false) => {
            let _ = child.kill();
            Err("refused Termalith's cookie".into())
        }
        Err(e) => {
            let _ = child.kill();
            Err(format!("X11 handshake failed: {e}"))
        }
    }
}

impl Drop for LocalXServer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_first_installed_server() {
        let var = |v: &str| match v {
            "ProgramFiles" => Some(r"C:\Program Files".to_owned()),
            "ProgramFiles(x86)" => Some(r"C:\Program Files (x86)".to_owned()),
            _ => None,
        };
        let only_xming = |p: &Path| {
            p.to_string_lossy().ends_with(r"Xming\Xming.exe")
                && p.to_string_lossy().contains("(x86)")
        };
        let found = find_program(var, only_xming).unwrap();
        assert_eq!(found.name, "Xming");
        assert_eq!(
            found.path,
            PathBuf::from(r"C:\Program Files (x86)\Xming\Xming.exe")
        );
        let both = |_: &Path| true;
        assert_eq!(find_program(var, both).unwrap().name, "VcXsrv");
        assert!(find_program(var, |_| false).is_none());
        assert!(
            find_program(|_| None, both).is_none(),
            "unset variables match nothing"
        );
    }

    #[test]
    fn xauthority_has_one_wildcard_cookie_entry() {
        let cookie = [7u8; 16];
        let bytes = xauthority(&cookie);
        assert_eq!(&bytes[..2], &[0xff, 0xff]);
        assert_eq!(&bytes[2..4], &[0, 0]); // empty address
        assert_eq!(&bytes[4..7], &[0, 1, b'0']); // display number
        assert_eq!(&bytes[7..9], &[0, 18]);
        assert_eq!(&bytes[9..27], b"MIT-MAGIC-COOKIE-1");
        assert_eq!(&bytes[27..29], &[0, 16]);
        assert_eq!(&bytes[29..], &cookie);
    }

    #[test]
    fn a_failure_names_the_servers_last_error() {
        let log = "[2026-11-29T21:02:37Z INFO  yserver::startup] yserver: startup\n\
                   [2026-11-29T21:02:37Z ERROR yserver::surface::server] yserver: vulkan: required Vulkan extension VK_KHR_surface is not available\n\
                   [2026-11-29T21:02:37Z ERROR yserver] yserver: vulkan: No Vulkan driver\n";
        assert_eq!(last_error(log).as_deref(), Some("vulkan: No Vulkan driver"));
        assert_eq!(
            last_error("Fatal server error: no screens\n").as_deref(),
            Some("Fatal server error: no screens")
        );
        assert_eq!(last_error("all fine\n"), None);
        assert!(
            last_error(&format!("ERROR {}", "x".repeat(1000)))
                .unwrap()
                .len()
                <= 240
        );
    }

    #[test]
    fn the_built_in_server_gets_display_and_cookie_only() {
        let p = XServerProgram {
            name: BUILT_IN_NAME,
            path: PathBuf::from("yserver.exe"),
        };
        assert_eq!(arguments(&p, Path::new("a")), [":0", "-auth", "a"]);
    }

    #[test]
    fn the_handshake_offers_the_cookie_and_reads_the_answer() {
        use std::net::TcpListener;
        let cookie: Vec<u8> = (0..16u8).map(|i| i.wrapping_mul(37)).collect();
        for (answer, expected) in [(1u8, true), (0u8, false), (2u8, false)] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let want = cookie.clone();
            let server = std::thread::spawn(move || {
                let (mut s, _) = listener.accept().unwrap();
                let mut head = [0u8; 12];
                s.read_exact(&mut head).unwrap();
                assert_eq!(head[0], b'l');
                assert_eq!(u16::from_le_bytes([head[2], head[3]]), 11);
                let name_len = u16::from_le_bytes([head[6], head[7]]) as usize;
                let data_len = u16::from_le_bytes([head[8], head[9]]) as usize;
                let mut rest = vec![0u8; name_len + 2 + data_len];
                s.read_exact(&mut rest).unwrap();
                assert_eq!(&rest[..18], b"MIT-MAGIC-COOKIE-1");
                assert_eq!(&rest[20..36], &want[..]);
                s.write_all(&[answer]).unwrap();
            });
            assert_eq!(x11_accepts(addr, &cookie).unwrap(), expected);
            server.join().unwrap();
        }
    }

    #[test]
    fn servers_start_with_access_control() {
        let p = XServerProgram {
            name: "VcXsrv",
            path: PathBuf::from("vcxsrv.exe"),
        };
        let args = arguments(&p, Path::new("auth"));
        assert!(
            !args.iter().any(|a| a == "-ac"),
            "never without access control"
        );
        assert!(args.windows(2).any(|w| w == ["-auth", "auth"]));
        assert_eq!(args[0], ":0");
    }
}
