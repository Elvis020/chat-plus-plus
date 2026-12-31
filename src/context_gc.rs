//! Dead-context garbage collection analyzer and clean-handoff brief builder.
//! Quantifies wasted tokens in a thread (superseded file reads, stale large
//! tool/shell outputs, and resolved thought blocks) and synthesizes a compact
//! continuation brief for fresh-context handoffs.

use crate::{
    agent::{Kind, Step},
    codebase_index,
    context_pack::clamp_summary,
    model::{Block, Thread, ToolCall},
};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

/// Outputs larger than 8,000 bytes (~2,000 tokens) from earlier turns are
/// considered stale candidates for context GC.
const STALE_OUTPUT_BYTES: usize = 8_000;
const MAX_HANDOFF_BRIEF_BYTES: usize = 16_000;
const MAX_USER_GOAL_BYTES: usize = 4_000;
const MAX_LAST_REPLY_BYTES: usize = 4_000;
const MAX_DIFF_SUMMARY_BYTES: usize = 4_000;
const MAX_LSP_ERROR_LINES: usize = 10;
/// Idle gap (seconds) after which provider prompt caches have likely expired,
/// making a fold into `@SBR/1` free of KV-cache invalidation cost.
pub const COLD_TTL_SECS: i64 = 300;
const MAX_SBR_BYTES: usize = 9_600;
const MAX_HOT_FILES: usize = 3;
const MAX_HOT_LINES_PER_FILE: usize = 24;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeadContextReport {
    pub dead_tokens: u64,
    pub dead_pct: u8,
    pub superseded_reads: usize,
    pub stale_tool_outputs: usize,
    pub total_estimated_tokens: u64,
}

fn estimate_tokens(bytes: usize) -> u64 {
    (bytes as u64).div_ceil(4)
}

fn tool_output_bytes(call: &ToolCall) -> usize {
    let diff_bytes: usize = call
        .diffs
        .iter()
        .map(|d| crate::model::changed_diff_bytes(d.old.as_deref().unwrap_or(""), &d.new))
        .sum();
    call.output.len() + diff_bytes
}

/// True when the thread has been idle past the provider cache TTL cliff and
/// carries enough dead context that folding into `@SBR/1` saves uncached prefill.
pub fn should_fold_on_ttl_cliff(last_activity_ms: Option<i64>, now_ms: i64, dead_tokens: u64) -> bool {
    let Some(last) = last_activity_ms else {
        return false;
    };
    now_ms.saturating_sub(last) >= COLD_TTL_SECS * 1_000 && dead_tokens >= 25_000
}

fn sbr_line_hash_2(line: &str) -> String {
    let h = crate::worktree_tool::line_hash_2(line);
    let mut s = String::with_capacity(2);
    s.push(h[0]);
    s.push(h[1]);
    s
}

/// Build a zero-prose `@SBR/1` Symbolic Belief-State Register (`<= 9,600` bytes)
/// pre-loading top active `#HL1` file slices into `!HOT_WORKING_SET` so the
/// fresh/compacted session launches already warm.
pub fn build_sbr_handoff(
    thread: &Thread,
    root: Option<&Path>,
    lsp_errors: &[String],
    shadow: Option<&crate::shadow_verifier::ShadowVerifyResult>,
) -> String {
    let mut out = vec![format!(
        "@SBR/1 thread={} turns={}",
        thread.id,
        thread.turn_history.len()
    )];

    if let Some(goal) = thread.blocks.iter().rev().find_map(|b| match b {
        Block::User(msg) if !msg.text.trim().is_empty() => Some(msg.text.trim().to_string()),
        _ => None,
    }) {
        let clamped = clamp_summary(goal.replace('\n', " "), 1_200);
        out.push(format!("!GOAL {clamped}"));
    }

    if !thread.plan.is_empty() {
        out.push("!PLAN".to_owned());
        for (step, label) in &thread.plan {
            let code = match step {
                Step::Done => "1",
                Step::Doing => "~",
                Step::Todo => "0",
            };
            out.push(format!("{code}|{}", label.trim()));
        }
    }

    if let Some(res) = shadow {
        let status = match &res.status {
            crate::shadow_verifier::ShadowVerifyStatus::Passed => "PASS".to_owned(),
            crate::shadow_verifier::ShadowVerifyStatus::Failed { error_count, .. } => {
                format!("FAIL({error_count})")
            }
            crate::shadow_verifier::ShadowVerifyStatus::NoOracle => "NO_ORACLE".to_owned(),
            crate::shadow_verifier::ShadowVerifyStatus::InfraFault { .. } => "INFRA".to_owned(),
        };
        out.push(format!(
            "!VERIFY orc={} status={} ms={}",
            res.check_name.replace(' ', "_"),
            status,
            res.duration_ms
        ));
    }

    let mut dead_sigs = Vec::new();
    for block in thread.blocks.iter().rev() {
        if let Block::Tool(call) = block
            && call.status == crate::agent::Status::Failed
        {
            let sig = format!(
                "{:?}:{}",
                call.kind,
                clamp_summary(call.title.replace('\n', " "), 90)
            );
            if !dead_sigs.contains(&sig) {
                dead_sigs.push(sig);
                if dead_sigs.len() >= 6 {
                    break;
                }
            }
        }
    }
    if !dead_sigs.is_empty() {
        out.push("-DEAD".to_owned());
        for sig in dead_sigs {
            out.push(sig);
        }
    }

    let mut ledger = Vec::new();
    let mut hot_paths: Vec<PathBuf> = Vec::new();
    for diff in thread.turn_diffs.iter().rev() {
        for f in &diff.files {
            if !hot_paths.contains(&f.path) {
                hot_paths.push(f.path.clone());
                ledger.push(format!("M {} +{} -{}", f.path.display(), f.adds, f.dels));
            }
            if hot_paths.len() >= 10 {
                break;
            }
        }
        if hot_paths.len() >= 10 {
            break;
        }
    }
    if ledger.is_empty()
        && let Some(r) = root
        && let Some(diff_summary) = codebase_index::summarize_git_diff(r, 1_400)
    {
        out.push("!PATCH_LEDGER".to_owned());
        out.push(diff_summary);
    } else if !ledger.is_empty() {
        out.push("!PATCH_LEDGER".to_owned());
        out.extend(ledger);
    }

    if hot_paths.is_empty() {
        for block in thread.blocks.iter().rev() {
            if let Block::Tool(call) = block {
                for p in tool_paths(call) {
                    if !hot_paths.contains(&p) {
                        hot_paths.push(p);
                        if hot_paths.len() >= MAX_HOT_FILES {
                            break;
                        }
                    }
                }
            }
            if hot_paths.len() >= MAX_HOT_FILES {
                break;
            }
        }
    }

    let active_errors: Vec<&str> = lsp_errors
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(8)
        .collect();
    if !active_errors.is_empty() {
        out.push("!LSP_ERR".to_owned());
        out.extend(active_errors.into_iter().map(str::to_owned));
    }

    let mut joined = out.join("\n");
    if let Some(r) = root
        && !hot_paths.is_empty()
        && joined.len() + 256 < MAX_SBR_BYTES
    {
        let mut hot_sec = String::from("\n!HOT_WORKING_SET");
        for rel in hot_paths.into_iter().take(MAX_HOT_FILES) {
            let abs = if rel.is_absolute() {
                rel.clone()
            } else {
                r.join(&rel)
            };
            let Ok(text) = std::fs::read_to_string(&abs) else {
                continue;
            };
            if text.len() > 256 * 1024 {
                continue;
            }
            let display_rel = rel
                .strip_prefix(r)
                .unwrap_or(rel.as_path())
                .to_string_lossy()
                .replace('\\', "/");
            let mut chunk = format!("\n>>> {display_rel}");
            for (idx, line) in text.lines().take(MAX_HOT_LINES_PER_FILE).enumerate() {
                chunk.push_str(&format!("\n{}#{}|{}", idx + 1, sbr_line_hash_2(line), line));
            }
            if joined.len() + hot_sec.len() + chunk.len() > MAX_SBR_BYTES {
                break;
            }
            hot_sec.push_str(&chunk);
        }
        if hot_sec.len() > "\n!HOT_WORKING_SET".len() {
            joined.push_str(&hot_sec);
        }
    }

    clamp_summary(joined, MAX_SBR_BYTES)
}

fn tool_paths(call: &ToolCall) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut paths = Vec::new();
    for p in call.locations.iter().chain(call.diffs.iter().map(|d| &d.path)) {
        if seen.insert(p.clone()) {
            paths.push(p.clone());
        }
    }
    paths
}

fn block_total_bytes(block: &Block) -> usize {
    match block {
        Block::User(msg) => msg.text.len(),
        Block::Text(s) | Block::Thought(s) | Block::Notice(s) => s.len(),
        Block::Tool(call) => call.title.len() + tool_output_bytes(call),
        Block::Shell(shell) => shell.command.len() + shell.output.len(),
        Block::Handoff { brief, .. } => brief.len(),
        Block::Permission(_) | Block::Ask(_) | Block::SignIn { .. } | Block::TurnEnded { .. } => 0,
    }
}

/// Analyze a thread's blocks for dead context: superseded file reads, stale
/// large tool/shell outputs from earlier turns, and resolved thought blocks.
pub fn analyze_dead_context(thread: &Thread) -> DeadContextReport {
    let blocks = &thread.blocks;
    if blocks.is_empty() {
        return DeadContextReport::default();
    }

    let last_turn_start = blocks
        .iter()
        .rposition(|b| matches!(b, Block::User(_)))
        .unwrap_or(0);
    let last_turn_ended = blocks
        .iter()
        .rposition(|b| matches!(b, Block::TurnEnded { .. }));

    // Walk backward to know whether a path is touched again later (re-read or edited).
    let mut later_touched_paths: HashSet<PathBuf> = HashSet::new();
    let mut superseded_indices: HashSet<usize> = HashSet::new();

    for (idx, block) in blocks.iter().enumerate().rev() {
        if let Block::Tool(call) = block {
            let paths = tool_paths(call);
            let is_read = call.kind == Kind::Read
                || (call.kind.is_read_only() && !call.locations.is_empty());
            if is_read && paths.iter().any(|p| later_touched_paths.contains(p)) {
                superseded_indices.insert(idx);
            }
            let touches_path = is_read
                || matches!(call.kind, Kind::Edit | Kind::Delete | Kind::Move)
                || !call.diffs.is_empty();
            if touches_path {
                for p in paths {
                    later_touched_paths.insert(p);
                }
            }
        }
    }

    let mut total_estimated_tokens: u64 = 0;
    let mut dead_tokens: u64 = 0;
    let mut superseded_reads: usize = 0;
    let mut stale_tool_outputs: usize = 0;

    for (idx, block) in blocks.iter().enumerate() {
        let block_tokens = estimate_tokens(block_total_bytes(block));
        total_estimated_tokens += block_tokens;

        match block {
            Block::Tool(call) => {
                let out_bytes = tool_output_bytes(call);
                if superseded_indices.contains(&idx) {
                    superseded_reads += 1;
                    dead_tokens += estimate_tokens(out_bytes);
                } else if idx < last_turn_start && out_bytes > STALE_OUTPUT_BYTES {
                    stale_tool_outputs += 1;
                    dead_tokens += estimate_tokens(out_bytes);
                }
            }
            Block::Shell(shell) => {
                if idx < last_turn_start && shell.output.len() > STALE_OUTPUT_BYTES {
                    stale_tool_outputs += 1;
                    dead_tokens += estimate_tokens(shell.output.len());
                }
            }
            Block::Thought(text) => {
                let resolved = idx < last_turn_start
                    || last_turn_ended.is_some_and(|ended| idx < ended);
                if resolved {
                    dead_tokens += estimate_tokens(text.len());
                }
            }
            _ => {}
        }
    }

    let dead_tokens = dead_tokens.min(total_estimated_tokens);
    let dead_pct = if total_estimated_tokens == 0 {
        0
    } else {
        ((dead_tokens.saturating_mul(100)) / total_estimated_tokens).min(100) as u8
    };

    DeadContextReport {
        dead_tokens,
        dead_pct,
        superseded_reads,
        stale_tool_outputs,
        total_estimated_tokens,
    }
}

/// Build a compact (~16 KB / ~4K tokens max) clean-handoff continuation brief
/// from the thread's latest goal, last response, active plan, git diff, and LSP errors.
pub fn build_clean_handoff_brief(
    thread: &Thread,
    root: Option<&Path>,
    lsp_errors: &[String],
) -> String {
    let mut sections: Vec<String> = Vec::new();

    if let Some(goal) = thread.blocks.iter().rev().find_map(|b| match b {
        Block::User(msg) if !msg.text.trim().is_empty() => Some(msg.text.trim().to_string()),
        _ => None,
    }) {
        let clamped = clamp_summary(goal, MAX_USER_GOAL_BYTES);
        sections.push(format!("## Latest User Goal\n{clamped}"));
    }

    if let Some(reply) = thread.blocks.iter().rev().find_map(|b| match b {
        Block::Text(text) if !text.trim().is_empty() => Some(text.trim().to_string()),
        _ => None,
    }) {
        let clamped = clamp_summary(reply, MAX_LAST_REPLY_BYTES);
        sections.push(format!("## Last Assistant Summary\n{clamped}"));
    }

    if !thread.plan.is_empty() {
        let mut plan_lines = Vec::with_capacity(thread.plan.len());
        for (step, label) in &thread.plan {
            let marker = match step {
                Step::Todo => "[ ]",
                Step::Doing => "[~]",
                Step::Done => "[x]",
            };
            plan_lines.push(format!("- {marker} {label}"));
        }
        sections.push(format!("## Active Plan\n{}", plan_lines.join("\n")));
    }

    if let Some(root) = root
        && let Some(diff_summary) = codebase_index::summarize_git_diff(root, MAX_DIFF_SUMMARY_BYTES)
    {
        sections.push(format!("## Git Diff\n{diff_summary}"));
    }

    let active_errors: Vec<&str> = lsp_errors
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(MAX_LSP_ERROR_LINES)
        .collect();
    if !active_errors.is_empty() {
        sections.push(format!("## Active LSP Errors\n{}", active_errors.join("\n")));
    }

    if sections.is_empty() {
        return "No active handoff context available.".to_string();
    }

    clamp_summary(sections.join("\n\n"), MAX_HANDOFF_BRIEF_BYTES)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::{FileDiff, Status};
    use crate::model::{Message, ShellExecution};

    fn make_read_tool(id: &str, path: &str, output: String) -> Block {
        Block::Tool(ToolCall {
            id: id.to_string(),
            title: format!("Read {path}"),
            kind: Kind::Read,
            status: Status::Done,
            diffs: Vec::new(),
            output,
            locations: vec![PathBuf::from(path)],
            subagent: None,
        })
    }

    fn make_edit_tool(id: &str, path: &str, new_text: &str) -> Block {
        Block::Tool(ToolCall {
            id: id.to_string(),
            title: format!("Edit {path}"),
            kind: Kind::Edit,
            status: Status::Done,
            diffs: vec![FileDiff {
                path: PathBuf::from(path),
                old: Some("old".to_string()),
                new: new_text.to_string(),
            }],
            output: "ok".to_string(),
            locations: vec![PathBuf::from(path)],
            subagent: None,
        })
    }

    #[test]
    fn analyze_dead_context_counts_superseded_reads_and_thoughts() {
        let mut thread = Thread::new(1, 0);
        thread.blocks = vec![
            Block::User(Message::now("Fix bug in main.rs")),
            Block::Thought("Initial reasoning about main.rs".repeat(20)),
            make_read_tool("t1", "src/main.rs", "x".repeat(4_000)),
            make_edit_tool("t2", "src/main.rs", "fn main() {}"),
            Block::TurnEnded {
                at: 100,
                worked_ms: 50,
            },
            Block::User(Message::now("Verify it")),
            make_read_tool("t3", "src/main.rs", "fn main() {}".to_string()),
            Block::Text("Verified.".to_string()),
        ];

        let report = analyze_dead_context(&thread);
        assert_eq!(report.superseded_reads, 1);
        assert_eq!(report.stale_tool_outputs, 0);
        assert!(report.dead_tokens >= 1_000);
        assert!(report.total_estimated_tokens >= report.dead_tokens);
        assert!(report.dead_pct > 0 && report.dead_pct <= 100);
    }

    #[test]
    fn analyze_dead_context_counts_stale_large_outputs_from_earlier_turns() {
        let mut thread = Thread::new(2, 0);
        thread.blocks = vec![
            Block::User(Message::now("Run tests")),
            Block::Shell(ShellExecution {
                id: 1,
                command: "cargo test".to_string(),
                cwd: PathBuf::from("."),
                output: "line\n".repeat(2_500), // > 8,000 bytes
                exit_code: Some(0),
                running: false,
                attached_to_agent: true,
                consumed: true,
                at: 1,
            }),
            make_read_tool("t1", "src/lib.rs", "a".repeat(9_000)),
            Block::User(Message::now("Next turn")),
            // Large output in current turn should NOT be counted as stale.
            make_read_tool("t2", "src/current.rs", "b".repeat(9_000)),
        ];

        let report = analyze_dead_context(&thread);
        assert_eq!(report.superseded_reads, 0);
        assert_eq!(report.stale_tool_outputs, 2);
        assert!(report.dead_tokens > 4_000);
    }

    #[test]
    fn build_clean_handoff_brief_includes_goal_reply_plan_and_lsp_errors() {
        let mut thread = Thread::new(3, 0);
        thread.blocks = vec![
            Block::User(Message::now("Implement Phase C1")),
            Block::Text("Added context_gc and pipeline modules.".to_string()),
        ];
        thread.plan = vec![
            (Step::Done, "Create context_gc.rs".to_string()),
            (Step::Doing, "Create pipeline.rs".to_string()),
            (Step::Todo, "Run cargo test".to_string()),
        ];
        let lsp_errors: Vec<String> = (1..=12)
            .map(|i| format!("src/lib.rs:{i}:1: error E000{i}"))
            .collect();

        let brief = build_clean_handoff_brief(&thread, None, &lsp_errors);
        assert!(brief.len() <= MAX_HANDOFF_BRIEF_BYTES);
        assert!(brief.contains("Implement Phase C1"));
        assert!(brief.contains("Added context_gc and pipeline modules."));
        assert!(brief.contains("- [x] Create context_gc.rs"));
        assert!(brief.contains("- [~] Create pipeline.rs"));
        assert!(brief.contains("- [ ] Run cargo test"));
        assert!(brief.contains("error E00010"));
        assert!(!brief.contains("error E00011"));
    }

    #[test]
    fn tool_output_bytes_uses_line_delta_for_large_files_and_ttl_cliff_works() {
        let mut old = String::with_capacity(260_000);
        for i in 0..4_000 {
            old.push_str(&format!("fn f_{i:04}() -> usize {{ {i} }}\n"));
        }
        let new = old.replacen("-> usize { 2000 }", "-> usize { 2001 }", 1);
        let call = ToolCall {
            id: "e1".into(),
            title: "Edit huge.rs".into(),
            kind: Kind::Edit,
            status: Status::Done,
            diffs: vec![FileDiff {
                path: PathBuf::from("huge.rs"),
                old: Some(old),
                new,
            }],
            output: String::new(),
            locations: vec![PathBuf::from("huge.rs")],
            subagent: None,
        };
        assert!(tool_output_bytes(&call) < 200);

        let now = 1_000_000;
        assert!(!should_fold_on_ttl_cliff(Some(now - 60_000), now, 50_000));
        assert!(!should_fold_on_ttl_cliff(Some(now - 400_000), now, 10_000));
        assert!(should_fold_on_ttl_cliff(Some(now - 300_000), now, 25_000));
    }

    #[test]
    fn build_sbr_handoff_emits_compact_register_and_hot_working_set() {
        let dir = std::env::temp_dir().join(format!("chat-sbr-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("app.rs"), "fn main() {\n    let ok = true;\n}\n").unwrap();

        let mut thread = Thread::new(7, 0);
        thread.blocks = vec![
            Block::User(Message::now("Ship machine wire")),
            Block::Tool(ToolCall {
                id: "fail1".into(),
                title: "Edit missing.rs".into(),
                kind: Kind::Edit,
                status: Status::Failed,
                diffs: Vec::new(),
                output: "anchor mismatch".into(),
                locations: vec![PathBuf::from("missing.rs")],
                subagent: None,
            }),
        ];
        thread.plan = vec![(Step::Done, "CAS1".into()), (Step::Doing, "SBR1".into())];
        thread.turn_diffs.push(crate::model::TurnDiffSummary {
            turn_block: 0,
            pre_tree: None,
            post_tree: None,
            files: vec![crate::model::TurnFileStat {
                path: PathBuf::from("app.rs"),
                adds: 3,
                dels: 1,
            }],
        });

        let sbr = build_sbr_handoff(&thread, Some(&dir), &["app.rs:2: warn".into()], None);
        assert!(sbr.len() <= MAX_SBR_BYTES);
        assert!(sbr.starts_with("@SBR/1 thread=7"));
        assert!(sbr.contains("!GOAL Ship machine wire"));
        assert!(sbr.contains("1|CAS1"));
        assert!(sbr.contains("~|SBR1"));
        assert!(sbr.contains("-DEAD"));
        assert!(sbr.contains("!PATCH_LEDGER"));
        assert!(sbr.contains("M app.rs +3 -1"));
        assert!(sbr.contains("!HOT_WORKING_SET"));
        assert!(sbr.contains(">>> app.rs"));
        assert!(sbr.contains("#"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
