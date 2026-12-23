//! Which terminal pane a process runs in. herdr and tmux put the pane's id in
//! the environment of everything they start, so the agent's own environment
//! says it: `HERDR_PANE_ID` or `TMUX_PANE`.

use fleet_core::store::Pane;
use std::collections::BTreeMap;

/// The pane of each process that has one.
pub fn of(pids: &[u32]) -> BTreeMap<u32, Pane> {
    let mut out = BTreeMap::new();
    if pids.is_empty() {
        return out;
    }
    #[cfg(target_os = "linux")]
    for &pid in pids {
        if let Ok(raw) = std::fs::read(format!("/proc/{pid}/environ")) {
            let env = String::from_utf8_lossy(&raw);
            if let Some(p) = pane_in(env.split('\0')) {
                out.insert(pid, p);
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        // BSD ps prints the environment after the command with -E.
        let list = pids
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let Ok(o) = std::process::Command::new("ps")
            .args(["-wwE", "-o", "pid=,command=", "-p", &list])
            .output()
        else {
            return out;
        };
        for line in String::from_utf8_lossy(&o.stdout).lines() {
            let line = line.trim_start();
            let Some((pid, rest)) = line.split_once(' ') else {
                continue;
            };
            if let (Ok(pid), Some(p)) = (pid.parse(), pane_in(rest.split(' '))) {
                out.insert(pid, p);
            }
        }
    }
    out
}

/// The pane named among `KEY=value` words; herdr's wins, since herdr may run
/// inside tmux.
fn pane_in<'a>(words: impl Iterator<Item = &'a str>) -> Option<Pane> {
    let mut tmux = None;
    for w in words {
        if let Some(id) = w.strip_prefix("HERDR_PANE_ID=").filter(|v| !v.is_empty()) {
            return Some(Pane {
                mux: "herdr".into(),
                id: id.into(),
            });
        }
        if let Some(id) = w.strip_prefix("TMUX_PANE=").filter(|v| !v.is_empty()) {
            tmux = Some(Pane {
                mux: "tmux".into(),
                id: id.into(),
            });
        }
    }
    tmux
}

/// Does `wanted` name this pane? Either the bare id or `mux:id`.
pub fn matches(p: &Pane, wanted: &str) -> bool {
    wanted == p.id
        || wanted
            .split_once(':')
            .is_some_and(|(m, id)| m == p.mux && id == p.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn herdr_wins_over_tmux() {
        let p =
            pane_in("claude --x TMUX_PANE=%3 HERDR_PANE_ID=w32:pE6 HOME=/h".split(' ')).unwrap();
        assert_eq!((p.mux.as_str(), p.id.as_str()), ("herdr", "w32:pE6"));
        let p = pane_in("claude TMUX_PANE=%3".split(' ')).unwrap();
        assert_eq!((p.mux.as_str(), p.id.as_str()), ("tmux", "%3"));
        assert_eq!(pane_in("claude HOME=/h".split(' ')), None);
    }

    #[test]
    fn a_pane_is_named_bare_or_with_its_mux() {
        let p = Pane {
            mux: "herdr".into(),
            id: "w32:pE6".into(),
        };
        assert!(matches(&p, "w32:pE6"));
        assert!(matches(&p, "herdr:w32:pE6"));
        assert!(!matches(&p, "tmux:w32:pE6"));
        assert!(!matches(&p, "w32:pE7"));
    }
}
