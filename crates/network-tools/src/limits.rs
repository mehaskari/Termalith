//! How many sockets and files this process may have open. macOS starts apps
//! from the Finder with a limit of 256, which a network scan alone exceeds.

/// What `raise_open_file_limit` asks for (the most macOS accepts).
#[cfg(unix)]
const WANTED: u64 = 10_240;

/// Raises this process's limit on open files as far as the system allows
/// without admin rights. Call it once, at start.
pub fn raise_open_file_limit() {
    #[cfg(unix)]
    {
        use nix::sys::resource::{Resource, getrlimit, setrlimit};
        if let Ok((soft, hard)) = getrlimit(Resource::RLIMIT_NOFILE) {
            let wanted = hard.min(WANTED);
            if soft < wanted {
                // Best effort: scans keep to the limit that applies.
                let _ = setrlimit(Resource::RLIMIT_NOFILE, wanted, hard);
            }
        }
    }
}

/// How many of `wanted` sockets a scan may open at once, leaving room for
/// the app's own connections and files.
pub(crate) fn sockets_for_scan(wanted: usize) -> usize {
    #[cfg(unix)]
    {
        use nix::sys::resource::{Resource, getrlimit};
        let soft = getrlimit(Resource::RLIMIT_NOFILE).map_or(256, |(soft, _)| soft);
        share_of(soft, wanted)
    }
    #[cfg(not(unix))]
    {
        wanted
    }
}

#[cfg(unix)]
fn share_of(limit: u64, wanted: usize) -> usize {
    usize::try_from(limit / 2).map_or(wanted, |half| half.clamp(16, wanted.max(16)))
}

/// The process or the system has no more file handles right now.
pub(crate) fn out_of_handles(e: &std::io::Error) -> bool {
    // EMFILE and ENFILE have these numbers on every Unix.
    cfg!(unix) && matches!(e.raw_os_error(), Some(23 | 24))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_scan_takes_at_most_half_of_the_open_files() {
        assert_eq!(share_of(256, 960), 128);
        assert_eq!(share_of(10_240, 960), 960);
        assert_eq!(share_of(u64::MAX, 960), 960);
        assert_eq!(share_of(8, 960), 16);
    }

    #[test]
    fn the_limit_is_raised() {
        use nix::sys::resource::{Resource, getrlimit};
        raise_open_file_limit();
        let (soft, hard) = getrlimit(Resource::RLIMIT_NOFILE).unwrap();
        assert!(soft >= hard.min(WANTED), "{soft} of {hard}");
    }
}
