//! Multi-agent orchestration helpers: Scout-to-Surgeon prompt builders
//! and Worktree A/B Race scoring, selection, and worktree lifecycle.

use crate::shadow_verifier::{ShadowVerifyResult, ShadowVerifyStatus};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// Build a read-only mapping prompt for a scout agent.
/// Instructs the scout to return only a <=1,500-token target brief without editing files.
pub fn build_scout_prompt(user_prompt: &str, root: Option<&Path>) -> String {
    let root_line = root
        .map(|p| format!("Project root: {}\n", p.display()))
        .unwrap_or_default();

    format!(
        "You are a read-only Scout agent. Do NOT edit any files or run mutating commands.\n\
         {root_line}\
         Task:\n\
         {user_prompt}\n\n\
         Navigation:\n\
         - When codebase index tools are available, start with `get_machine_ir` (with `path_prefix` on large repos) or targeted `query_codebase`, then batch multiple symbol/line reads in one `ast_slice(slices=[...])` / `slice_bytes(slices=[...])` call.\n\n\
         Output ONLY a compact target brief (at most 1,500 tokens) containing:\n\
         1. Exact file paths to modify or inspect\n\
         2. Relevant symbol names and line numbers\n\
         3. Key invariants, types, and call sites\n\
         4. Minimal verification command(s)"
    )
}

/// Build an adversarial cold-review prompt for the `/review` slash command.
/// Guides the agent to inspect current changes across 5 proven defect axes,
/// fix valid High/Medium findings, and re-verify.
pub fn build_review_prompt(
    focus: Option<&str>,
    root: Option<&Path>,
    indexer_enabled: bool,
) -> String {
    let root_line = root
        .map(|p| format!("Active repository/worktree: {}\n", p.display()))
        .unwrap_or_default();
    let focus_line = focus
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!("Extra review focus: {s}\n"))
        .unwrap_or_default();
    let nav_hint = if indexer_enabled {
        "- Start by calling `review_context` once to get the changed files, bounded diff summary, new-file numbered outlines, and covering tests.\n\
         - Batch any follow-up reads in one `ast_slice(slices=[...])` or `slice_bytes(slices=[...])` call instead of sequential full-file reads.\n"
    } else {
        "- Start by inspecting `git status -s` and `git diff HEAD`, plus any new untracked files.\n"
    };

    format!(
        "Run an adversarial code review of all modified and untracked changes in the active workspace.\n\
         {root_line}{focus_line}\n\
         Workflow:\n\
         {nav_hint}\
         - Audit every changed and new file across 5 axes:\n\
           1. Math, null/empty inputs, boundary conditions, and concurrency/state edge cases\n\
           2. Codebase reuse vs. duplicated helpers or mismatched library conventions\n\
           3. UI/accessibility/design-system adherence and regression safety\n\
           4. Test rigor (real behavioral assertions, not tautological mocks)\n\
           5. Type safety, error handling, dead code, and lint cleanliness\n\
         - List concrete findings grouped by severity (`High`, `Medium`, `Low`) with exact `file:line` references.\n\
         - Fix all valid `High` and `Medium` findings (and quick `Low` cleanups), then re-run relevant tests, typecheck, and lint until green."
    )
}

/// Orthogonal review axes fanned out concurrently by `/review-parallel`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewAxis {
    LogicAndEdgeCases,
    ArchitectureAndReuse,
    UiA11yAndTests,
}

impl ReviewAxis {
    pub const ALL: [Self; 3] = [
        Self::LogicAndEdgeCases,
        Self::ArchitectureAndReuse,
        Self::UiA11yAndTests,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::LogicAndEdgeCases => "Logic & Edge Cases",
            Self::ArchitectureAndReuse => "Architecture & Reuse",
            Self::UiA11yAndTests => "UI, A11y & Tests",
        }
    }

    pub const fn checklist(self) -> &'static str {
        match self {
            Self::LogicAndEdgeCases => {
                "math/rounding drift, divide-by-zero, null/empty/negative inputs, duplicate keys, error handling, and state/concurrency bugs"
            }
            Self::ArchitectureAndReuse => {
                "duplicating existing repo helpers/conventions, mismatched libraries, strict type safety (`any` leaks), dead code, and regression risks"
            }
            Self::UiA11yAndTests => {
                "design-system token adherence, ARIA/keyboard accessibility, empty/loading UX states, and real behavioral test rigor vs. tautological mocks"
            }
        }
    }
}

/// Choose the fastest lightweight model/effort picks available in `settings`
/// for read-only discovery and parallel review passes without modifying `base_picks`
/// when no faster tier exists.
pub fn fast_model_picks_for(
    settings: &[crate::agent::Setting],
    base_picks: &[(String, String)],
) -> (Vec<(String, String)>, Option<String>) {
    let mut picks = base_picks.to_vec();
    let mut chosen_label = None;

    let set_pick = |picks: &mut Vec<(String, String)>, id: &str, val: &str| {
        if let Some((_, cur)) = picks.iter_mut().find(|(k, _)| k == id) {
            *cur = val.to_string();
        } else {
            picks.push((id.to_string(), val.to_string()));
        }
    };

    // Rank fast model keywords so capable fast models beat ultra-tiny models.
    const FAST_TIERS: [&str; 6] = ["flash", "haiku", "mini", "sonnet", "fast", "lite"];
    if let Some(model_setting) = settings.iter().find(|s| s.role == crate::agent::Role::Model) {
        let best = FAST_TIERS.iter().find_map(|kw| {
            model_setting.choices.iter().find(|c| {
                let id_l = c.id.to_ascii_lowercase();
                let name_l = c.name.to_ascii_lowercase();
                id_l.contains(kw) || name_l.contains(kw)
            })
        });
        if let Some(choice) = best {
            set_pick(&mut picks, &model_setting.id, &choice.id);
            chosen_label = Some(choice.name.clone());
        }
    }

    if let Some(effort_setting) = settings.iter().find(|s| s.role == crate::agent::Role::Effort)
        && let Some(choice) = effort_setting.choices.iter().find(|c| {
            let l = c.id.to_ascii_lowercase();
            let n = c.name.to_ascii_lowercase();
            l == "low" || n == "low" || l == "medium" || n == "medium"
        })
    {
        set_pick(&mut picks, &effort_setting.id, &choice.id);
    }

    (picks, chosen_label)
}

/// Build a focused read-only prompt for one specialist reviewer axis.
pub fn build_parallel_review_axis_prompt(
    axis: ReviewAxis,
    focus: Option<&str>,
    root: Option<&Path>,
    indexer_enabled: bool,
) -> String {
    let root_line = root
        .map(|p| format!("Active repository/worktree: {}\n", p.display()))
        .unwrap_or_default();
    let focus_line = focus
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!("Extra review focus: {s}\n"))
        .unwrap_or_default();
    let nav_hint = if indexer_enabled {
        "- Call `review_context` once first, then batch any follow-up reads in a single `ast_slice(slices=[...])` call.\n"
    } else {
        "- Inspect `git status -s` and `git diff HEAD`, plus any new untracked files.\n"
    };

    format!(
        "You are a read-only adversarial code reviewer specializing in **{}**.\n\
         Do NOT edit any files or run mutating commands.\n\
         {root_line}{focus_line}\n\
         Workflow:\n\
         {nav_hint}\
         - Audit strictly for: {}.\n\
         - Output ONLY concrete, non-speculative findings (<= 600 tokens) grouped by `High`, `Medium`, `Low` with `file:line` and exact defect/fix. If none, output `No findings.`",
        axis.label(),
        axis.checklist(),
    )
}

/// Combine findings from the 3 parallel specialist reviewers into one surgical
/// fix-and-verify prompt for the origin thread's primary model.
pub fn build_parallel_review_synthesis_prompt(
    focus: Option<&str>,
    reports: &[(ReviewAxis, String)],
) -> String {
    let focus_line = focus
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!("Review focus: {s}\n\n"))
        .unwrap_or_default();
    let mut sections = String::new();
    for (axis, body) in reports {
        sections.push_str(&format!("### {}\n{}\n\n", axis.label(), body.trim()));
    }
    format!(
        "Three parallel cold reviewers audited your current changes. Review their merged findings, discard any false positives, fix all valid `High` and `Medium` defects (plus quick `Low` cleanups), and re-run tests, typecheck, and lint until green.\n\n\
         {focus_line}{sections}\
         End with a concise summary of which findings were fixed and verification results."
    )
}

/// Pair the original user goal with a scout's target brief for a surgeon agent,
/// instructing it to apply the patch in 1-3 targeted edits without re-exploring.
pub fn build_surgeon_prompt(user_prompt: &str, scout_brief: &str) -> String {
    format!(
        "You are a Surgeon agent. Apply the requested change in 1-3 targeted edits \
         without re-exploring the repository.\n\n\
         Goal:\n\
         {user_prompt}\n\n\
         Scout Target Brief:\n\
         {scout_brief}\n\n\
         Instructions:\n\
         - Trust the scout brief and go directly to the listed files and line ranges.\n\
         - Make 1-3 minimal, clean edits and run the verification check."
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RaceCandidateScore {
    pub label: String,
    pub worktree: PathBuf,
    pub passed: bool,
    pub verified: bool,
    pub error_count: usize,
    pub diff_lines: usize,
    pub craft_score: Option<u8>,
}

/// Convert a candidate's shadow verification result, optional UI craft score, and
/// diff size into a comparable score.
pub fn score_race_candidate(
    label: &str,
    worktree: PathBuf,
    verify: &ShadowVerifyResult,
    diff_lines: usize,
) -> RaceCandidateScore {
    score_race_candidate_with_craft(label, worktree, verify, diff_lines, None)
}

/// Same as [`score_race_candidate`], attaching an optional anti-slop UI craft score (`0..=100`).
pub fn score_race_candidate_with_craft(
    label: &str,
    worktree: PathBuf,
    verify: &ShadowVerifyResult,
    diff_lines: usize,
    craft_score: Option<u8>,
) -> RaceCandidateScore {
    let (passed, verified, error_count) = match &verify.status {
        ShadowVerifyStatus::Passed => (true, true, 0),
        ShadowVerifyStatus::Failed { error_count, .. } => (false, true, *error_count),
        ShadowVerifyStatus::NoOracle | ShadowVerifyStatus::InfraFault { .. } => (true, false, 0),
    };

    RaceCandidateScore {
        label: label.to_string(),
        worktree,
        passed,
        verified,
        error_count,
        diff_lines,
        craft_score,
    }
}

/// Pick the winning race candidate: prefers passing over failing, then verified
/// pass over unverified, then fewer errors, then higher UI craft score when both
/// candidates carry one, then a smaller diff.
pub fn pick_race_winner<'a>(
    a: &'a RaceCandidateScore,
    b: &'a RaceCandidateScore,
) -> &'a RaceCandidateScore {
    if a.passed != b.passed {
        return if a.passed { a } else { b };
    }
    if a.passed && a.verified != b.verified {
        return if a.verified { a } else { b };
    }
    if a.error_count != b.error_count {
        return if a.error_count < b.error_count { a } else { b };
    }
    if let (Some(ca), Some(cb)) = (a.craft_score, b.craft_score)
        && ca != cb
    {
        return if cb > ca { b } else { a };
    }
    if b.diff_lines < a.diff_lines { b } else { a }
}

fn sanitize_race_id(race_id: &str) -> String {
    let clean: String = race_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(48)
        .collect();
    if clean.is_empty() {
        "race".to_string()
    } else {
        clean
    }
}

fn add_detached_worktree(root: &Path, worktree_path: &Path) -> Result<(), String> {
    let output = Command::new("git")
        .arg("worktree")
        .arg("add")
        .arg("--detach")
        .arg(worktree_path)
        .arg("HEAD")
        .current_dir(root)
        .output()
        .map_err(|e| format!("failed to run git worktree add: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("git worktree add failed: {}", stderr.trim()));
    }
    Ok(())
}

fn remove_worktree(root: &Path, worktree_path: &Path) {
    let _ = Command::new("git")
        .arg("worktree")
        .arg("remove")
        .arg("--force")
        .arg(worktree_path)
        .current_dir(root)
        .output();
    if worktree_path.exists() {
        let _ = fs::remove_dir_all(worktree_path);
    }
}

/// Create two detached git worktrees (`a` and `b`) under `<temp_dir>/chat-race/<race_id>`.
pub fn create_race_worktrees(root: &Path, race_id: &str) -> Result<(PathBuf, PathBuf), String> {
    let race_dir = std::env::temp_dir()
        .join("chat-race")
        .join(sanitize_race_id(race_id));
    fs::create_dir_all(&race_dir)
        .map_err(|e| format!("failed to create race dir {}: {e}", race_dir.display()))?;

    let wt_a = race_dir.join("a");
    let wt_b = race_dir.join("b");

    add_detached_worktree(root, &wt_a)?;
    if let Err(err) = add_detached_worktree(root, &wt_b) {
        remove_worktree(root, &wt_a);
        let _ = fs::remove_dir(&race_dir);
        return Err(err);
    }

    Ok((wt_a, wt_b))
}

/// Extract tracked binary diffs and untracked non-ignored files from `winner_wt`
/// and apply them onto `root` via `git apply --3way` so `/race` never discards
/// the winning patch. Returns the number of changed files applied.
pub fn apply_winner_patch_to_root(root: &Path, winner_wt: &Path) -> Result<usize, String> {
    let diff_out = Command::new("git")
        .args(["-C", &winner_wt.to_string_lossy(), "diff", "--binary", "HEAD"])
        .output()
        .map_err(|e| format!("failed to extract winner diff: {e}"))?;
    if !diff_out.status.success() {
        return Err(format!(
            "git diff failed on winner worktree: {}",
            String::from_utf8_lossy(&diff_out.stderr).trim()
        ));
    }

    let names_out = Command::new("git")
        .args([
            "-C",
            &winner_wt.to_string_lossy(),
            "diff",
            "--name-only",
            "HEAD",
        ])
        .output()
        .ok();
    let tracked_count = names_out
        .as_ref()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter(|l| !l.trim().is_empty())
                .count()
        })
        .unwrap_or(0);

    if !diff_out.stdout.is_empty() {
        use std::io::Write;
        let mut child = Command::new("git")
            .args(["-C", &root.to_string_lossy(), "apply", "--3way", "-"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| format!("failed to spawn git apply: {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(&diff_out.stdout)
                .map_err(|e| format!("failed to write winner patch to git apply: {e}"))?;
        }
        let applied = child
            .wait_with_output()
            .map_err(|e| format!("failed waiting for git apply: {e}"))?;
        if !applied.status.success() {
            return Err(format!(
                "git apply --3way failed: {}",
                String::from_utf8_lossy(&applied.stderr).trim()
            ));
        }
    }

    let untracked_out = Command::new("git")
        .args([
            "-C",
            &winner_wt.to_string_lossy(),
            "ls-files",
            "--others",
            "--exclude-standard",
        ])
        .output()
        .map_err(|e| format!("failed to list untracked files in winner worktree: {e}"))?;
    let mut untracked_count = 0usize;
    if untracked_out.status.success() {
        for rel in String::from_utf8_lossy(&untracked_out.stdout).lines() {
            let rel = rel.trim();
            if rel.is_empty() {
                continue;
            }
            let src = winner_wt.join(rel);
            let dst = root.join(rel);
            if src.is_file() {
                if let Some(parent) = dst.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|e| format!("failed to create dir {}: {e}", parent.display()))?;
                }
                fs::copy(&src, &dst)
                    .map_err(|e| format!("failed to copy untracked file {rel}: {e}"))?;
                untracked_count += 1;
            }
        }
    }

    Ok(tracked_count + untracked_count)
}

/// Create up to 3 detached git worktrees (`c0..cN`) under `<temp_dir>/chat-dag/<run_id>`
/// for parallel execution of disjoint `@DAG` components. Cleans up on partial failure.
pub fn create_dag_worktrees(root: &Path, run_id: &str, count: usize) -> Result<Vec<PathBuf>, String> {
    let take = count.min(3);
    if take == 0 {
        return Ok(Vec::new());
    }
    let base = std::env::temp_dir()
        .join("chat-dag")
        .join(sanitize_race_id(run_id));
    fs::create_dir_all(&base)
        .map_err(|e| format!("failed to create dag dir {}: {e}", base.display()))?;
    let mut created: Vec<PathBuf> = Vec::with_capacity(take);
    for i in 0..take {
        let wt = base.join(format!("c{i}"));
        if let Err(err) = add_detached_worktree(root, &wt) {
            for prev in &created {
                remove_worktree(root, prev);
            }
            let _ = fs::remove_dir(&base);
            return Err(err);
        }
        created.push(wt);
    }
    Ok(created)
}

/// Remove a slice of temporary `@DAG` worktrees and prune git metadata.
pub fn cleanup_dag_worktrees(root: &Path, worktrees: &[PathBuf]) {
    for wt in worktrees {
        remove_worktree(root, wt);
    }
    let _ = Command::new("git")
        .args(["worktree", "prune"])
        .current_dir(root)
        .output();
    if let Some(parent) = worktrees.first().and_then(|p| p.parent()) {
        let _ = fs::remove_dir(parent);
    }
}

/// Force-remove both race worktrees and prune git worktree metadata.
pub fn cleanup_race_worktrees(root: &Path, a: &Path, b: &Path) {
    remove_worktree(root, a);
    remove_worktree(root, b);
    let _ = Command::new("git")
        .args(["worktree", "prune"])
        .current_dir(root)
        .output();
    if let Some(parent) = a.parent() {
        let _ = fs::remove_dir(parent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn scout_and_surgeon_prompts_include_key_instructions() {
        let root = Path::new("/tmp/sample-repo");
        let scout = build_scout_prompt("Add retry logic", Some(root));
        assert!(scout.contains("read-only"));
        assert!(scout.contains("1,500 tokens"));
        assert!(scout.contains("/tmp/sample-repo"));
        assert!(scout.contains("Add retry logic"));

        let rev_indexed = build_review_prompt(Some("rounding bugs"), Some(root), true);
        assert!(rev_indexed.contains("review_context"));
        assert!(rev_indexed.contains("ast_slice(slices=[...])"));
        assert!(rev_indexed.contains("rounding bugs"));
        assert!(rev_indexed.contains("/tmp/sample-repo"));

        let rev_plain = build_review_prompt(None, Some(root), false);
        assert!(!rev_plain.contains("review_context"));
        assert!(rev_plain.contains("git diff HEAD"));

        // Fast-model routing picks flash/haiku/mini over frontier models and lowers effort.
        let settings = vec![
            crate::agent::Setting {
                id: "model".into(),
                name: "Model".into(),
                role: crate::agent::Role::Model,
                current: "pro".into(),
                choices: vec![
                    crate::agent::Choice { id: "pro".into(), name: "Pro".into(), detail: None },
                    crate::agent::Choice { id: "flash".into(), name: "Gemini Flash".into(), detail: None },
                ],
            },
            crate::agent::Setting {
                id: "effort".into(),
                name: "Effort".into(),
                role: crate::agent::Role::Effort,
                current: "high".into(),
                choices: vec![
                    crate::agent::Choice { id: "high".into(), name: "High".into(), detail: None },
                    crate::agent::Choice { id: "low".into(), name: "Low".into(), detail: None },
                ],
            },
        ];
        let base = vec![("model".into(), "pro".into()), ("effort".into(), "high".into())];
        let (fast_picks, label) = fast_model_picks_for(&settings, &base);
        assert_eq!(label.as_deref(), Some("Gemini Flash"));
        assert!(fast_picks.contains(&("model".into(), "flash".into())));
        assert!(fast_picks.contains(&("effort".into(), "low".into())));

        let axis_prompt = build_parallel_review_axis_prompt(
            ReviewAxis::LogicAndEdgeCases,
            Some("bridge math"),
            Some(root),
            true,
        );
        assert!(axis_prompt.contains("Logic & Edge Cases"));
        assert!(axis_prompt.contains("review_context"));
        assert!(axis_prompt.contains("bridge math"));

        let synth = build_parallel_review_synthesis_prompt(
            Some("bridge math"),
            &[(ReviewAxis::LogicAndEdgeCases, "High: NaN on 1e-14".into())],
        );
        assert!(synth.contains("Three parallel cold reviewers"));
        assert!(synth.contains("NaN on 1e-14"));

        let surgeon = build_surgeon_prompt("Add retry logic", "src/net.rs:42 fn send()");
        assert!(surgeon.contains("1-3 targeted edits"));
        assert!(surgeon.contains("Add retry logic"));
        assert!(surgeon.contains("src/net.rs:42 fn send()"));
    }

    #[test]
    fn pick_race_winner_prefers_passing_then_fewer_errors_then_smaller_diff() {
        let pass_big = score_race_candidate(
            "a",
            PathBuf::from("/tmp/a"),
            &ShadowVerifyResult {
                root: PathBuf::from("/tmp/a"),
                check_name: "cargo check".to_string(),
                status: ShadowVerifyStatus::Passed,
                duration_ms: 10,
            },
            100,
        );
        let pass_small = score_race_candidate(
            "b",
            PathBuf::from("/tmp/b"),
            &ShadowVerifyResult {
                root: PathBuf::from("/tmp/b"),
                check_name: "cargo check".to_string(),
                status: ShadowVerifyStatus::Passed,
                duration_ms: 10,
            },
            20,
        );
        let fail_few = score_race_candidate(
            "c",
            PathBuf::from("/tmp/c"),
            &ShadowVerifyResult {
                root: PathBuf::from("/tmp/c"),
                check_name: "cargo check".to_string(),
                status: ShadowVerifyStatus::Failed {
                    error_count: 1,
                    summary: "1 err".to_string(),
                    repair_prompt: "fix".to_string(),
                },
                duration_ms: 10,
            },
            5,
        );
        let fail_many = score_race_candidate(
            "d",
            PathBuf::from("/tmp/d"),
            &ShadowVerifyResult {
                root: PathBuf::from("/tmp/d"),
                check_name: "cargo check".to_string(),
                status: ShadowVerifyStatus::Failed {
                    error_count: 4,
                    summary: "4 err".to_string(),
                    repair_prompt: "fix".to_string(),
                },
                duration_ms: 10,
            },
            2,
        );

        assert_eq!(pick_race_winner(&pass_big, &fail_few).label, "a");
        assert_eq!(pick_race_winner(&fail_few, &pass_big).label, "a");
        assert_eq!(pick_race_winner(&pass_big, &pass_small).label, "b");
        assert_eq!(pick_race_winner(&fail_few, &fail_many).label, "c");
    }

    #[test]
    fn create_and_cleanup_race_worktrees_on_temp_git_repo() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let repo = std::env::temp_dir().join(format!("chat-pipeline-test-{stamp}"));
        fs::create_dir_all(&repo).unwrap();

        let init = Command::new("git")
            .args(["init"])
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(init.status.success());

        let _ = Command::new("git")
            .args(["config", "user.email", "test@example.com"])
            .current_dir(&repo)
            .output()
            .unwrap();
        let _ = Command::new("git")
            .args(["config", "user.name", "Test"])
            .current_dir(&repo)
            .output()
            .unwrap();

        fs::write(repo.join("README.md"), "hello\n").unwrap();
        let add = Command::new("git")
            .args(["add", "README.md"])
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(add.status.success());
        let commit = Command::new("git")
            .args(["commit", "-m", "init"])
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(commit.status.success());

        let race_id = format!("test-{stamp}");
        let (wt_a, wt_b) = create_race_worktrees(&repo, &race_id).unwrap();
        assert!(wt_a.join("README.md").is_file());
        assert!(wt_b.join("README.md").is_file());

        fs::write(wt_a.join("README.md"), "winner\n").unwrap();
        fs::write(wt_a.join("new_file.txt"), "added\n").unwrap();
        let applied = apply_winner_patch_to_root(&repo, &wt_a).unwrap();
        assert_eq!(applied, 2);
        assert_eq!(fs::read_to_string(repo.join("README.md")).unwrap(), "winner\n");
        assert_eq!(fs::read_to_string(repo.join("new_file.txt")).unwrap(), "added\n");

        cleanup_race_worktrees(&repo, &wt_a, &wt_b);
        assert!(!wt_a.exists());
        assert!(!wt_b.exists());

        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn pick_race_winner_prefers_higher_craft_score_when_both_verified() {
        let low = score_race_candidate_with_craft(
            "A",
            PathBuf::from("/tmp/a"),
            &ShadowVerifyResult {
                root: PathBuf::from("/tmp/a"),
                check_name: "ui-lint".to_string(),
                status: ShadowVerifyStatus::Passed,
                duration_ms: 10,
            },
            10,
            Some(62),
        );
        let high = score_race_candidate_with_craft(
            "B",
            PathBuf::from("/tmp/b"),
            &ShadowVerifyResult {
                root: PathBuf::from("/tmp/b"),
                check_name: "ui-lint".to_string(),
                status: ShadowVerifyStatus::Passed,
                duration_ms: 10,
            },
            40,
            Some(91),
        );
        assert_eq!(pick_race_winner(&low, &high).label, "B");
    }

    #[test]
    fn dag_worktrees_merge_disjoint_patches_and_cleanup() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let repo = std::env::temp_dir().join(format!("chat-dag-test-{stamp}"));
        fs::create_dir_all(&repo).unwrap();
        for args in [
            &["init"][..],
            &["config", "user.email", "t@e"],
            &["config", "user.name", "T"],
        ] {
            assert!(Command::new("git").args(args).current_dir(&repo).status().unwrap().success());
        }
        fs::write(repo.join("a.txt"), "a0\n").unwrap();
        fs::write(repo.join("b.txt"), "b0\n").unwrap();
        assert!(Command::new("git").args(["add", "."]).current_dir(&repo).status().unwrap().success());
        assert!(Command::new("git").args(["commit", "-m", "init"]).current_dir(&repo).status().unwrap().success());

        let wts = create_dag_worktrees(&repo, &format!("dag-{stamp}"), 2).unwrap();
        assert_eq!(wts.len(), 2);
        fs::write(wts[0].join("a.txt"), "a1\n").unwrap();
        fs::write(wts[1].join("b.txt"), "b1\n").unwrap();

        assert_eq!(apply_winner_patch_to_root(&repo, &wts[0]).unwrap(), 1);
        assert_eq!(apply_winner_patch_to_root(&repo, &wts[1]).unwrap(), 1);
        assert_eq!(fs::read_to_string(repo.join("a.txt")).unwrap(), "a1\n");
        assert_eq!(fs::read_to_string(repo.join("b.txt")).unwrap(), "b1\n");

        cleanup_dag_worktrees(&repo, &wts);
        assert!(!wts[0].exists() && !wts[1].exists());
        let _ = fs::remove_dir_all(&repo);
    }
}
