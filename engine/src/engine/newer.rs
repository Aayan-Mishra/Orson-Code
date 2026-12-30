//! Whether there's a newer Orson. The list that comes with each release says so. Getting it tells
//! nobody anything about the user, and nothing is downloaded or changed.

use super::*;
use crate::check::numbers;

/// The installer reads this too.
pub const LIST: &str = "https://github.com/Aayan-Mishra/Orson-Code/releases/latest/download/latest.txt";
const HOUR: i64 = 60 * 60 * 1000;
/// How often to see whether it's time to look. A computer that was asleep catches up this way.
const EVERY: Duration = Duration::from_secs(10 * 60);

#[derive(Default)]
pub(super) struct Newer { list: Option<String>, next: i64, version: Option<String> }

/// The version in the list, if it's newer than `have`.
fn newer(list: &str, have: &str) -> Option<String> {
    let (version, n) = numbers(list.lines().find_map(|l| l.trim().strip_prefix("version="))?)?;
    (n > numbers(have)?.1).then_some(version)
}

impl Engine {
    /// Look now, and about once a day from then on.
    pub fn look_for_newer(&self, list: &str) {
        self.newer.hold().list = Some(list.into());
        let me = self.me.clone();
        std::thread::spawn(move || while let Some(e) = me.upgrade() { e.look_if_due(); drop(e); std::thread::sleep(EVERY); });
    }
    fn look_if_due(&self) {
        if !self.settings().tell_new { return; }
        let list = {
            let mut n = self.newer.hold();
            if now() < n.next { return; }
            // Without a connection, sooner than tomorrow is better.
            n.next = now() + HOUR;
            n.list.clone()
        };
        let Some(text) = list.and_then(|l| local::text(&l, 15, 20_000)) else { return };
        self.newer.hold().next = now() + 24 * HOUR;
        self.set_newer(newer(&text, crate::link::VERSION));
    }
    /// The user wants to hear about new versions, or doesn't any more.
    pub(super) fn tell_newer(&self, yes: bool) {
        if !yes { return self.set_newer(None); }
        self.newer.hold().next = 0;
        let e = self.arc();
        std::thread::spawn(move || e.look_if_due());
    }
    fn set_newer(&self, version: Option<String>) {
        // They may have changed their mind while it was looking.
        let version = version.filter(|_| self.settings().tell_new);
        let mut n = self.newer.hold();
        if n.version == version { return; }
        n.version = version.clone();
        (self.push)(Push::Newer { version });
    }
    pub(super) fn newer_version(&self) -> Option<String> { self.newer.hold().version.clone() }
}

#[cfg(test)]
mod tests {
    use super::newer;
    #[test]
    fn only_a_higher_version_is_newer() {
        let list = |v: &str| format!("version={v}\nmacos-arm64=a.tar.gz 1 ff\n");
        assert_eq!(newer(&list("0.3.1"), "0.3.0").as_deref(), Some("0.3.1"));
        assert_eq!(newer(&list("0.10.0"), "0.9.9").as_deref(), Some("0.10.0"));
        for old in ["0.3.0", "0.2.9", "0.0.1"] { assert_eq!(newer(&list(old), "0.3.0"), None); }
        // Whatever else is at that address isn't a version.
        for junk in ["", "<html>9.9.9</html>", "version=", "version=soon", "version=9", "Version 9.9.9"] { assert_eq!(newer(junk, "0.3.0"), None, "{junk}"); }
        assert_eq!(newer("version=9.9.9<script>alert(1)</script>", "0.3.0").as_deref(), Some("9.9.9"), "only its numbers");
    }
}
