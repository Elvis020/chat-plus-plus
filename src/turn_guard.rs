//! In-turn Tabu execution-graph circuit breaker (`TurnGraphGuard`).
//!
//! Tracks `tree_epoch` (incremented on every completed file mutation) across
//! live tool updates within a single turn to catch:
//! - Repeat identical `Read` scans against an unchanged file tree.
//! - Repeat pure `Execute` checks (`cargo check`, `tsc`, `rg`, `git status`)
//!   against an unchanged file tree.
//! - Non-descending edit loops (`>= 5` edits on one file in one turn) and
//!   consecutive failed `Edit` anchor mismatches (`>= 2`).

use crate::agent::{Kind, Status};
use std::collections::HashMap;

/// Outcome of inspecting a live tool step inside the current turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GuardVerdict {
    Allow,
    MemoizedRead { prev_step: usize, path: String },
    MemoizedExec { prev_step: usize, cmd: String },
    TripCircuitBreaker {
        reason: String,
        target: String,
        hint: String,
    },
}

/// Per-turn state machine detecting loops and redundant probes in real time.
#[derive(Clone, Debug, Default)]
pub struct TurnGraphGuard {
    step: usize,
    tree_epoch: u64,
    seen_reads: HashMap<(String, u64), (usize, u32)>,
    seen_execs: HashMap<(String, u64), usize>,
    same_file_edit_streak: HashMap<String, u32>,
    failed_edit_streak: u32,
    tripped_notices: Vec<String>,
}

fn is_pure_check_command(cmd: &str) -> bool {
    let lower = cmd.trim().to_ascii_lowercase();
    [
        "cargo check",
        "cargo test",
        "cargo clippy",
        "tsc",
        "rg ",
        "git status",
        "git diff",
        "node --check",
    ]
    .iter()
    .any(|pfx| lower.starts_with(pfx))
}

fn normalize_cmd(cmd: &str) -> String {
    cmd.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl TurnGraphGuard {
    /// Inspect one settled (`Done` or `Failed`) tool step and return a [`GuardVerdict`].
    pub fn observe_tool(
        &mut self,
        kind: Kind,
        status: Status,
        title: &str,
        primary_path: Option<&str>,
    ) -> GuardVerdict {
        if !matches!(status, Status::Done | Status::Failed) {
            return GuardVerdict::Allow;
        }
        self.step = self.step.saturating_add(1);
        let cur_step = self.step;

        match kind {
            Kind::Edit | Kind::Delete | Kind::Move => {
                if status == Status::Failed {
                    self.failed_edit_streak = self.failed_edit_streak.saturating_add(1);
                    if self.failed_edit_streak >= 2 {
                        let target = primary_path.unwrap_or(title).to_owned();
                        let line = format!("stale_anchor_edit_fail:{target}");
                        if !self.tripped_notices.contains(&line) {
                            self.tripped_notices.push(line);
                        }
                        return GuardVerdict::TripCircuitBreaker {
                            reason: "stale_anchor_edit_fail".to_owned(),
                            target,
                            hint: "re-slice with ast_slice(hashline=true) and apply via xpatch".to_owned(),
                        };
                    }
                    return GuardVerdict::Allow;
                }

                self.tree_epoch = self.tree_epoch.saturating_add(1);
                self.failed_edit_streak = 0;
                if let Some(path) = primary_path {
                    let count = self
                        .same_file_edit_streak
                        .entry(path.to_owned())
                        .or_insert(0);
                    *count = count.saturating_add(1);
                    if *count >= 5 {
                        let line = format!("edit_loop:{path}x{count}");
                        if !self.tripped_notices.contains(&line) {
                            self.tripped_notices.push(line);
                        }
                        return GuardVerdict::TripCircuitBreaker {
                            reason: format!("edit_loop({count}x)"),
                            target: path.to_owned(),
                            hint: "batch remaining hunks in one xpatch call before re-running checks".to_owned(),
                        };
                    }
                }
                GuardVerdict::Allow
            }
            Kind::Read => {
                let target = primary_path.unwrap_or(title).to_owned();
                let key = (target.clone(), self.tree_epoch);
                let entry = self.seen_reads.entry(key).or_insert((cur_step, 0));
                entry.1 = entry.1.saturating_add(1);
                if entry.1 >= 3 {
                    return GuardVerdict::MemoizedRead {
                        prev_step: entry.0,
                        path: target,
                    };
                }
                GuardVerdict::Allow
            }
            Kind::Execute => {
                let norm = normalize_cmd(title);
                if !is_pure_check_command(&norm) {
                    return GuardVerdict::Allow;
                }
                let key = (norm.clone(), self.tree_epoch);
                if let Some(&prev_step) = self.seen_execs.get(&key) {
                    return GuardVerdict::MemoizedExec {
                        prev_step,
                        cmd: norm,
                    };
                }
                self.seen_execs.insert(key, cur_step);
                GuardVerdict::Allow
            }
            _ => GuardVerdict::Allow,
        }
    }

    /// Compact `-DEAD` signatures recorded during this turn for `@SBR/1` export.
    pub fn summary_dead_lines(&self) -> Vec<String> {
        self.tripped_notices.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memoizes_repeated_reads_and_unchanged_tree_checks() {
        let mut g = TurnGraphGuard::default();
        assert_eq!(
            g.observe_tool(Kind::Read, Status::Done, "Read a.rs", Some("src/a.rs")),
            GuardVerdict::Allow
        );
        assert_eq!(
            g.observe_tool(Kind::Read, Status::Done, "Read a.rs", Some("src/a.rs")),
            GuardVerdict::Allow
        );
        assert!(matches!(
            g.observe_tool(Kind::Read, Status::Done, "Read a.rs", Some("src/a.rs")),
            GuardVerdict::MemoizedRead { prev_step: 1, .. }
        ));

        assert_eq!(
            g.observe_tool(Kind::Execute, Status::Done, "cargo check --offline", None),
            GuardVerdict::Allow
        );
        assert!(matches!(
            g.observe_tool(Kind::Execute, Status::Done, "cargo   check --offline", None),
            GuardVerdict::MemoizedExec { .. }
        ));

        // After an edit mutates the tree, the same check is allowed again.
        assert_eq!(
            g.observe_tool(Kind::Edit, Status::Done, "Edit a.rs", Some("src/a.rs")),
            GuardVerdict::Allow
        );
        assert_eq!(
            g.observe_tool(Kind::Execute, Status::Done, "cargo check --offline", None),
            GuardVerdict::Allow
        );
    }

    #[test]
    fn trips_circuit_breaker_on_edit_loops_and_failed_anchor_streaks() {
        let mut g = TurnGraphGuard::default();
        for _ in 0..4 {
            assert_eq!(
                g.observe_tool(Kind::Edit, Status::Done, "Edit x.rs", Some("src/x.rs")),
                GuardVerdict::Allow
            );
        }
        assert!(matches!(
            g.observe_tool(Kind::Edit, Status::Done, "Edit x.rs", Some("src/x.rs")),
            GuardVerdict::TripCircuitBreaker { .. }
        ));
        assert!(!g.summary_dead_lines().is_empty());

        let mut g2 = TurnGraphGuard::default();
        assert_eq!(
            g2.observe_tool(Kind::Edit, Status::Failed, "Edit y.rs", Some("src/y.rs")),
            GuardVerdict::Allow
        );
        assert!(matches!(
            g2.observe_tool(Kind::Edit, Status::Failed, "Edit y.rs", Some("src/y.rs")),
            GuardVerdict::TripCircuitBreaker { .. }
        ));
    }
}
