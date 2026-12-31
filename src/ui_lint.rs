//! Agent-ready static UI guardrails inspired by `jakubkrehel/outtrue`.
//!
//! Enforces design-system tokens, reduced-motion safety, interactive affordances,
//! and concentric corner radii deterministically across:
//! 1. Web repos via `oxlint` / `outtrue` detection in the shadow verifier.
//! 2. Chat++'s own GPUI workspace UI (`src/workspace/*.rs`).
//! 3. `/prototype` canvas screens (`.chat/canvases/*/screens/*.html`).

use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// Tiered strictness presets matching Outtrue's `base` / `recommended` / `all` model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiLintTier {
    /// Disable UI lint guardrails completely.
    Off,
    /// High-signal defects only: raw hex colors breaking themes, missing reduced-motion guards.
    Base,
    /// Balanced default: adds font-scale, corner-token, clickable-affordance, and focus-visible rules.
    #[default]
    Recommended,
    /// Full polish: adds concentric-border-radius and strict 4px-grid spacing checks.
    All,
}

impl UiLintTier {
    pub const ALL: [Self; 4] = [Self::Off, Self::Base, Self::Recommended, Self::All];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Base => "Base",
            Self::Recommended => "Recommended",
            Self::All => "All",
        }
    }

    /// Whether a rule belonging to `rule_tier` is active under `self`.
    pub const fn includes(self, rule_tier: Self) -> bool {
        match self {
            Self::Off => false,
            Self::Base => matches!(rule_tier, Self::Base),
            Self::Recommended => matches!(rule_tier, Self::Base | Self::Recommended),
            Self::All => !matches!(rule_tier, Self::Off),
        }
    }
}

/// One deterministic UI lint violation with `path:line` formatting compatible
/// with `shadow_verifier`'s AST-context extractor and repair prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiLintFinding {
    pub file: String,
    pub line: usize,
    pub rule: &'static str,
    pub tier: UiLintTier,
    pub message: String,
    pub fix_hint: &'static str,
}

impl UiLintFinding {
    pub fn format_diagnostic(&self) -> String {
        format!(
            "{}:{}: error [{}] {} ({})",
            self.file, self.line, self.rule, self.message, self.fix_hint
        )
    }

    /// Machine-compact JSONL diagnostic tuple for `#DIAG1` repair prompts.
    pub fn to_diag_ir_json(&self) -> String {
        serde_json::json!({
            "f": self.file,
            "l": self.line,
            "c": self.rule,
            "m": self.message,
            "h": self.fix_hint,
        })
        .to_string()
    }
}

const LOCAL_OXLINT_ARGS: &[&str] = &["--quiet"];
const NPX_OXLINT_ARGS: &[&str] = &["--no-install", "oxlint", "--quiet"];

/// Detect a local `oxlint` / `outtrue` web UI linter in `root` without invoking
/// network installs. Returns `(command, args)` when the repo is configured for it.
pub fn detect_web_ui_linter(root: &Path) -> Option<(&'static str, &'static [&'static str])> {
    let pkg_path = root.join("package.json");
    if !pkg_path.is_file() {
        return None;
    }
    let has_config = root.join(".oxlintrc.json").is_file()
        || root.join("oxlint.json").is_file()
        || root.join("oxlint.config.ts").is_file()
        || root.join("oxlint.config.mjs").is_file();
    let mentions_outtrue_or_oxlint = fs::read_to_string(&pkg_path)
        .ok()
        .is_some_and(|txt| txt.contains("\"outtrue\"") || txt.contains("\"oxlint\""));

    if !has_config && !mentions_outtrue_or_oxlint {
        return None;
    }
    if root.join("node_modules/.bin/oxlint").is_file() {
        return Some(("./node_modules/.bin/oxlint", LOCAL_OXLINT_ARGS));
    }
    if mentions_outtrue_or_oxlint {
        return Some(("npx", NPX_OXLINT_ARGS));
    }
    None
}

/// Lint all touched GPUI (`src/workspace/*.rs`) and Prototype Canvas
/// (`.chat/canvases/**/*.html`) files under `root` at the requested `tier`.
pub fn lint_touched_files(
    root: &Path,
    touched_files: &[PathBuf],
    tier: UiLintTier,
) -> Vec<UiLintFinding> {
    if tier == UiLintTier::Off {
        return Vec::new();
    }
    let mut findings = Vec::new();
    for path in touched_files {
        let rel = path
            .strip_prefix(root)
            .unwrap_or(path.as_path())
            .to_string_lossy()
            .replace('\\', "/");
        let abs = if path.is_absolute() {
            path.clone()
        } else {
            root.join(path)
        };
        let Ok(source) = fs::read_to_string(&abs) else {
            continue;
        };
        if is_gpui_ui_file(&rel) {
            findings.extend(lint_gpui_source(&rel, &source, tier));
        } else if is_canvas_screen_file(&rel) {
            findings.extend(lint_canvas_html(&rel, &source, tier));
        }
    }
    if tier == UiLintTier::All {
        findings.extend(crate::ui_creativity::lint_anti_slop(root, touched_files));
    }
    findings
}

fn is_gpui_ui_file(rel: &str) -> bool {
    rel.starts_with("src/workspace/")
        && rel.ends_with(".rs")
        && !rel.contains("/e2e/")
        && !rel.ends_with("/e2e.rs")
}

fn is_canvas_screen_file(rel: &str) -> bool {
    (rel.starts_with(".chat/canvases/") || rel.contains("/.chat/canvases/"))
        && rel.ends_with(".html")
}

fn line_ignored(line: &str, rule: &str) -> bool {
    line.contains("ui-lint-ignore") && (!line.contains("ui-lint-ignore:") || line.contains(rule))
}

fn strip_rust_line_comment(line: &str) -> &str {
    // Simple split that avoids tripping on URLs (`http://`, `file://`).
    let bytes = line.as_bytes();
    for i in 0..bytes.len().saturating_sub(1) {
        if bytes[i] == b'/' && bytes[i + 1] == b'/' && (i == 0 || bytes[i - 1] != b':') {
            return &line[..i];
        }
    }
    line
}

/// Extract a leading positive `f32` literal right after `needle` on `code`, e.g.
/// `px(14.)` -> `Some(14.0)`.
fn extract_px_literal(code: &str, needle: &str) -> Option<f32> {
    let idx = code.find(needle)?;
    let rest = code[idx + needle.len()..].trim_start();
    let num: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    if num.is_empty() || num == "." {
        return None;
    }
    let after = rest[num.len()..].trim_start();
    if !after.starts_with(')') {
        return None;
    }
    num.parse::<f32>().ok()
}

/// Lint a single GPUI Rust UI source file (`src/workspace/*.rs`).
pub fn lint_gpui_source(rel_path: &str, source: &str, tier: UiLintTier) -> Vec<UiLintFinding> {
    if tier == UiLintTier::Off || rel_path.ends_with("theme.rs") {
        return Vec::new();
    }
    let lines: Vec<&str> = source.lines().collect();
    let mut findings = Vec::new();

    for (idx, &raw_line) in lines.iter().enumerate() {
        let trimmed = raw_line.trim();
        // Stop scanning once we enter unit test modules at the bottom of a file.
        if trimmed == "#[cfg(test)]" {
            break;
        }
        let code = strip_rust_line_comment(raw_line);
        if code.trim().is_empty() {
            continue;
        }
        let line_no = idx + 1;

        // 1. Base: gpui/no-raw-color (raw hex literals break the 51 built-in themes)
        if tier.includes(UiLintTier::Base)
            && !line_ignored(raw_line, "gpui/no-raw-color")
            && (code.contains("rgb(0x") || code.contains("rgba(0x"))
        {
            findings.push(UiLintFinding {
                file: rel_path.to_string(),
                line: line_no,
                rule: "gpui/no-raw-color",
                tier: UiLintTier::Base,
                message: "Hardcoded hex color bypasses semantic theme Palette tokens".into(),
                fix_hint: "use rgb(colors.<token>) instead of rgb(0x...)",
            });
        }

        // 2. Base: gpui/reduced-motion (.with_animation without motion::reduced() guard)
        if tier.includes(UiLintTier::Base)
            && !line_ignored(raw_line, "gpui/reduced-motion")
            && code.contains(".with_animation(")
        {
            let window_start = idx.saturating_sub(25);
            let window_end = (idx + 6).min(lines.len());
            let has_guard = lines[window_start..window_end]
                .iter()
                .any(|l| l.contains("motion::reduced") || l.contains("reduced()"));
            if !has_guard {
                findings.push(UiLintFinding {
                    file: rel_path.to_string(),
                    line: line_no,
                    rule: "gpui/reduced-motion",
                    tier: UiLintTier::Base,
                    message: "`.with_animation(...)` missing `crate::motion::reduced()` guard".into(),
                    fix_hint: "skip or settle animation when crate::motion::reduced() is true",
                });
            }
        }

        // 3. Recommended: gpui/no-raw-font-size
        if tier.includes(UiLintTier::Recommended)
            && !line_ignored(raw_line, "gpui/no-raw-font-size")
            && let Some(size) = extract_px_literal(code, ".text_size(px(")
        {
            findings.push(UiLintFinding {
                file: rel_path.to_string(),
                line: line_no,
                rule: "gpui/no-raw-font-size",
                tier: UiLintTier::Recommended,
                message: format!("Raw font size `px({size})` bypasses user font scaling"),
                fix_hint: "use crate::theme::scaled_ui(...) or scaled_mono(...)",
            });
        }

        // 4. Recommended: gpui/no-raw-radius (values > 4px should honor theme corner scale)
        if tier.includes(UiLintTier::Recommended)
            && !line_ignored(raw_line, "gpui/no-raw-radius")
            && let Some(radius) = extract_px_literal(code, ".rounded(px(")
            && radius > 4.0
        {
            findings.push(UiLintFinding {
                file: rel_path.to_string(),
                line: line_no,
                rule: "gpui/no-raw-radius",
                tier: UiLintTier::Recommended,
                message: format!("Raw corner radius `px({radius})` bypasses `colors.corner(...)`"),
                fix_hint: "use .rounded(px(colors.corner(...)))",
            });
        }

        // 5. Recommended: gpui/clickable-affordance
        if tier.includes(UiLintTier::Recommended)
            && !line_ignored(raw_line, "gpui/clickable-affordance")
            && code.contains(".on_click(")
            && !has_clickable_affordance_for_on_click(&lines, idx)
        {
            findings.push(UiLintFinding {
                file: rel_path.to_string(),
                line: line_no,
                rule: "gpui/clickable-affordance",
                tier: UiLintTier::Recommended,
                message: "Interactive `.on_click(...)` element is missing `.cursor_pointer()`"
                    .into(),
                fix_hint: "add .cursor_pointer() and a visible .hover(...) state",
            });
        }

        // 6. All: gpui/concentric-radius (nested corner radius >= immediate parent corner radius)
        if tier.includes(UiLintTier::All)
            && !line_ignored(raw_line, "gpui/concentric-radius")
            && let Some(inner_r) = extract_px_literal(code, ".rounded(px(colors.corner(")
        {
            let indent = raw_line.len() - raw_line.trim_start().len();
            let search_start = idx.saturating_sub(18);
            for prev in (search_start..idx).rev() {
                let prev_line = lines[prev];
                let prev_indent = prev_line.len() - prev_line.trim_start().len();
                if prev_indent < indent
                    && let Some(outer_r) =
                        extract_px_literal(strip_rust_line_comment(prev_line), ".rounded(px(colors.corner(")
                {
                    let pad_start = prev.saturating_sub(6);
                    let has_padding = lines[pad_start..idx].iter().any(|l| {
                        l.contains(".p(")
                            || l.contains(".px(")
                            || l.contains(".py(")
                            || l.contains(".p_")
                            || l.contains(".px_")
                            || l.contains(".py_")
                    });
                    if has_padding && inner_r >= outer_r {
                        findings.push(UiLintFinding {
                            file: rel_path.to_string(),
                            line: line_no,
                            rule: "gpui/concentric-radius",
                            tier: UiLintTier::All,
                            message: format!(
                                "Nested radius `corner({inner_r})` >= parent `corner({outer_r})` inside padded container"
                            ),
                            fix_hint: "set inner radius to outer_radius - padding",
                        });
                    }
                    break;
                }
            }
        }
    }

    findings
}

fn has_clickable_affordance_for_on_click(lines: &[&str], idx: usize) -> bool {
    const BUILTIN_CLICKABLES: &[&str] = &[
        "Button::new(",
        "Switch::new(",
        "Radio::new(",
        "Checkbox::new(",
        "Item::new(",
        "theme_swatch_card(",
        "icon_button(",
        "chrome_icon_button(",
        "compact_icon_button(",
        "toggle(",
    ];

    let raw_line = lines[idx];
    let code = strip_rust_line_comment(raw_line);
    if code.contains("cursor_pointer")
        || BUILTIN_CLICKABLES.iter().any(|pat| code.contains(pat))
    {
        return true;
    }

    let on_click_indent = raw_line.len() - raw_line.trim_start().len();

    // Check immediately following lines of the same chain.
    let forward_end = (idx + 6).min(lines.len());
    for line in &lines[idx + 1..forward_end] {
        let trimmed = line.trim_start();
        if trimmed.is_empty() {
            continue;
        }
        let indent = line.len() - trimmed.len();
        if indent < on_click_indent {
            break;
        }
        if indent == on_click_indent && strip_rust_line_comment(line).contains("cursor_pointer") {
            return true;
        }
    }

    // Walk backward up the same builder chain (stopping when leaving the enclosing
    // statement/item) to find `.cursor_pointer()` or a built-in clickable constructor.
    let start = idx.saturating_sub(120);
    for prev in (start..idx).rev() {
        let line = lines[prev];
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        let prev_code = strip_rust_line_comment(line);
        let indent = line.len() - trimmed.len();
        if indent <= on_click_indent {
            if prev_code.contains("cursor_pointer")
                || BUILTIN_CLICKABLES.iter().any(|pat| prev_code.contains(pat))
            {
                return true;
            }
            if prev_code.trim_end().ends_with(';')
                || prev_code.trim_start().starts_with("fn ")
                || prev_code.trim_start().starts_with("pub ")
            {
                break;
            }
            if indent < on_click_indent && !trimmed.starts_with('.') {
                break;
            }
        }
    }

    false
}

/// Lint a `/prototype` HTML screen against `tokens.css` / `kit.css` guardrails.
pub fn lint_canvas_html(rel_path: &str, source: &str, tier: UiLintTier) -> Vec<UiLintFinding> {
    if tier == UiLintTier::Off {
        return Vec::new();
    }
    let mut findings = Vec::new();
    let has_reduced_motion = source.contains("prefers-reduced-motion");
    let has_focus_visible = source.contains(":focus-visible");
    let mut in_style = false;
    let mut reported_reduced_motion = false;

    for (idx, raw_line) in source.lines().enumerate() {
        let lower = raw_line.to_ascii_lowercase();
        if lower.contains("<style") {
            in_style = true;
        }
        let check_css = in_style || lower.contains("style=");
        let line_no = idx + 1;

        if check_css {
            // 1. Base: canvas/no-raw-color
            if tier.includes(UiLintTier::Base)
                && !line_ignored(raw_line, "canvas/no-raw-color")
                && has_raw_css_color(raw_line)
            {
                findings.push(UiLintFinding {
                    file: rel_path.to_string(),
                    line: line_no,
                    rule: "canvas/no-raw-color",
                    tier: UiLintTier::Base,
                    message: "Raw CSS color literal bypasses `tokens.css` variables".into(),
                    fix_hint: "use var(--color-...) from tokens.css",
                });
            }

            // 2. Recommended: canvas/focus-visible
            if tier.includes(UiLintTier::Recommended)
                && !line_ignored(raw_line, "canvas/focus-visible")
                && !has_focus_visible
                && (lower.contains("outline: none")
                    || lower.contains("outline:none")
                    || lower.contains("outline: 0")
                    || lower.contains("outline:0"))
            {
                findings.push(UiLintFinding {
                    file: rel_path.to_string(),
                    line: line_no,
                    rule: "canvas/focus-visible",
                    tier: UiLintTier::Recommended,
                    message: "Stripping focus outline without a `:focus-visible` replacement".into(),
                    fix_hint: "provide a visible :focus-visible ring instead of outline: none",
                });
            }

            // 3. Recommended: canvas/reduced-motion
            if tier.includes(UiLintTier::Recommended)
                && !reported_reduced_motion
                && !has_reduced_motion
                && !line_ignored(raw_line, "canvas/reduced-motion")
                && (lower.contains("@keyframes") || lower.contains("animation:"))
            {
                reported_reduced_motion = true;
                findings.push(UiLintFinding {
                    file: rel_path.to_string(),
                    line: line_no,
                    rule: "canvas/reduced-motion",
                    tier: UiLintTier::Recommended,
                    message: "CSS animation defined without `@media (prefers-reduced-motion: reduce)`"
                        .into(),
                    fix_hint: "add a prefers-reduced-motion media query",
                });
            }

            // 4. All: canvas/no-raw-spacing (non-4px-grid padding/margin/gap)
            if tier.includes(UiLintTier::All)
                && !line_ignored(raw_line, "canvas/no-raw-spacing")
                && let Some(bad_px) = find_off_grid_spacing_px(&lower)
            {
                findings.push(UiLintFinding {
                    file: rel_path.to_string(),
                    line: line_no,
                    rule: "canvas/no-raw-spacing",
                    tier: UiLintTier::All,
                    message: format!("Off-grid spacing `{bad_px}px` bypasses 4px `tokens.css` scale"),
                    fix_hint: "use var(--space-1..12) on the 4px grid",
                });
            }
        }

        if lower.contains("</style>") {
            in_style = false;
        }
    }

    findings
}

fn has_raw_css_color(line: &str) -> bool {
    let trimmed = line.trim();
    // Ignore CSS custom property declarations (`--foo: #fff;`) and HTML links (`href="#..."`).
    if trimmed.starts_with("--") {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("rgb(") || lower.contains("rgba(") || lower.contains("hsl(") {
        return true;
    }
    let bytes = trimmed.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'#' {
            let prev = i.checked_sub(1).map(|p| bytes[p]);
            // Skip `href="#id"` or `url(#id)`.
            if matches!(prev, Some(b'"' | b'\'' | b'(')) {
                continue;
            }
            let hex_len = bytes[i + 1..]
                .iter()
                .take_while(|c| c.is_ascii_hexdigit())
                .count();
            if matches!(hex_len, 3 | 4 | 6 | 8) {
                return true;
            }
        }
    }
    false
}

fn find_off_grid_spacing_px(lower_line: &str) -> Option<u32> {
    for prop in ["padding:", "margin:", "gap:"] {
        if let Some(pos) = lower_line.find(prop) {
            let rest = &lower_line[pos + prop.len()..];
            let value = rest.split(';').next().unwrap_or(rest);
            for token in value.split_whitespace() {
                if let Some(num_str) = token.strip_suffix("px")
                    && let Ok(val) = num_str.parse::<u32>()
                    && val > 2
                    && !val.is_multiple_of(4)
                {
                    return Some(val);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpui_lint_catches_raw_values_and_respects_tiers_and_ignore() {
        let src = r#"
fn demo(colors: Palette) {
    let a = div().bg(rgb(0x112233));
    let b = div().bg(rgb(0x112233)); // ui-lint-ignore: gpui/no-raw-color
    let c = div().text_size(px(13.)).rounded(px(12.));
    let d = div().on_click(|_, _, _| {});
    let e = div().with_animation("x", Animation::new(d), |el, _| el);
}
#[cfg(test)]
mod tests {
    fn ignored() { let _ = rgb(0xffffff); }
}
"#;
        let base = lint_gpui_source("src/workspace/demo.rs", src, UiLintTier::Base);
        let base_rules: Vec<&str> = base.iter().map(|f| f.rule).collect();
        assert_eq!(base_rules, vec!["gpui/no-raw-color", "gpui/reduced-motion"]);

        let rec = lint_gpui_source("src/workspace/demo.rs", src, UiLintTier::Recommended);
        let rec_rules: Vec<&str> = rec.iter().map(|f| f.rule).collect();
        assert!(rec_rules.contains(&"gpui/no-raw-font-size"));
        assert!(rec_rules.contains(&"gpui/no-raw-radius"));
        assert!(rec_rules.contains(&"gpui/clickable-affordance"));

        assert!(lint_gpui_source("src/theme.rs", src, UiLintTier::All).is_empty());
        assert!(lint_gpui_source("src/workspace/demo.rs", src, UiLintTier::Off).is_empty());
    }

    #[test]
    fn gpui_clickable_affordance_allows_builtin_controls_and_long_chains() {
        let mut src = String::from(
            r#"
fn demo() {
    let a = Switch::new("s")
        .checked(true)
        .on_click(|_, _, _| {});
    let b = Button::new("b")
        .label("Add")
        .on_click(|_, _, _| {});
    let c = Item::new("Theme")
        .checked(true)
        .on_click(|_, _| {});
    let d = row()
        .id("long-row")
        .cursor_pointer()
"#,
        );
        for _ in 0..35 {
            src.push_str("        .child(div())\n");
        }
        src.push_str("        .on_click(|_, _, _| {});\n}\n");

        let findings = lint_gpui_source("src/workspace/demo.rs", &src, UiLintTier::Recommended);
        assert!(findings.is_empty(), "unexpected findings: {findings:?}");
    }

    #[test]
    fn gpui_concentric_radius_flags_nested_mismatch_in_all_tier() {
        let src = r#"
fn card(colors: Palette) {
    div()
        .p(px(8.))
        .rounded(px(colors.corner(10.)))
        .child(
            div()
                .rounded(px(colors.corner(12.)))
        );
}
"#;
        assert!(lint_gpui_source("src/workspace/card.rs", src, UiLintTier::Recommended).is_empty());
        let all = lint_gpui_source("src/workspace/card.rs", src, UiLintTier::All);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].rule, "gpui/concentric-radius");
    }

    #[test]
    fn canvas_lint_catches_raw_colors_focus_motion_and_off_grid_spacing() {
        let html = r##"
<style>
  .btn {
    color: #18181b;
    padding: 13px;
    outline: none;
    animation: pop 200ms ease-out;
  }
</style>
<a href="#top">Top</a>
"##;
        let all = lint_canvas_html(".chat/canvases/app/screens/home.html", html, UiLintTier::All);
        let rules: Vec<&str> = all.iter().map(|f| f.rule).collect();
        assert_eq!(
            rules,
            vec![
                "canvas/no-raw-color",
                "canvas/no-raw-spacing",
                "canvas/focus-visible",
                "canvas/reduced-motion",
            ]
        );
    }

    #[test]
    fn detects_local_oxlint_and_outtrue_in_web_repos() {
        let dir = std::env::temp_dir().join(format!(
            "chat-ui-lint-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(dir.join("node_modules/.bin")).unwrap();
        fs::write(
            dir.join("package.json"),
            r#"{"devDependencies":{"oxlint":"^1.0.0","outtrue":"^0.1.0"}}"#,
        )
        .unwrap();
        fs::write(dir.join("node_modules/.bin/oxlint"), "#!/bin/sh\n").unwrap();

        let detected = detect_web_ui_linter(&dir);
        assert_eq!(detected, Some(("./node_modules/.bin/oxlint", LOCAL_OXLINT_ARGS)));

        let _ = fs::remove_dir_all(&dir);
    }
}
