//! Compiled runtime opcode rules (`RuleIR`) and canonical SHA-256 `FixCache`.
//!
//! Replaces prose advisory bullets with deterministic Rust-evaluated predicates
//! (`MissingPath`, `InnerLoopBuildCmd`, `DiagFingerprint`) and an episodic-to-
//! procedural `Fail -> Edit -> Pass` patch-delta cache persisted inside
//! `project_memory(kind = "fix_cache")` (zero SQLite schema migration).

use crate::{
    agent::{Kind, Status},
    model::Block,
    store::Store,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

pub const FIX_CACHE_KIND: &str = "fix_cache";

/// Compiled trigger predicate evaluated deterministically in Rust (0 LLM tokens).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TriggerPred {
    MissingPath(String),
    InnerLoopBuildCmd(String),
    DiagFingerprint(String),
    PathGlob(String),
}

/// Action opcode emitted when a [`TriggerPred`] matches.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActionOpcode {
    ShortCircuitMissingPath { alternatives: Vec<String> },
    SuggestFastCheck { fast_cmd: String },
    InjectFixDelta { sig: String, before: String, after: String },
}

/// Verified canonical error-signature -> patch-delta record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FixDeltaEntry {
    pub sig: String,
    pub path_glob: String,
    pub error_code: String,
    pub before_pattern: String,
    pub after_pattern: String,
    pub hit_count: u32,
    pub pass_count: u32,
}

/// When an agent probes a missing guidance/config file (e.g. `AGENTS.md`),
/// return the actual guidance files that exist in `root`.
pub fn evaluate_missing_path_rule(root: &Path, missing_rel: &str) -> Option<ActionOpcode> {
    let lower = missing_rel.to_ascii_lowercase();
    let is_doc_probe = lower.ends_with("agents.md")
        || lower.ends_with("claude.md")
        || lower.ends_with("gemini.md")
        || lower.ends_with("contributing.md");
    if !is_doc_probe {
        return None;
    }
    let candidates = [
        "README.md",
        ".codebase-indexer/docs/architecture.md",
        ".codebase-indexer/docs/implementation.md",
        "docs/README.md",
    ];
    let alternatives: Vec<String> = candidates
        .into_iter()
        .filter(|rel| root.join(rel).is_file())
        .map(str::to_owned)
        .collect();
    Some(ActionOpcode::ShortCircuitMissingPath { alternatives })
}

/// Detect heavy full-bundle inner-loop builds when a faster type/compile check exists.
pub fn evaluate_inner_loop_build_rule(root: &Path, cmd: &str) -> Option<ActionOpcode> {
    let lower = cmd.to_ascii_lowercase();
    let is_heavy = lower.contains("npm run build")
        || lower.contains("bun run build")
        || lower.contains("pnpm build")
        || lower.contains("cargo build --release");
    if !is_heavy {
        return None;
    }
    let (bin, args) = crate::shadow_verifier::detect_fast_check_command(root)?;
    Some(ActionOpcode::SuggestFastCheck {
        fast_cmd: format!("{bin} {}", args.join(" ")),
    })
}

/// Normalize a compiler/linter diagnostic into a stable 12-hex SHA-256 fingerprint
/// by stripping file paths, line/column numbers, and quoted concrete identifiers.
pub fn canonical_diag_fingerprint(tool: &str, error_code: &str, message: &str) -> String {
    let mut norm = String::with_capacity(message.len());
    let mut in_quote = false;
    for ch in message.chars() {
        if matches!(ch, '`' | '\'' | '"') {
            in_quote = !in_quote;
            if in_quote {
                norm.push('_');
            }
            continue;
        }
        if in_quote {
            continue;
        }
        if ch.is_ascii_digit() {
            continue;
        }
        if ch.is_ascii_alphanumeric() || ch == ' ' || ch == ':' || ch == '[' || ch == ']' {
            norm.push(ch.to_ascii_lowercase());
        }
    }
    let collapsed = norm.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut hasher = Sha256::new();
    hasher.update(tool.trim().to_ascii_lowercase().as_bytes());
    hasher.update(b"|");
    hasher.update(error_code.trim().to_ascii_uppercase().as_bytes());
    hasher.update(b"|");
    hasher.update(collapsed.as_bytes());
    let hex_digest = hex::encode(hasher.finalize());
    format!("fx_{}", &hex_digest[..12])
}

/// Persist or merge a `FixDeltaEntry` into `project_memory(kind = "fix_cache")`.
pub fn record_fix_delta(store: &Store, root: &Path, mut entry: FixDeltaEntry) {
    if entry.sig.is_empty() || (entry.before_pattern.is_empty() && entry.after_pattern.is_empty()) {
        return;
    }
    if let Some(prev) = lookup_fix_delta(store, root, &entry.sig) {
        entry.hit_count = prev.hit_count.saturating_add(entry.hit_count.max(1));
        entry.pass_count = prev.pass_count.saturating_add(entry.pass_count);
    }
    if let Ok(json) = serde_json::to_string(&entry) {
        let _ = store.save_project_memory(root, FIX_CACHE_KIND, &entry.sig, &json);
    }
}

/// Look up a cached `FixDeltaEntry` by canonical fingerprint via an open `Store`.
pub fn lookup_fix_delta(store: &Store, root: &Path, sig: &str) -> Option<FixDeltaEntry> {
    store
        .load_project_memory(root, 200)
        .ok()?
        .into_iter()
        .find(|(kind, key, _)| kind == FIX_CACHE_KIND && key == sig)
        .and_then(|(_, _, val)| serde_json::from_str(&val).ok())
}

/// Read-only `FixCache` lookup directly against `chat.db` (used inside `shadow_verifier`).
pub fn lookup_fix_delta_from_db(root: &Path, sig: &str) -> Option<FixDeltaEntry> {
    let db_path = crate::settings::dir()?.join("chat.db");
    if !db_path.is_file() {
        return None;
    }
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = rusqlite::Connection::open_with_flags(&db_path, flags).ok()?;
    let _ = conn.busy_timeout(std::time::Duration::from_millis(50));
    let root_str = root.to_string_lossy();
    let json: String = conn
        .query_row(
            "SELECT value FROM project_memory WHERE project_root = ?1 AND kind = ?2 AND key = ?3",
            rusqlite::params![root_str.as_ref(), FIX_CACHE_KIND, sig],
            |r| r.get(0),
        )
        .ok()?;
    serde_json::from_str(&json).ok()
}

/// Machine-compact hint embedded into `#DIAG1` repair prompts (`<= 180` bytes).
pub fn format_prior_delta_hint(entry: &FixDeltaEntry) -> String {
    let b: String = entry.before_pattern.chars().take(60).collect();
    let a: String = entry.after_pattern.chars().take(60).collect();
    format!(
        "@PRIOR_DELTA[sig={} pass={}/{}]{{-{b} +{a}}}",
        entry.sig, entry.pass_count, entry.hit_count
    )
}

fn extract_error_code_and_line(output: &str) -> Option<(String, String)> {
    for line in output.lines() {
        let t = line.trim();
        if let Some(idx) = t.find("error[")
            && let Some(end) = t[idx + 6..].find(']')
        {
            return Some((t[idx + 6..idx + 6 + end].to_owned(), t.to_owned()));
        }
        if let Some(idx) = t.find("error TS") {
            let code: String = t[idx + 6..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric())
                .collect();
            if !code.is_empty() {
                return Some((code, t.to_owned()));
            }
        }
        if t.contains("SyntaxError:") {
            return Some(("SyntaxError".to_owned(), t.to_owned()));
        }
    }
    None
}

fn first_changed_pair(old: &str, new: &str) -> (String, String) {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let mut i = 0;
    while i < old_lines.len() && i < new_lines.len() && old_lines[i] == new_lines[i] {
        i += 1;
    }
    let before = old_lines.get(i).copied().unwrap_or("").trim().chars().take(80).collect();
    let after = new_lines.get(i).copied().unwrap_or("").trim().chars().take(80).collect();
    (before, after)
}

/// Distill `Fail -> Edit -> Pass` transitions from a completed turn's blocks,
/// catching both `Status::Failed` calls AND `2>&1 || true` masked error stdout.
pub fn distill_fix_deltas_from_turn(root: &Path, blocks: &[Block]) -> Vec<FixDeltaEntry> {
    let mut out = Vec::new();
    let mut pending_err: Option<(String, String)> = None;
    let mut pending_edit: Option<(String, String, String)> = None;

    for block in blocks {
        let Block::Tool(call) = block else { continue };
        match call.kind {
            Kind::Execute => {
                let err_pair = extract_error_code_and_line(&call.output);
                if call.status == Status::Failed || err_pair.is_some() {
                    if let Some(pair) = err_pair {
                        pending_err = Some(pair);
                        pending_edit = None;
                    }
                } else if call.status == Status::Done
                    && let (Some((code, line)), Some((path_glob, before, after))) =
                        (pending_err.take(), pending_edit.take())
                {
                    let sig = canonical_diag_fingerprint("exec", &code, &line);
                    out.push(FixDeltaEntry {
                        sig,
                        path_glob,
                        error_code: code,
                        before_pattern: before,
                        after_pattern: after,
                        hit_count: 1,
                        pass_count: 1,
                    });
                }
            }
            Kind::Edit if call.status == Status::Done && pending_err.is_some() => {
                if let Some(diff) = call.diffs.first() {
                    let rel = diff
                        .path
                        .strip_prefix(root)
                        .unwrap_or(diff.path.as_path())
                        .to_string_lossy()
                        .replace('\\', "/");
                    let (before, after) =
                        first_changed_pair(diff.old.as_deref().unwrap_or(""), &diff.new);
                    if !before.is_empty() || !after.is_empty() {
                        pending_edit = Some((rel, before, after));
                    }
                }
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::FileDiff;
    use crate::model::ToolCall;
    use std::path::PathBuf;

    #[test]
    fn canonical_fingerprint_normalizes_paths_lines_and_identifiers() {
        let a = canonical_diag_fingerprint(
            "rustc",
            "E0308",
            "expected `u64`, found `&str` at line 42",
        );
        let b = canonical_diag_fingerprint(
            "rustc",
            "E0308",
            "expected `String`, found `i32` at line 999",
        );
        assert!(a.starts_with("fx_"));
        assert_eq!(a, b);
    }

    #[test]
    fn missing_path_and_inner_loop_build_rules_fire() {
        let dir = std::env::temp_dir().join(format!("chat-rule-engine-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("README.md"), "# Demo\n").unwrap();
        std::fs::write(dir.join("Cargo.toml"), "[package]\nname=\"demo\"\n").unwrap();

        match evaluate_missing_path_rule(&dir, "AGENTS.md") {
            Some(ActionOpcode::ShortCircuitMissingPath { alternatives }) => {
                assert_eq!(alternatives, vec!["README.md"]);
            }
            other => panic!("expected ShortCircuitMissingPath, got {other:?}"),
        }

        match evaluate_inner_loop_build_rule(&dir, "cargo build --release") {
            Some(ActionOpcode::SuggestFastCheck { fast_cmd }) => {
                assert!(fast_cmd.contains("cargo check"));
            }
            other => panic!("expected SuggestFastCheck, got {other:?}"),
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn distill_fix_deltas_captures_masked_or_true_fail_edit_pass_and_persists() {
        let dir = std::env::temp_dir().join(format!("chat-fixcache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open_in(&dir).unwrap();

        let blocks = vec![
            Block::Tool(ToolCall {
                id: "1".into(),
                title: "cargo check 2>&1 || true".into(),
                kind: Kind::Execute,
                // Masked exit code (`Done`) must still be detected!
                status: Status::Done,
                diffs: Vec::new(),
                output: "error[E0308]: mismatched types\n  --> src/lib.rs:2:5\n".into(),
                locations: Vec::new(),
                subagent: None,
            }),
            Block::Tool(ToolCall {
                id: "2".into(),
                title: "Edit src/lib.rs".into(),
                kind: Kind::Edit,
                status: Status::Done,
                diffs: vec![FileDiff {
                    path: dir.join("src/lib.rs"),
                    old: Some("let x: u64 = \"1\";\n".into()),
                    new: "let x: u64 = 1;\n".into(),
                }],
                output: String::new(),
                locations: vec![PathBuf::from("src/lib.rs")],
                subagent: None,
            }),
            Block::Tool(ToolCall {
                id: "3".into(),
                title: "cargo check".into(),
                kind: Kind::Execute,
                status: Status::Done,
                diffs: Vec::new(),
                output: "Finished dev\n".into(),
                locations: Vec::new(),
                subagent: None,
            }),
        ];

        let deltas = distill_fix_deltas_from_turn(&dir, &blocks);
        assert_eq!(deltas.len(), 1);
        assert_eq!(deltas[0].error_code, "E0308");
        assert!(format_prior_delta_hint(&deltas[0]).starts_with("@PRIOR_DELTA[sig=fx_"));

        record_fix_delta(&store, &dir, deltas[0].clone());
        record_fix_delta(&store, &dir, deltas[0].clone());
        let loaded = lookup_fix_delta(&store, &dir, &deltas[0].sig).unwrap();
        assert_eq!(loaded.hit_count, 2);
        assert_eq!(loaded.pass_count, 2);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
