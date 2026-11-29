//! Windows: the built-in yserver (ADR-047) starts on :0 with Termalith's
//! cookie and refuses any other. TERMALITH_TEST_YSERVER names a yserver.exe
//! from scripts/fetch-yserver.ps1 (CI). yserver needs Windows 11 and Vulkan
//! 1.3; with TERMALITH_REQUIRE_YSERVER unset, a machine without them only
//! reports why.

#![cfg(windows)]

use std::net::SocketAddr;
use std::path::PathBuf;

use app_core::xserver::{DISPLAY_PORT, LocalXServer, XTarget, x11_accepts};

#[test]
fn built_in_yserver_starts_with_the_cookie() {
    let Some(exe) = std::env::var_os("TERMALITH_TEST_YSERVER").map(PathBuf::from) else {
        eprintln!("TERMALITH_TEST_YSERVER not set; skipped");
        return;
    };
    let server = LocalXServer::default();
    server.set_built_in(Some(exe));
    assert!(server.has_built_in());
    let dir = std::env::temp_dir().join(format!("termalith-x-{}", std::process::id()));
    match server.ensure(&dir) {
        Ok(XTarget::Started { cookie }) => {
            let addr = SocketAddr::from(([127, 0, 0, 1], DISPLAY_PORT));
            assert!(x11_accepts(addr, &cookie).unwrap(), "our cookie");
            let wrong = vec![0u8; cookie.len()];
            assert!(
                !x11_accepts(addr, &wrong).unwrap(),
                "any other cookie is refused"
            );
            eprintln!("yserver runs on :0 and checks the cookie");
            server.stop();
        }
        Ok(XTarget::Running) => panic!("something already listens on :0"),
        Err(e) => {
            eprintln!("yserver did not start here: {e}");
            assert!(
                std::env::var_os("TERMALITH_REQUIRE_YSERVER").is_none(),
                "required: {e}"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
