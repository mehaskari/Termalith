//! Slows down password guessing. After a few wrong logins an address has to
//! wait, longer each time, before the server looks at another one. The wait
//! holds for right passwords too: a server that only delayed its "no" would
//! still confirm a right guess at once.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Wrong logins in a row that cost nothing (typing mistakes).
const FREE_TRIES: u32 = 5;
const LONGEST_WAIT: Duration = Duration::from_secs(30);
/// An address starts fresh after this long without a wrong login.
const FORGET: Duration = Duration::from_secs(600);
/// Addresses remembered at once.
const MAX_ADDRESSES: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    Ok,
    Wrong,
    /// Not checked: this address has to wait this long.
    Wait(Duration),
}

struct Failures {
    count: u32,
    last: Instant,
}

impl Failures {
    fn wait_left(&self, now: Instant) -> Option<Duration> {
        let over = self.count.checked_sub(FREE_TRIES)?;
        let wait = Duration::from_secs(1 << over.min(5)).min(LONGEST_WAIT);
        wait.checked_sub(now.duration_since(self.last))
            .filter(|d| !d.is_zero())
    }
}

#[derive(Default)]
pub(crate) struct LoginGuard {
    failures: Mutex<HashMap<IpAddr, Failures>>,
}

impl LoginGuard {
    /// Judges a login from `peer`; `right` says whether it matches. Checked
    /// and counted in one step, so parallel guesses get no extra tries.
    pub fn check(&self, peer: IpAddr, right: bool) -> Verdict {
        self.check_at(peer, right, Instant::now())
    }

    fn check_at(&self, peer: IpAddr, right: bool, now: Instant) -> Verdict {
        let mut map = self.failures.lock().unwrap_or_else(|e| e.into_inner());
        if map
            .get(&peer)
            .is_some_and(|f| now.duration_since(f.last) > FORGET)
        {
            map.remove(&peer);
        }
        if let Some(wait) = map.get(&peer).and_then(|f| f.wait_left(now)) {
            return Verdict::Wait(wait);
        }
        if right {
            map.remove(&peer);
            return Verdict::Ok;
        }
        if map.len() >= MAX_ADDRESSES && !map.contains_key(&peer) {
            let oldest = map.iter().min_by_key(|(_, f)| f.last).map(|(ip, _)| *ip);
            if let Some(ip) = oldest {
                map.remove(&ip);
            }
        }
        let f = map.entry(peer).or_insert(Failures {
            count: 0,
            last: now,
        });
        f.count = f.count.saturating_add(1);
        f.last = now;
        Verdict::Wrong
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(n: u32) -> IpAddr {
        IpAddr::V4(n.into())
    }

    #[test]
    fn waits_grow_and_end() {
        let g = LoginGuard::default();
        let mut now = Instant::now();
        for _ in 0..FREE_TRIES {
            assert_eq!(g.check_at(ip(1), false, now), Verdict::Wrong);
        }
        // The right password has to wait as well, others do not.
        assert!(matches!(g.check_at(ip(1), true, now), Verdict::Wait(_)));
        assert_eq!(g.check_at(ip(2), true, now), Verdict::Ok);
        let mut waits = Vec::new();
        for _ in 0..8 {
            let Verdict::Wait(d) = g.check_at(ip(1), false, now) else {
                panic!("must wait")
            };
            waits.push(d.as_secs());
            now += d;
            assert_eq!(g.check_at(ip(1), false, now), Verdict::Wrong);
        }
        assert_eq!(waits, [1, 2, 4, 8, 16, 30, 30, 30]);
        now += LONGEST_WAIT;
        assert_eq!(g.check_at(ip(1), true, now), Verdict::Ok);
        assert_eq!(g.check_at(ip(1), false, now), Verdict::Wrong);
        assert_eq!(g.check_at(ip(1), true, now), Verdict::Ok, "count restarted");
    }

    #[test]
    fn memory_is_bounded() {
        let g = LoginGuard::default();
        let now = Instant::now();
        for n in 0..(MAX_ADDRESSES as u32 + 50) {
            g.check_at(ip(n), false, now);
        }
        assert_eq!(g.failures.lock().unwrap().len(), MAX_ADDRESSES);
    }
}
