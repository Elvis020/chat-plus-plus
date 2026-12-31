//! ACE-style delta-curated per-project memory with bitemporal validity
//! (Tier-2 autonomy).
//!
//! Stores learned project knowledge as atomic, ID-tagged bullets with
//! `helpful_count` / `harmful_count` counters and bitemporal validity windows
//! (`valid_from`, `valid_until`). Compiled during idle/session-end into a
//! deterministic, prompt-cache-safe Tier-1 Repo Snapshot (<=1,200 tokens,
//! zero timestamps/counters) frozen at Turn 1, plus lazy Tier-3 path-triggered
//! micro-rules.

use crate::self_tuning::ProjectPolicy;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

/// Hard cap on the compiled Tier-1 Repo Snapshot (~1,200 tokens at ~4 bytes/token).
pub const MAX_TIER1_SNAPSHOT_BYTES: usize = 4_800;
/// 14-day TTL for `AntiPattern` bullets to prevent false-negative lock-in.
pub const ANTI_PATTERN_TTL_MS: i64 = 14 * 86_400_000;

const MANIFEST_FILES: &[&str] = &[
    "Cargo.toml",
    "package.json",
    "pyproject.toml",
    "go.mod",
    "tsconfig.json",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryKind {
    Command,
    Convention,
    AntiPattern,
    SkillTrigger,
}

impl MemoryKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Command => "command",
            Self::Convention => "convention",
            Self::AntiPattern => "anti_pattern",
            Self::SkillTrigger => "skill_trigger",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "command" => Self::Command,
            "anti_pattern" => Self::AntiPattern,
            "skill_trigger" => Self::SkillTrigger,
            _ => Self::Convention,
        }
    }

    const fn priority(self) -> u8 {
        match self {
            Self::Command => 0,
            Self::Convention => 1,
            Self::AntiPattern => 2,
            Self::SkillTrigger => 3,
        }
    }

    const fn section_label(self) -> &'static str {
        match self {
            Self::Command => "Verified commands",
            Self::Convention => "Project conventions",
            Self::AntiPattern => "Avoid",
            Self::SkillTrigger => "Skill triggers",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BulletState {
    Staged,
    Active,
    Deprecated,
    RolledBack,
}

impl BulletState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Staged => "staged",
            Self::Active => "active",
            Self::Deprecated => "deprecated",
            Self::RolledBack => "rolled_back",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "active" => Self::Active,
            "deprecated" => Self::Deprecated,
            "rolled_back" => Self::RolledBack,
            _ => Self::Staged,
        }
    }
}

/// Atomic, ID-tagged ACE memory bullet with bitemporal validity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AceBullet {
    pub id: String,
    pub project_root: String,
    pub kind: MemoryKind,
    /// Empty string = repo-wide Tier-1 candidate; non-empty = Tier-3 path-triggered rule.
    pub scope_glob: String,
    pub rule_text: String,
    pub evidence_turn_id: Option<i64>,
    pub manifest_hash: Option<String>,
    pub helpful_count: u32,
    pub harmful_count: u32,
    pub state: BulletState,
    pub valid_from: i64,
    pub valid_until: Option<i64>,
    pub last_used_at: i64,
}

impl AceBullet {
    pub fn net_score(&self) -> i64 {
        self.helpful_count as i64 - self.harmful_count as i64
    }

    /// True if currently valid at `now_ms` (not bitemporally invalidated and not TTL-expired).
    pub fn is_valid_at(&self, now_ms: i64) -> bool {
        if let Some(until) = self.valid_until
            && now_ms >= until
        {
            return false;
        }
        if self.kind == MemoryKind::AntiPattern
            && now_ms.saturating_sub(self.last_used_at) > ANTI_PATTERN_TTL_MS
        {
            return false;
        }
        true
    }
}

/// Incremental delta operation emitted by a Reflector or deterministic verifier sensor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemoryDelta {
    Add {
        kind: MemoryKind,
        scope_glob: String,
        rule_text: String,
        evidence_turn_id: Option<i64>,
        auto_activate: bool,
    },
    BumpHelpful {
        id: String,
    },
    BumpHarmful {
        id: String,
    },
    Invalidate {
        id: String,
    },
}

/// Compute a deterministic 12-char hex fingerprint of the repository's root manifests.
/// Used to bitemporally invalidate stale commands or anti-patterns when dependencies change.
pub fn compute_manifest_hash(root: &Path) -> Option<String> {
    let mut hasher = Sha256::new();
    let mut found_any = false;
    for name in MANIFEST_FILES {
        let path = root.join(name);
        if let Ok(bytes) = std::fs::read(&path) {
            found_any = true;
            hasher.update(name.as_bytes());
            hasher.update([0u8]);
            hasher.update(&bytes);
            hasher.update([0u8]);
        }
    }
    found_any.then(|| hex::encode(hasher.finalize())[..12].to_string())
}

/// Compute a deterministic bullet ID from `(project_root, kind, scope_glob, normalized rule)`.
pub fn bullet_id(project_root: &str, kind: MemoryKind, scope_glob: &str, rule_text: &str) -> String {
    let normalized = rule_text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    let mut hasher = Sha256::new();
    hasher.update(project_root.as_bytes());
    hasher.update([0u8]);
    hasher.update(kind.as_str().as_bytes());
    hasher.update([0u8]);
    hasher.update(scope_glob.trim().as_bytes());
    hasher.update([0u8]);
    hasher.update(normalized.as_bytes());
    format!("ace-{}", &hex::encode(hasher.finalize())[..12])
}

/// Deterministic ACE Curator: applies incremental delta patches, deduplicates by ID,
/// enforces harmful>helpful deprecation, manifest invalidation, and anti-pattern TTL decay.
pub fn curate_deltas(
    project_root: &str,
    existing: &[AceBullet],
    deltas: &[MemoryDelta],
    current_manifest_hash: Option<&str>,
    now_ms: i64,
) -> Vec<AceBullet> {
    let mut bullets: Vec<AceBullet> = existing.to_vec();

    // 1. Bitemporally invalidate stale manifest-bound or TTL-expired anti-pattern bullets.
    for b in &mut bullets {
        if b.valid_until.is_some() {
            continue;
        }
        let manifest_stale = match (b.manifest_hash.as_deref(), current_manifest_hash) {
            (Some(old), Some(cur)) => old != cur,
            _ => false,
        };
        let ttl_expired = b.kind == MemoryKind::AntiPattern
            && now_ms.saturating_sub(b.last_used_at) > ANTI_PATTERN_TTL_MS;
        if manifest_stale || ttl_expired {
            b.valid_until = Some(now_ms);
            b.state = BulletState::Deprecated;
        }
    }

    // 2. Apply incremental delta ops (never monolithic rewrites).
    for delta in deltas {
        match delta {
            MemoryDelta::Add {
                kind,
                scope_glob,
                rule_text,
                evidence_turn_id,
                auto_activate,
            } => {
                let redacted = redact_secrets(rule_text);
                let clean = redacted.trim();
                if clean.is_empty() {
                    continue;
                }
                let scope = scope_glob.trim().to_string();
                let id = bullet_id(project_root, *kind, &scope, clean);

                // Conservative contradiction superseding (Etch-style): when a new
                // Convention/AntiPattern explicitly replaces an old value ("X instead of Y",
                // "drop Y", "not Y") or announces a change on the same subject, deprecate
                // the superseded bullet while preserving bitemporal history (`valid_until`).
                if matches!(kind, MemoryKind::Convention | MemoryKind::AntiPattern) {
                    for old in &mut bullets {
                        if old.id != id
                            && old.valid_until.is_none()
                            && matches!(old.kind, MemoryKind::Convention | MemoryKind::AntiPattern)
                            && is_superseded_by(&old.rule_text, clean)
                        {
                            old.state = BulletState::Deprecated;
                            old.valid_until = Some(now_ms);
                        }
                    }
                }

                if let Some(slot) = bullets.iter_mut().find(|b| b.id == id) {
                    slot.helpful_count = slot.helpful_count.saturating_add(1);
                    slot.last_used_at = now_ms;
                    slot.valid_until = None;
                    slot.manifest_hash = current_manifest_hash.map(str::to_string);
                    if (*auto_activate || slot.helpful_count >= 2) && slot.harmful_count == 0 {
                        slot.state = BulletState::Active;
                    }
                } else {
                    let state = if *auto_activate {
                        BulletState::Active
                    } else {
                        BulletState::Staged
                    };
                    bullets.push(AceBullet {
                        id,
                        project_root: project_root.to_string(),
                        kind: *kind,
                        scope_glob: scope,
                        rule_text: clean.to_string(),
                        evidence_turn_id: *evidence_turn_id,
                        manifest_hash: current_manifest_hash.map(str::to_string),
                        helpful_count: 1,
                        harmful_count: 0,
                        state,
                        valid_from: now_ms,
                        valid_until: None,
                        last_used_at: now_ms,
                    });
                }
            }
            MemoryDelta::BumpHelpful { id } => {
                if let Some(slot) = bullets.iter_mut().find(|b| b.id == *id) {
                    slot.helpful_count = slot.helpful_count.saturating_add(1);
                    slot.last_used_at = now_ms;
                    if slot.state == BulletState::Staged
                        && slot.helpful_count >= 2
                        && slot.harmful_count == 0
                    {
                        slot.state = BulletState::Active;
                    }
                }
            }
            MemoryDelta::BumpHarmful { id } => {
                if let Some(slot) = bullets.iter_mut().find(|b| b.id == *id) {
                    slot.harmful_count = slot.harmful_count.saturating_add(1);
                    if slot.harmful_count > slot.helpful_count {
                        slot.state = BulletState::Deprecated;
                        slot.valid_until = Some(now_ms);
                    }
                }
            }
            MemoryDelta::Invalidate { id } => {
                if let Some(slot) = bullets.iter_mut().find(|b| b.id == *id) {
                    slot.state = BulletState::Deprecated;
                    slot.valid_until = Some(now_ms);
                }
            }
        }
    }

    bullets
}

/// Compile a deterministic, prompt-cache-safe Tier-1 Repo Snapshot (<=1,200 tokens)
/// from active repo-wide ACE bullets and optional learned policy hints.
/// Contains ZERO timestamps, counters, or volatile text so Turn-1 KV-cache prefix
/// stays stable across sessions.
pub fn compile_tier1_snapshot(
    bullets: &[AceBullet],
    policy: Option<&ProjectPolicy>,
    now_ms: i64,
) -> Option<String> {
    let mut active: Vec<&AceBullet> = bullets
        .iter()
        .filter(|b| {
            b.state == BulletState::Active
                && b.scope_glob.is_empty()
                && b.is_valid_at(now_ms)
                && b.net_score() >= 0
        })
        .collect();

    // Deterministic sort: kind priority -> net_score DESC -> id ASC.
    active.sort_by(|a, b| {
        a.kind
            .priority()
            .cmp(&b.kind.priority())
            .then_with(|| b.net_score().cmp(&a.net_score()))
            .then_with(|| a.id.cmp(&b.id))
    });

    let mut lines: Vec<String> = Vec::new();
    let header = "Project playbook (compiled snapshot):";
    lines.push(header.to_string());
    let mut bytes = header.len() + 1;

    if let Some(pol) = policy {
        let hint = format!("- Navigation: {}", pol.discovery_mode.guidance_hint());
        if bytes + hint.len() + 1 <= MAX_TIER1_SNAPSHOT_BYTES {
            bytes += hint.len() + 1;
            lines.push(hint);
        }
    }

    let mut current_kind: Option<MemoryKind> = None;
    let mut added_bullet = false;
    for b in active {
        if current_kind != Some(b.kind) {
            let section = format!("{}:", b.kind.section_label());
            if bytes + section.len() + 1 > MAX_TIER1_SNAPSHOT_BYTES {
                break;
            }
            bytes += section.len() + 1;
            lines.push(section);
            current_kind = Some(b.kind);
        }
        let line = format!("- {}", b.rule_text);
        if bytes + line.len() + 1 > MAX_TIER1_SNAPSHOT_BYTES {
            break;
        }
        bytes += line.len() + 1;
        lines.push(line);
        added_bullet = true;
    }

    if !added_bullet && policy.is_none() {
        return None;
    }
    if lines.len() <= 1 {
        return None;
    }
    Some(lines.join("\n"))
}

/// Return active Tier-3 path-triggered rules whose `scope_glob` matches any of
/// `touched_paths` (prefix or simple `*` wildcard match), loaded lazily on demand.
pub fn matching_tier3_rules<'a>(
    bullets: &'a [AceBullet],
    touched_paths: &[String],
    now_ms: i64,
) -> Vec<&'a AceBullet> {
    if touched_paths.is_empty() {
        return Vec::new();
    }
    let mut matched: Vec<&AceBullet> = bullets
        .iter()
        .filter(|b| {
            b.state == BulletState::Active
                && !b.scope_glob.is_empty()
                && b.is_valid_at(now_ms)
                && touched_paths
                    .iter()
                    .any(|p| simple_glob_match(&b.scope_glob, p))
        })
        .collect();
    matched.sort_by(|a, b| b.net_score().cmp(&a.net_score()).then_with(|| a.id.cmp(&b.id)));
    matched
}

fn simple_glob_match(pattern: &str, path: &str) -> bool {
    let pat = pattern.trim().replace('\\', "/");
    let target = path.replace('\\', "/");
    if pat.is_empty() {
        return false;
    }
    if let Some((prefix, suffix)) = pat.split_once('*') {
        return target.starts_with(prefix)
            && target.ends_with(suffix)
            && target.len() >= prefix.len() + suffix.len();
    }
    target.starts_with(&pat) || target.contains(&pat)
}

/// Append matched Tier-3 path-triggered rules to a prompt (e.g. `/review`) without
/// mutating the frozen Tier-0/1/2 prefix cache.
pub fn append_tier3_rules(mut prompt: String, rules: &[&AceBullet]) -> String {
    if rules.is_empty() {
        return prompt;
    }
    prompt.push_str("\n\nPath-scoped project rules:");
    for rule in rules.iter().take(6) {
        prompt.push_str(&format!("\n- [{}] {}", rule.scope_glob, rule.rule_text));
    }
    prompt
}

/// Maximum number of newly staged bullets per repo per 24-hour window from the
/// idle sleep-time reflector so high-signal turns never spam the playbook.
pub const MAX_STAGED_PER_DAY: usize = 8;

/// Idle sleep-time reflector pass (0 ms foreground latency): inspects high-signal
/// turns (tool loops, repeated denials, oversized outputs/edits, or negative outcomes)
/// and stages atomic `Convention` / `AntiPattern` ACE deltas within a daily cap.
/// Returns the number of deltas applied.
pub fn reflect_high_signal_turn(
    store: &crate::store::Store,
    root: &Path,
    metrics: &crate::trace_learning::TurnMetrics,
    outcome_score: f64,
    now_ms: i64,
) -> usize {
    let project_root = root.to_string_lossy().into_owned();
    if project_root.trim().is_empty() {
        return 0;
    }

    let existing = store.load_ace_bullets(&project_root).unwrap_or_default();
    let mut deltas = Vec::new();
    let push_violation_delta =
        |kind: MemoryKind, rule_text: String, deltas: &mut Vec<MemoryDelta>| {
            let id = bullet_id(&project_root, kind, "", &rule_text);
            if let Some(prev) = existing
                .iter()
                .find(|b| b.id == id && b.valid_until.is_none() && b.state == BulletState::Active)
            {
                // If an active rule did NOT prevent this violation, penalize it
                // instead of inflating `helpful_count` via a colliding `Add`.
                deltas.push(MemoryDelta::BumpHarmful { id: prev.id.clone() });
            } else {
                deltas.push(MemoryDelta::Add {
                    kind,
                    scope_glob: String::new(),
                    rule_text,
                    evidence_turn_id: None,
                    auto_activate: false,
                });
            }
        };

    if let Some((ref tag, count)) = metrics.repeated_tag
        && crate::trace_learning::is_loop_guard_tag(tag)
        && count >= 5
    {
        let norm_tag = tag.to_ascii_lowercase();
        push_violation_delta(
            MemoryKind::AntiPattern,
            format!("Batch `{norm_tag}` passes instead of repeating sequential `{norm_tag}` calls."),
            &mut deltas,
        );
    }
    if metrics.oversized_run_tokens >= 2_500 {
        push_violation_delta(
            MemoryKind::Convention,
            "Prefer targeted test/check filters over verbose full-suite logs.".to_string(),
            &mut deltas,
        );
    }
    if metrics.oversized_edit_tokens >= 2_500 {
        push_violation_delta(
            MemoryKind::Convention,
            "Keep edits surgical using `ast_slice` context rather than rewriting large files."
                .to_string(),
            &mut deltas,
        );
    }
    if outcome_score <= -0.4 && metrics.denied >= 2 {
        push_violation_delta(
            MemoryKind::AntiPattern,
            "Check tool permissions or use read-only indexed tools before retrying denied commands."
                .to_string(),
            &mut deltas,
        );
    }

    if deltas.is_empty() {
        return 0;
    }

    let day_cutoff = now_ms.saturating_sub(86_400_000);
    let recent_staged = existing
        .iter()
        .filter(|b| b.state == BulletState::Staged && b.valid_from >= day_cutoff)
        .count();
    let remaining_budget = MAX_STAGED_PER_DAY.saturating_sub(recent_staged);
    if remaining_budget == 0 {
        return 0;
    }
    deltas.truncate(remaining_budget);

    let manifest_hash = compute_manifest_hash(root);
    let applied = deltas.len();
    let updated = curate_deltas(
        &project_root,
        &existing,
        &deltas,
        manifest_hash.as_deref(),
        now_ms,
    );
    for bullet in &updated {
        let _ = store.upsert_ace_bullet(bullet);
    }
    applied
}

/// Idle/post-verifier sleep-time hook: record a deterministic `shadow_verifier`
/// outcome into the project's bitemporal ACE bullet store and invalidate any
/// stale manifest-bound bullets.
pub fn record_verifier_observation(
    store: &crate::store::Store,
    root: &Path,
    check_name: &str,
    passed: bool,
    now_ms: i64,
) {
    let project_root = root.to_string_lossy().into_owned();
    let trimmed = check_name.trim();
    if project_root.trim().is_empty()
        || trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("diagnostics")
    {
        return;
    }
    let manifest_hash = compute_manifest_hash(root);
    let existing = store.load_ace_bullets(&project_root).unwrap_or_default();
    let rule = format!("Fastest verified check: `{check_name}`");
    let deltas = if passed {
        vec![MemoryDelta::Add {
            kind: MemoryKind::Command,
            scope_glob: String::new(),
            rule_text: rule,
            evidence_turn_id: None,
            auto_activate: true,
        }]
    } else {
        // Don't permanently blacklist a check on one compile failure; only refresh invalidation pass.
        Vec::new()
    };
    let updated = curate_deltas(
        &project_root,
        &existing,
        &deltas,
        manifest_hash.as_deref(),
        now_ms,
    );
    for bullet in &updated {
        let _ = store.upsert_ace_bullet(bullet);
    }
}

/// Redact secrets, tokens, private blocks, and credentials BEFORE truncation
/// so slicing for length can never sever a secret's marker from its value.
pub fn redact_secrets(raw: &str) -> String {
    let mut s = raw.to_string();

    // 1. Strip <private>...</private> blocks.
    while let Some(start) = s.find("<private>") {
        if let Some(end_rel) = s[start..].find("</private>") {
            s.replace_range(start..start + end_rel + "</private>".len(), "[REDACTED]");
        } else {
            s.replace_range(start.., "[REDACTED]");
            break;
        }
    }

    // 2. Strip PEM private key blocks.
    while let Some(start) = s.find("-----BEGIN ") {
        if let Some(end_marker) = s[start..].find("-----END ") {
            let after_end = start + end_marker;
            let stop = s[after_end..]
                .find('\n')
                .map_or(s.len(), |n| after_end + n);
            s.replace_range(start..stop, "[REDACTED_KEY]");
        } else {
            s.replace_range(start.., "[REDACTED_KEY]");
            break;
        }
    }

    // 3. Redact line-by-line credentials, Bearer tokens, URL passwords, and known key prefixes.
    let mut out_lines = Vec::new();
    for line in s.lines() {
        let mut line_out = redact_line_secrets(line);
        // Redact known API key prefixes & JWTs inside tokens.
        line_out = redact_prefixed_tokens(&line_out);
        out_lines.push(line_out);
    }
    out_lines.join("\n")
}

fn redact_line_secrets(line: &str) -> String {
    let mut out = line.to_string();
    let lower = out.to_ascii_lowercase();

    // URL embedded credentials: scheme://user:pass@host
    if let Some(scheme_pos) = lower.find("://") {
        let after_scheme = scheme_pos + 3;
        if let Some(at_rel) = out[after_scheme..].find('@') {
            let auth = &out[after_scheme..after_scheme + at_rel];
            if auth.contains(':') && !auth.contains(' ') && !auth.contains('/') {
                out.replace_range(after_scheme..after_scheme + at_rel, "[REDACTED]");
            }
        }
    }

    // Bearer tokens
    if let Some(pos) = out.to_ascii_lowercase().find("bearer ") {
        let val_start = pos + "bearer ".len();
        let val_end = out[val_start..]
            .find(|c: char| c.is_whitespace() || c == '"' || c == '\'')
            .map_or(out.len(), |n| val_start + n);
        if val_end > val_start + 6 {
            out.replace_range(val_start..val_end, "[REDACTED]");
        }
    }

    // KEY/TOKEN/SECRET/PASSWORD=value assignments
    let tokens: Vec<String> = out
        .split_whitespace()
        .map(|tok| {
            if let Some(eq) = tok.find('=') {
                let lhs = tok[..eq].to_ascii_uppercase();
                let rhs = &tok[eq + 1..];
                let sensitive = ["SECRET", "TOKEN", "PASSWORD", "PASSWD", "API_KEY", "APIKEY", "PRIVATE_KEY", "ACCESS_KEY"]
                    .iter()
                    .any(|k| lhs.contains(k));
                let placeholder = rhs.starts_with('$') || rhs.starts_with('<') || rhs.starts_with('{') || rhs.is_empty();
                if sensitive && !placeholder {
                    return format!("{}=[REDACTED]", &tok[..eq]);
                }
            }
            tok.to_string()
        })
        .collect();
    tokens.join(" ")
}

fn redact_prefixed_tokens(line: &str) -> String {
    const PREFIXES: [&str; 8] = [
        "sk-",
        "ghp_",
        "gho_",
        "github_pat_",
        "AIza",
        "xoxb-",
        "xoxp-",
        "AKIA",
    ];
    let tokens: Vec<String> = line
        .split_whitespace()
        .map(|tok| {
            let trimmed = tok.trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | ';' | ')' | '('));
            let is_jwt = trimmed.starts_with("eyJ") && trimmed.matches('.').count() == 2 && trimmed.len() > 24;
            let has_prefix = PREFIXES
                .iter()
                .any(|p| trimmed.starts_with(p) && trimmed.len() >= p.len() + 10);
            if is_jwt || has_prefix {
                "[REDACTED]".to_string()
            } else {
                tok.to_string()
            }
        })
        .collect();
    tokens.join(" ")
}

fn key_terms(text: &str) -> Vec<String> {
    const STOP: [&str; 26] = [
        "the", "and", "for", "that", "this", "with", "from", "into", "instead", "user",
        "rule", "always", "never", "make", "sure", "should", "dont", "not", "use", "using",
        "have", "keep", "more", "than", "when", "only",
    ];
    text.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
        .filter(|w| w.len() >= 3 && !STOP.contains(w))
        .map(ToOwned::to_owned)
        .collect()
}

/// Extract an explicitly replaced value from phrases like "vitest instead of jest",
/// "drop redis", or "not 60".
fn extract_replaced_value(new_lower: &str) -> Option<String> {
    for marker in ["instead of ", "rather than ", "replace ", "drop ", "stop using "] {
        if let Some(pos) = new_lower.find(marker) {
            let rest = new_lower[pos + marker.len()..].trim();
            let word: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .collect();
            if word.len() >= 3 {
                return Some(word);
            }
        }
    }
    None
}

/// Conservative contradiction check (Etch-style): returns true only when `new_rule`
/// clearly supersedes `old_rule` rather than merely discussing a related topic.
pub fn is_superseded_by(old_rule: &str, new_rule: &str) -> bool {
    let old_lower = old_rule.to_ascii_lowercase();
    let new_lower = new_rule.to_ascii_lowercase();
    if old_lower == new_lower {
        return false;
    }
    // 1. Explicit replacement naming the old value (e.g. "use vitest instead of jest" supersedes "use jest").
    if let Some(replaced) = extract_replaced_value(&new_lower) {
        let old_mentions_replaced = old_lower
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
            .any(|w| w == replaced);
        if old_mentions_replaced {
            return true;
        }
    }
    // 2. Shared subject with explicit change marker ("moved to", "replaces", "switched to", "now use").
    let announces_change = ["moved to ", "replaces ", "switched to ", "switch to ", "now use ", "change of plan"]
        .iter()
        .any(|m| new_lower.contains(m));
    if announces_change {
        let old_terms = key_terms(&old_lower);
        let new_terms = key_terms(&new_lower);
        if !old_terms.is_empty() {
            let overlap = old_terms.iter().filter(|t| new_terms.contains(t)).count();
            if overlap >= 2 && overlap * 2 >= old_terms.len() {
                return true;
            }
        }
    }
    false
}

/// Strip inline image markdown `![...](<...>)`, fenced code blocks, and quote chips
/// before checking whether a user message states a durable standing rule or decision.
fn clean_user_rule_text(raw: &str) -> String {
    // Drop fenced code blocks so pasted snippets never trigger preference/decision rules.
    let mut no_code = String::new();
    let mut in_fence = false;
    for line in raw.lines() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if !in_fence {
            no_code.push_str(line);
            no_code.push('\n');
        }
    }
    let mut s = redact_secrets(&no_code);
    while let Some(start) = s.find("![") {
        let Some(end_rel) = s[start..].find(')') else {
            break;
        };
        s.replace_range(start..=start + end_rel, " ");
    }
    if let Some(arrow) = s.find(") ->")
        && s[..arrow].contains("<chip:")
    {
        s = s[arrow + 4..].to_string();
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn split_sentences(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        let ch = bytes[i];
        let is_break = match ch {
            b'!' | b'\n' => true,
            b'.' => {
                // Do not split inside URLs or dotted filenames/extensions (`foo.rs`, `github.com`).
                let next_is_ws_or_end = i + 1 >= bytes.len() || bytes[i + 1].is_ascii_whitespace();
                let prev_is_dot = i > 0 && bytes[i - 1] == b'.';
                next_is_ws_or_end && !prev_is_dot
            }
            _ => false,
        };
        if is_break {
            let slice = text[start..i].trim();
            if slice.len() >= 12 {
                out.push(slice);
            }
            start = i + 1;
        }
        i += 1;
    }
    let tail = text[start..].trim();
    if tail.len() >= 12 {
        out.push(tail);
    }
    out
}

fn is_deictic_fragment(lower: &str) -> bool {
    [
        "don't like this",
        "don't like what you have",
        "do not like this",
        "let's go with option",
        "beside the date",
        "far right, like beside",
        "this color in light mode",
        "completely re-design this",
    ]
    .iter()
    .any(|frag| lower.contains(frag))
}

/// Extract a durable user preference, correction, or architectural decision from
/// the specific matching sentence(s) of a prompt (skipping one-turn-only requests,
/// questions, code blocks, and pasted logs > 1,500 bytes).
pub fn extract_standing_rule(user_text: &str) -> Option<(MemoryKind, String)> {
    if user_text.len() > 1_500 {
        return None;
    }
    let cleaned = clean_user_rule_text(user_text);
    let trimmed = cleaned.trim();
    if trimmed.len() < 16 || trimmed.starts_with('/') {
        return None;
    }
    let lower_all = trimmed.to_ascii_lowercase();
    if lower_all.starts_with("write a handoff note")
        || lower_all.starts_with("this is just a handoff")
        || lower_all.starts_with("update existing index docs")
        || lower_all.starts_with("commit and push")
    {
        return None;
    }

    let sentences = split_sentences(trimmed);
    let candidates: Vec<&str> = if sentences.is_empty() {
        vec![trimmed]
    } else {
        sentences
    };

    for sentence in candidates {
        let lower = sentence.to_ascii_lowercase();
        let has_permanent = lower.contains("always ") || lower.contains("never ");
        let is_one_turn_only = [
            "for now",
            "just acknowledge",
            "do not write code",
            "don't write code",
            "this time only",
            "only for this",
        ]
        .iter()
        .any(|m| lower.contains(m));
        if is_one_turn_only && !has_permanent {
            continue;
        }

        let is_anti = [
            "don't use ",
            "do not use ",
            "never use ",
            "never ",
            "don't like ",
            "do not like ",
            "don't want ",
            "should not ",
            "shouldn't ",
            "no layout shift",
            "no double ",
            "no resizing",
            "without layout shift",
            "stop using ",
        ]
        .iter()
        .any(|needle| lower.contains(needle));

        let is_decision = [
            "we decided to ",
            "let's go with ",
            "change of plan",
            "we will use ",
            "switch to ",
            "instead of ",
        ]
        .iter()
        .any(|needle| lower.contains(needle));

        let is_convention = [
            "always ",
            "throughout the whole app",
            "across the whole app",
            "across all routes",
            "all routes",
            "every route",
            "make sure ",
            "keep buttons ",
            "should be the same",
            "use the button ",
            "remember ",
            "must be ",
        ]
        .iter()
        .any(|needle| lower.contains(needle));

        if !is_anti && !is_decision && !is_convention {
            continue;
        }
        if is_deictic_fragment(&lower) {
            continue;
        }
        if sentence.ends_with('?') && !is_anti && !lower.contains("make sure") && !lower.contains("always ") {
            continue;
        }

        let kind = if is_anti && !is_decision {
            MemoryKind::AntiPattern
        } else {
            MemoryKind::Convention
        };
        let prefix = if is_decision { "Decision: " } else { "User rule: " };
        let mut rule = sentence.to_string();
        if rule.chars().count() > 170 {
            rule = rule.chars().take(169).collect::<String>() + "…";
        }
        return Some((kind, format!("{prefix}{rule}")));
    }
    None
}

fn normalize_shell_cmd(title: &str) -> String {
    let trimmed = title.trim();
    // For chained commands like `cd dir && cargo test`, take the last substantive segment.
    let last = trimmed
        .rsplit([';', '&'])
        .map(str::trim)
        .find(|seg| {
            !seg.is_empty()
                && !seg.starts_with("cd ")
                && !seg.starts_with("echo ")
                && !seg.starts_with("printf ")
                && *seg != "pwd"
        })
        .unwrap_or(trimmed);
    last.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn first_error_line(output: &str) -> Option<String> {
    let redacted = redact_secrets(output);
    let chosen = redacted
        .lines()
        .map(str::trim)
        .find(|l| {
            let low = l.to_ascii_lowercase();
            !l.is_empty()
                && (low.contains("error")
                    || low.contains("failed")
                    || low.contains("panic")
                    || low.contains("cannot ")
                    || low.contains("not found"))
        })
        .or_else(|| redacted.lines().rev().map(str::trim).find(|l| !l.is_empty()))?;
    let mut s = chosen.to_string();
    if s.chars().count() > 100 {
        s = s.chars().take(99).collect::<String>() + "…";
    }
    Some(s)
}

/// Deterministic Fix distillation (Etch-style): detect a command that failed,
/// followed by file edits, followed by the same command passing in the same turn.
pub fn distill_turn_fixes(turn_blocks: &[crate::model::Block]) -> Vec<String> {
    use crate::agent::{Kind, Status};
    use crate::model::Block;

    struct FailedCmd {
        norm_cmd: String,
        err_line: String,
        edited_files: Vec<String>,
    }

    let mut failed: Vec<FailedCmd> = Vec::new();
    let mut fixes: Vec<String> = Vec::new();

    for block in turn_blocks {
        let Block::Tool(tool) = block else { continue };
        if !tool.diffs.is_empty() {
            for diff in &tool.diffs {
                let name = crate::model::folder_name(&diff.path);
                for f in &mut failed {
                    if !f.edited_files.contains(&name) && f.edited_files.len() < 4 {
                        f.edited_files.push(name.clone());
                    }
                }
            }
            continue;
        }
        if tool.kind != Kind::Execute || tool.title.trim().is_empty() {
            continue;
        }
        let norm = normalize_shell_cmd(&tool.title);
        if norm.is_empty() {
            continue;
        }
        match tool.status {
            Status::Failed => {
                if !failed.iter().any(|f| f.norm_cmd == norm) {
                    let err_line = first_error_line(&tool.output)
                        .unwrap_or_else(|| "command failed".to_string());
                    failed.push(FailedCmd {
                        norm_cmd: norm,
                        err_line,
                        edited_files: Vec::new(),
                    });
                }
            }
            Status::Done => {
                if let Some(pos) = failed.iter().position(|f| {
                    !f.edited_files.is_empty()
                        && (f.norm_cmd == norm || norm.contains(&f.norm_cmd))
                }) {
                    let resolved = failed.remove(pos);
                    let cmd_short = if resolved.norm_cmd.chars().count() > 48 {
                        resolved.norm_cmd.chars().take(47).collect::<String>() + "…"
                    } else {
                        resolved.norm_cmd
                    };
                    let fix = format!(
                        "Fix `{cmd_short}` ({}): edited {}",
                        resolved.err_line,
                        resolved.edited_files.join(", ")
                    );
                    if !fixes.contains(&fix) {
                        fixes.push(fix);
                    }
                }
            }
            _ => {}
        }
    }
    fixes
}

/// Persist any deterministic fail→edit→pass fixes discovered in a completed turn.
pub fn record_turn_fixes(
    store: &crate::store::Store,
    root: &Path,
    turn_blocks: &[crate::model::Block],
    now_ms: i64,
) -> usize {
    let project_root = root.to_string_lossy().into_owned();
    if project_root.trim().is_empty() {
        return 0;
    }
    let fixes = distill_turn_fixes(turn_blocks);
    if fixes.is_empty() {
        return 0;
    }
    let existing = store.load_ace_bullets(&project_root).unwrap_or_default();
    let manifest_hash = compute_manifest_hash(root);
    let deltas: Vec<MemoryDelta> = fixes
        .into_iter()
        .take(2)
        .map(|rule_text| MemoryDelta::Add {
            kind: MemoryKind::Convention,
            scope_glob: String::new(),
            rule_text,
            evidence_turn_id: None,
            auto_activate: true,
        })
        .collect();
    let count = deltas.len();
    let updated = curate_deltas(
        &project_root,
        &existing,
        &deltas,
        manifest_hash.as_deref(),
        now_ms,
    );
    for bullet in &updated {
        let _ = store.upsert_ace_bullet(bullet);
    }
    count
}

/// Persist a detected standing rule/correction from a user message directly into
/// the project's active Tier-1 ACE memory so future sessions and handoffs obey it.
pub fn record_user_standing_rule(
    store: &crate::store::Store,
    root: &Path,
    user_text: &str,
    now_ms: i64,
) -> Option<String> {
    let project_root = root.to_string_lossy().into_owned();
    if project_root.trim().is_empty() {
        return None;
    }
    let (kind, rule_text) = extract_standing_rule(user_text)?;
    let existing = store.load_ace_bullets(&project_root).unwrap_or_default();
    let manifest_hash = compute_manifest_hash(root);
    let deltas = vec![MemoryDelta::Add {
        kind,
        scope_glob: String::new(),
        rule_text: rule_text.clone(),
        evidence_turn_id: None,
        auto_activate: true,
    }];
    let updated = curate_deltas(
        &project_root,
        &existing,
        &deltas,
        manifest_hash.as_deref(),
        now_ms,
    );
    for bullet in &updated {
        let _ = store.upsert_ace_bullet(bullet);
    }
    Some(rule_text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_user_standing_rules_and_skips_noise() {
        assert_eq!(extract_standing_rule("ok"), None);
        assert_eq!(extract_standing_rule("/compact"), None);
        assert_eq!(extract_standing_rule("what is this? ![Image 1](</tmp/a.png>)"), None);

        let (kind, rule) = extract_standing_rule(
            "i get layout shift on modal appearance, make sure it does not happen throughout the whole app",
        )
        .expect("layout shift rule should be captured");
        assert_eq!(kind, MemoryKind::Convention);
        assert!(rule.contains("layout shift"));

        let (kind2, rule2) = extract_standing_rule(
            "honestly i don't like the black color for activeness ![Image 1](</tmp/b.png>)",
        )
        .expect("color preference should be captured");
        assert_eq!(kind2, MemoryKind::AntiPattern);
        assert!(!rule2.contains("Image 1"));

        // One-turn-only qualifier is ignored unless permanent ("always"/"never").
        assert_eq!(
            extract_standing_rule("do not write code for now, just acknowledge"),
            None
        );

        // Decision extraction captures only the deciding sentence.
        let (kind3, rule3) = extract_standing_rule(
            "Looks great. Let's go with vitest instead of jest for unit tests.",
        )
        .expect("decision should be captured");
        assert_eq!(kind3, MemoryKind::Convention);
        assert!(rule3.starts_with("Decision: "));
        assert!(rule3.contains("vitest instead of jest"));
        assert!(!rule3.contains("Looks great"));
    }

    #[test]
    fn redacts_secrets_before_truncation_and_storage() {
        let raw = "Always use API_TOKEN=sk-1234567890abcdef123456 and Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjMifQ.signature123 and <private>my secret</private>";
        let cleaned = redact_secrets(raw);
        assert!(!cleaned.contains("sk-1234567890"));
        assert!(!cleaned.contains("eyJhbGci"));
        assert!(!cleaned.contains("my secret"));
        assert!(cleaned.contains("[REDACTED]"));
    }

    #[test]
    fn supersedes_contradicted_rules_conservatively() {
        let old = "Decision: Always use jest for unit tests";
        let replacement = "Decision: Let's go with vitest instead of jest for unit tests";
        assert!(is_superseded_by(old, replacement));
        assert!(!is_superseded_by(
            "User rule: Postgres holds the orders table",
            "Decision: Drop redis for session caching"
        ));

        let b1 = curate_deltas(
            "/repo",
            &[],
            &[MemoryDelta::Add {
                kind: MemoryKind::Convention,
                scope_glob: String::new(),
                rule_text: old.to_string(),
                evidence_turn_id: None,
                auto_activate: true,
            }],
            None,
            1_000,
        );
        assert_eq!(b1.len(), 1);
        assert_eq!(b1[0].state, BulletState::Active);

        let b2 = curate_deltas(
            "/repo",
            &b1,
            &[MemoryDelta::Add {
                kind: MemoryKind::Convention,
                scope_glob: String::new(),
                rule_text: replacement.to_string(),
                evidence_turn_id: None,
                auto_activate: true,
            }],
            None,
            2_000,
        );
        assert_eq!(b2.len(), 2);
        assert_eq!(b2[0].state, BulletState::Deprecated);
        assert_eq!(b2[0].valid_until, Some(2_000));
        assert_eq!(b2[1].state, BulletState::Active);
    }

    #[test]
    fn distills_deterministic_fail_edit_pass_fixes() {
        use crate::agent::{FileDiff, Kind, Status};
        use crate::model::{Block, ToolCall};
        use std::path::PathBuf;

        let blocks = vec![
            Block::Tool(ToolCall {
                id: "1".into(),
                title: "cd worker && npm run typecheck".into(),
                kind: Kind::Execute,
                status: Status::Failed,
                diffs: vec![],
                output: "src/index.ts(12,5): error TS2322: Type 'string' is not assignable".into(),
                locations: vec![],
                subagent: None,
            }),
            Block::Tool(ToolCall {
                id: "2".into(),
                title: "Edit src/index.ts".into(),
                kind: Kind::Edit,
                status: Status::Done,
                diffs: vec![FileDiff {
                    path: PathBuf::from("src/index.ts"),
                    old: Some("a".into()),
                    new: "b".into(),
                }],
                output: String::new(),
                locations: vec![],
                subagent: None,
            }),
            Block::Tool(ToolCall {
                id: "3".into(),
                title: "npm run typecheck".into(),
                kind: Kind::Execute,
                status: Status::Done,
                diffs: vec![],
                output: "0 errors".into(),
                locations: vec![],
                subagent: None,
            }),
        ];
        let fixes = distill_turn_fixes(&blocks);
        assert_eq!(fixes.len(), 1);
        assert!(fixes[0].contains("npm run typecheck"));
        assert!(fixes[0].contains("TS2322"));
        assert!(fixes[0].contains("index.ts"));
    }

    #[test]
    fn curator_deduplicates_promotes_and_invalidates_on_manifest_change() {
        let root = "/tmp/repo-ace";
        let d1 = vec![
            MemoryDelta::Add {
                kind: MemoryKind::Command,
                scope_glob: String::new(),
                rule_text: "Fastest verified check: `cargo check --offline --quiet`".into(),
                evidence_turn_id: Some(1),
                auto_activate: true,
            },
            MemoryDelta::Add {
                kind: MemoryKind::Convention,
                scope_glob: String::new(),
                rule_text: "Use `Store::open_in` in unit tests instead of touching user home.".into(),
                evidence_turn_id: Some(1),
                auto_activate: false,
            },
        ];
        let bullets = curate_deltas(root, &[], &d1, Some("hash-v1"), 1_000);
        assert_eq!(bullets.len(), 2);
        let cmd = bullets.iter().find(|b| b.kind == MemoryKind::Command).unwrap();
        let conv = bullets.iter().find(|b| b.kind == MemoryKind::Convention).unwrap();
        assert_eq!(cmd.state, BulletState::Active);
        assert_eq!(conv.state, BulletState::Staged);

        // Second helpful confirmation promotes the convention to Active.
        let bullets = curate_deltas(
            root,
            &bullets,
            &[MemoryDelta::BumpHelpful {
                id: conv.id.clone(),
            }],
            Some("hash-v1"),
            2_000,
        );
        let conv2 = bullets.iter().find(|b| b.kind == MemoryKind::Convention).unwrap();
        assert_eq!(conv2.state, BulletState::Active);
        assert_eq!(conv2.helpful_count, 2);

        // Manifest change bitemporally invalidates old bullets.
        let bullets = curate_deltas(root, &bullets, &[], Some("hash-v2"), 3_000);
        assert!(bullets.iter().all(|b| b.state == BulletState::Deprecated));
        assert!(bullets.iter().all(|b| b.valid_until == Some(3_000)));
    }

    #[test]
    fn anti_pattern_decays_after_ttl_to_prevent_false_negative_lockin() {
        let root = "/tmp/repo-ttl";
        let bullets = curate_deltas(
            root,
            &[],
            &[MemoryDelta::Add {
                kind: MemoryKind::AntiPattern,
                scope_glob: String::new(),
                rule_text: "Avoid --all-targets when offline".into(),
                evidence_turn_id: None,
                auto_activate: false,
            }],
            None,
            1_000,
        );
        assert!(bullets[0].is_valid_at(1_000 + ANTI_PATTERN_TTL_MS - 1));
        assert!(!bullets[0].is_valid_at(1_000 + ANTI_PATTERN_TTL_MS + 1));

        let decayed = curate_deltas(root, &bullets, &[], None, 1_000 + ANTI_PATTERN_TTL_MS + 1);
        assert_eq!(decayed[0].state, BulletState::Deprecated);
        assert!(decayed[0].valid_until.is_some());
    }

    #[test]
    fn tier1_snapshot_is_deterministic_capped_and_tier3_matches_globs() {
        let root = "/tmp/repo-snap";
        let mut bullets = Vec::new();
        for i in 0..80 {
            bullets.push(AceBullet {
                id: format!("ace-{i:04}"),
                project_root: root.into(),
                kind: MemoryKind::Convention,
                scope_glob: String::new(),
                rule_text: format!("Convention rule #{i}: keep modules small and deterministic."),
                evidence_turn_id: None,
                manifest_hash: None,
                helpful_count: 3,
                harmful_count: 0,
                state: BulletState::Active,
                valid_from: 1_000,
                valid_until: None,
                last_used_at: 1_000,
            });
        }
        bullets.push(AceBullet {
            id: "ace-scoped".into(),
            project_root: root.into(),
            kind: MemoryKind::SkillTrigger,
            scope_glob: "migrations/*.sql".into(),
            rule_text: "Never edit already-released SQL migrations.".into(),
            evidence_turn_id: None,
            manifest_hash: None,
            helpful_count: 4,
            harmful_count: 0,
            state: BulletState::Active,
            valid_from: 1_000,
            valid_until: None,
            last_used_at: 1_000,
        });

        let snap_a = compile_tier1_snapshot(&bullets, Some(&ProjectPolicy::default()), 2_000)
            .expect("snapshot should compile");
        let snap_b = compile_tier1_snapshot(&bullets, Some(&ProjectPolicy::default()), 9_000)
            .expect("snapshot should compile");
        assert_eq!(snap_a, snap_b, "Tier-1 snapshot must be byte-identical for KV cache hits");
        assert!(
            snap_a.len() <= MAX_TIER1_SNAPSHOT_BYTES,
            "Tier-1 snapshot must obey <=1,200-token cap"
        );
        assert!(
            !snap_a.contains("Never edit already-released SQL migrations"),
            "Tier-3 scoped rules must not leak into Tier-1 snapshot"
        );

        let matched = matching_tier3_rules(
            &bullets,
            &["migrations/20261226_test.sql".to_string()],
            2_000,
        );
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0].id, "ace-scoped");

        let enriched = append_tier3_rules("Base review prompt".into(), &matched);
        assert!(enriched.contains("Path-scoped project rules:"));
        assert!(enriched.contains("[migrations/*.sql] Never edit already-released SQL migrations."));
    }

    #[test]
    fn standing_rule_skips_deictic_fragments_and_preserves_urls() {
        assert!(extract_standing_rule("I don't like what you have").is_none());
        assert!(extract_standing_rule("let's go with option 1").is_none());
        assert!(extract_standing_rule("don't like this color in light mode").is_none());
        let (_, rule) = extract_standing_rule(
            "Always follow the layout spec in https://github.com/org/repo/docs.md for cards.",
        )
        .expect("concrete rule with URL should extract");
        assert!(
            rule.contains("https://github.com/org/repo/docs.md"),
            "URL must not be split at dots: {rule}"
        );
    }

    #[test]
    fn reflect_penalizes_repeated_active_violation_instead_of_bumping_helpful() {
        let dir = std::env::temp_dir().join(format!("chat-ace-penalty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = crate::store::Store::open_in(&dir).unwrap();
        let root = dir.join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let root_str = root.to_string_lossy().into_owned();

        let rule_text = "Prefer targeted test/check filters over verbose full-suite logs.";
        let active = AceBullet {
            id: bullet_id(&root_str, MemoryKind::Convention, "", rule_text),
            project_root: root_str.clone(),
            kind: MemoryKind::Convention,
            scope_glob: String::new(),
            rule_text: rule_text.into(),
            evidence_turn_id: None,
            manifest_hash: compute_manifest_hash(&root),
            helpful_count: 1,
            harmful_count: 0,
            state: BulletState::Active,
            valid_from: 1_000,
            valid_until: None,
            last_used_at: 1_000,
        };
        store.upsert_ace_bullet(&active).unwrap();

        let metrics = crate::trace_learning::TurnMetrics {
            oversized_run_tokens: 4_000,
            ..Default::default()
        };
        reflect_high_signal_turn(&store, &root, &metrics, 0.5, 2_000);
        let after = store.load_ace_bullets(&root_str).unwrap();
        let updated = after.iter().find(|b| b.id == active.id).unwrap();
        assert_eq!(updated.helpful_count, 1, "must not inflate helpful_count on repeat violation");
        assert_eq!(updated.harmful_count, 1, "must bump harmful_count when active rule fails");

        // Bogus `diagnostics` check name must never be inserted.
        record_verifier_observation(&store, &root, "diagnostics", true, 3_000);
        let after_diag = store.load_ace_bullets(&root_str).unwrap();
        assert!(
            !after_diag.iter().any(|b| b.rule_text.contains("`diagnostics`")),
            "vacuous diagnostics check must not enter ACE memory"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
