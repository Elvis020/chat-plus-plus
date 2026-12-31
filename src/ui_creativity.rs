//! Machine-native UI creativity engine.
//!
//! Replaces generic "make it look nice" prompting with:
//! 1. `#UI_DNA/1` orthogonal creative genomes (layout axis, typographic contrast,
//!    surface physics, density rhythm, motion signature) plus explicit anti-slop `@BAN` rules.
//! 2. 2-role Anchor (`a1`) vs. Rebel (`a2`: Open `O+`, Antagonistic `A−`, Conscientious `C+`)
//!    prompt synthesis for `/diverge` and UI-oriented `/race` worktree races.
//! 3. Deterministic structural fingerprinting, anti-slop craft scoring (`0..=100`),
//!    and pairwise structural divergence distance (`0.0..=1.0`).

use crate::ui_lint::{UiLintFinding, UiLintTier};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// Structural layout grammar forcing non-default spatial organization.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LayoutAxis {
    EditorialSplit,
    AsymmetricBento,
    HorizontalRibbon,
    CanvasFreeform,
    CommandLedger,
    ZAxisLayered,
}

impl LayoutAxis {
    pub const ALL: [Self; 6] = [
        Self::EditorialSplit,
        Self::AsymmetricBento,
        Self::HorizontalRibbon,
        Self::CanvasFreeform,
        Self::CommandLedger,
        Self::ZAxisLayered,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            Self::EditorialSplit => "editorial_split",
            Self::AsymmetricBento => "asymmetric_bento",
            Self::HorizontalRibbon => "horizontal_ribbon",
            Self::CanvasFreeform => "canvas_freeform",
            Self::CommandLedger => "command_ledger",
            Self::ZAxisLayered => "z_axis_layered",
        }
    }
}

/// Typographic voice and hierarchy pairing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TypeContrast {
    DisplaySerifMono,
    TightGrotesqueTabular,
    SwissGridHairline,
    PosterCondensed,
    TechnicalMonoFirst,
}

impl TypeContrast {
    pub const ALL: [Self; 5] = [
        Self::DisplaySerifMono,
        Self::TightGrotesqueTabular,
        Self::SwissGridHairline,
        Self::PosterCondensed,
        Self::TechnicalMonoFirst,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            Self::DisplaySerifMono => "display_serif+mono",
            Self::TightGrotesqueTabular => "tight_grotesque+tabular",
            Self::SwissGridHairline => "swiss_grid+hairline",
            Self::PosterCondensed => "poster_condensed+meta",
            Self::TechnicalMonoFirst => "mono_first+micro_caps",
        }
    }
}

/// Surface material and elevation physics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SurfacePhysics {
    FlatHairline,
    FrostedVibrancy,
    WarmPaperGrain,
    BrutalistSolidInk,
    TintedMonochrome,
}

impl SurfacePhysics {
    pub const ALL: [Self; 5] = [
        Self::FlatHairline,
        Self::FrostedVibrancy,
        Self::WarmPaperGrain,
        Self::BrutalistSolidInk,
        Self::TintedMonochrome,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            Self::FlatHairline => "flat_1px_hairline",
            Self::FrostedVibrancy => "frosted_vibrancy_blur",
            Self::WarmPaperGrain => "warm_paper_matte",
            Self::BrutalistSolidInk => "solid_ink_offset",
            Self::TintedMonochrome => "tinted_monochrome",
        }
    }
}

/// Whitespace and information-density cadence.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DensityRhythm {
    AiryEditorial,
    HighDensityCockpit,
    ProgressiveDisclosure,
    SteppedFocus,
}

impl DensityRhythm {
    pub const ALL: [Self; 4] = [
        Self::AiryEditorial,
        Self::HighDensityCockpit,
        Self::ProgressiveDisclosure,
        Self::SteppedFocus,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            Self::AiryEditorial => "airy_editorial",
            Self::HighDensityCockpit => "high_density_cockpit",
            Self::ProgressiveDisclosure => "progressive_disclosure",
            Self::SteppedFocus => "stepped_focus",
        }
    }
}

/// Primary interaction motion vocabulary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MotionSignature {
    SnappySpring,
    CushionedDecel,
    OriginMorph,
    StaggeredReveal,
    InstantZeroNoise,
}

impl MotionSignature {
    pub const ALL: [Self; 5] = [
        Self::SnappySpring,
        Self::CushionedDecel,
        Self::OriginMorph,
        Self::StaggeredReveal,
        Self::InstantZeroNoise,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            Self::SnappySpring => "spring_snap_220ms",
            Self::CushionedDecel => "ease_cushion_280ms",
            Self::OriginMorph => "origin_morph_layout",
            Self::StaggeredReveal => "stagger_40ms_seq",
            Self::InstantZeroNoise => "instant_100ms_crisp",
        }
    }
}

/// Machine-compact creative genome emitted into divergent UI prompts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UiCreativeGenome {
    pub seed: u64,
    pub layout: LayoutAxis,
    pub typography: TypeContrast,
    pub surface: SurfacePhysics,
    pub density: DensityRhythm,
    pub motion: MotionSignature,
}

impl UiCreativeGenome {
    /// Emit a compact `#UI_DNA/1` wire specification with zero human fluff.
    pub fn to_wire_block(&self) -> String {
        format!(
            "#UI_DNA/1 seed={:08x}\n\
             @AXIS layout={} type={} surface={} density={} motion={}\n\
             @BAN centered_3card_grid,indigo_purple_gradient,uniform_card_padding,linear_ease,generic_hero_cta\n\
             @CRAFT semantic_tokens=1 reduced_motion=1 tabular_nums=1 concentric_radii=1 min_contrast=AA\n\
             @REVISIT mode=explore exclude_anchor_ids=1 role=rebel(O+,A-,C+)",
            self.seed as u32,
            self.layout.code(),
            self.typography.code(),
            self.surface.code(),
            self.density.code(),
            self.motion.code(),
        )
    }
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e3779b97f4a7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

/// Deterministically sample an orthogonal `UiCreativeGenome`, excluding any
/// baseline `LayoutAxis` or `SurfacePhysics` so Rebel candidates cannot collapse
/// back into Anchor defaults.
pub fn sample_divergent_genome(
    seed: u64,
    exclude_layout: Option<LayoutAxis>,
    exclude_surface: Option<SurfacePhysics>,
) -> UiCreativeGenome {
    let layouts: Vec<LayoutAxis> = LayoutAxis::ALL
        .into_iter()
        .filter(|l| Some(*l) != exclude_layout)
        .collect();
    let surfaces: Vec<SurfacePhysics> = SurfacePhysics::ALL
        .into_iter()
        .filter(|s| Some(*s) != exclude_surface)
        .collect();

    let s1 = splitmix64(seed);
    let s2 = splitmix64(s1);
    let s3 = splitmix64(s2);
    let s4 = splitmix64(s3);
    let s5 = splitmix64(s4);

    UiCreativeGenome {
        seed,
        layout: layouts[(s1 as usize) % layouts.len()],
        typography: TypeContrast::ALL[(s2 as usize) % TypeContrast::ALL.len()],
        surface: surfaces[(s3 as usize) % surfaces.len()],
        density: DensityRhythm::ALL[(s4 as usize) % DensityRhythm::ALL.len()],
        motion: MotionSignature::ALL[(s5 as usize) % MotionSignature::ALL.len()],
    }
}

/// Heuristic detector deciding whether a `/race` goal is UI/creative work that
/// should automatically activate Anchor-vs-Rebel divergent synthesis.
pub fn is_ui_creative_goal(goal: &str) -> bool {
    let lower = goal.to_ascii_lowercase();
    const KEYWORDS: &[&str] = &[
        "ui",
        "ux",
        "screen",
        "layout",
        "redesign",
        "restyle",
        "dashboard",
        "landing",
        "onboarding",
        "sidebar",
        "modal",
        "popover",
        "card",
        "canvas",
        "prototype",
        "theme",
        "animation",
        "motion",
        "typography",
        "hero",
        "header",
        "nav",
        "composer",
        "tab",
        "button",
        "visual",
        "creative",
    ];
    KEYWORDS.iter().any(|kw| {
        let mut start = 0;
        while let Some(rel) = lower[start..].find(kw) {
            let idx = start + rel;
            let end = idx + kw.len();
            let left_ok = idx == 0 || !lower.as_bytes()[idx - 1].is_ascii_alphanumeric();
            let right_ok = end == lower.len() || !lower.as_bytes()[end].is_ascii_alphanumeric();
            if left_ok && right_ok {
                return true;
            }
            start = idx + 1;
        }
        false
    })
}

/// Candidate A (`a1` Anchor): repo-idiomatic baseline that explicitly declares
/// its structural defaults so divergence can be measured and enforced.
pub fn build_anchor_prompt(goal: &str) -> String {
    format!(
        "#ROLE a1=anchor mode=faithful_baseline\n\
         @TASK {goal}\n\
         @REQ follow_existing_design_system=1 reuse_primitives=1 semantic_tokens=1 reduced_motion=1\n\
         @OUT declare=[layout_axis,surface_material,type_scale,motion_trigger,revisit_ids] then implement cleanly and run fast verification."
    )
}

/// Candidate B (`a2` Rebel: `O+/A−/C+`): breaks anchoring using a `#UI_DNA/1`
/// orthogonal genome and anti-slop bans while holding token & accessibility discipline.
pub fn build_rebel_prompt(goal: &str, seed: u64) -> String {
    let genome = sample_divergent_genome(
        seed,
        Some(LayoutAxis::AsymmetricBento),
        Some(SurfacePhysics::FlatHairline),
    );
    format!(
        "#ROLE a2=rebel traits=O+,A-,C+ forbid=reskin_only\n\
         {}\n\
         @TASK {goal}\n\
         @REQ break_default_layout_axis=1 preserve_repo_tokens_and_a11y=1 use_measured_motion=1 tabular_nums_for_metrics=1\n\
         @OUT ship complete, working code adhering to @AXIS and @BAN; verify before finishing.",
        genome.to_wire_block()
    )
}

/// Non-UI `/race` Strategy A: minimal surgical patch.
pub fn build_strategy_a_prompt(goal: &str) -> String {
    format!(
        "#RACE_STRAT A=minimal_surgical\n\
         @TASK {goal}\n\
         @REQ smallest_diff=1 zero_unrelated_refactors=1 reuse_existing_helpers=1 run_fast_verify=1"
    )
}

/// Non-UI `/race` Strategy B: test-first structural solution.
pub fn build_strategy_b_prompt(goal: &str) -> String {
    format!(
        "#RACE_STRAT B=test_first_structural\n\
         @TASK {goal}\n\
         @REQ write_failing_test_first=1 explicit_invariants=1 handle_edge_cases=1 run_fast_verify=1"
    )
}

/// Machine-extracted structural signature of UI files for divergence measurement.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UiStructuralFingerprint {
    pub has_grid: bool,
    pub has_split_or_flex: bool,
    pub has_backdrop_blur: bool,
    pub has_hairline_border: bool,
    pub has_shadow: bool,
    pub has_spring_or_bezier: bool,
    pub has_tabular_nums: bool,
    pub has_reduced_motion: bool,
    pub has_display_scale: bool,
    pub has_semantic_tokens: bool,
    pub has_gradient: bool,
    pub has_mono_pairing: bool,
}

impl UiStructuralFingerprint {
    fn bits(&self) -> [bool; 12] {
        [
            self.has_grid,
            self.has_split_or_flex,
            self.has_backdrop_blur,
            self.has_hairline_border,
            self.has_shadow,
            self.has_spring_or_bezier,
            self.has_tabular_nums,
            self.has_reduced_motion,
            self.has_display_scale,
            self.has_semantic_tokens,
            self.has_gradient,
            self.has_mono_pairing,
        ]
    }
}

/// Compute normalized Hamming structural divergence distance in `[0.0, 1.0]`
/// between two UI fingerprints (`0.0` = identical anatomy, `1.0` = completely disjoint).
pub fn structural_divergence_distance(
    a: &UiStructuralFingerprint,
    b: &UiStructuralFingerprint,
) -> f64 {
    let ba = a.bits();
    let bb = b.bits();
    let diff = ba.iter().zip(bb.iter()).filter(|(x, y)| x != y).count();
    diff as f64 / ba.len() as f64
}

/// Concrete anti-slop defect discovered in a UI source file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiCraftDefect {
    pub file: String,
    pub line: usize,
    pub rule: &'static str,
    pub message: String,
    pub fix_hint: &'static str,
    pub penalty: u8,
}

/// Aggregated craft report for a set of touched UI files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UiCraftReport {
    pub files_scanned: usize,
    pub craft_score: u8,
    pub fingerprint: UiStructuralFingerprint,
    pub defects: Vec<UiCraftDefect>,
}

fn is_scannable_ui_file(rel: &str) -> bool {
    if rel.contains("/e2e/") || rel.ends_with("/e2e.rs") {
        return false;
    }
    let lower = rel.to_ascii_lowercase();
    (lower.starts_with("src/workspace/") && lower.ends_with(".rs"))
        || lower.ends_with(".html")
        || lower.ends_with(".css")
        || lower.ends_with(".tsx")
        || lower.ends_with(".jsx")
}

/// Analyze UI source text for structural traits and anti-slop defects.
pub fn analyze_ui_source(rel: &str, source: &str) -> (UiStructuralFingerprint, Vec<UiCraftDefect>) {
    let lower = source.to_ascii_lowercase();
    let mut fp = UiStructuralFingerprint::default();
    let mut defects = Vec::new();

    fp.has_grid = lower.contains("display: grid")
        || lower.contains("display:grid")
        || lower.contains("grid-template")
        || lower.contains("grid-cols-");
    fp.has_split_or_flex = lower.contains("display: flex")
        || lower.contains("display:flex")
        || lower.contains(".flex(")
        || lower.contains("h_flex")
        || lower.contains("v_flex")
        || lower.contains("row()")
        || lower.contains("col()");
    fp.has_backdrop_blur = lower.contains("backdrop-filter")
        || lower.contains("vibrancy")
        || lower.contains("frosted")
        || lower.contains("gaussian_blur");
    fp.has_hairline_border = lower.contains("border_1")
        || lower.contains("border-width: 1px")
        || lower.contains("1px solid");
    fp.has_shadow = lower.contains("box-shadow") || lower.contains("shadow_");
    fp.has_spring_or_bezier = lower.contains("cubic-bezier")
        || lower.contains("ease_cushion")
        || lower.contains("spring")
        || lower.contains("stagger_in")
        || lower.contains("cascade_text");
    fp.has_tabular_nums = lower.contains("tabular-nums") || lower.contains("tabular_nums");
    fp.has_reduced_motion =
        lower.contains("prefers-reduced-motion") || lower.contains("reduced_motion");
    fp.has_display_scale = lower.contains("clamp(")
        || lower.contains("font-size: 3")
        || lower.contains("font-size: 4")
        || lower.contains("text_size(px(2")
        || lower.contains("text_size(px(3");
    fp.has_semantic_tokens = lower.contains("var(--")
        || lower.contains("colors.")
        || lower.contains("theme::");
    fp.has_gradient = lower.contains("linear-gradient")
        || lower.contains("radial-gradient")
        || lower.contains("bg-gradient-");
    fp.has_mono_pairing = lower.contains("font-mono")
        || lower.contains("monospace")
        || lower.contains("ui-monospace")
        || lower.contains("mono_font");

    let mut card_mentions = 0usize;
    let mut numeric_metric_present = false;
    let mut linear_transition_line: Option<usize> = None;

    for (idx, line) in source.lines().enumerate() {
        let line_no = idx + 1;
        let ll = line.to_ascii_lowercase();

        if ll.contains("linear-gradient")
            && (ll.contains("#6366f1")
                || ll.contains("#7c3aed")
                || ll.contains("#8b5cf6")
                || ll.contains("#4f46e5")
                || ll.contains("purple")
                || ll.contains("indigo"))
        {
            defects.push(UiCraftDefect {
                file: rel.to_string(),
                line: line_no,
                rule: "slop/generic-gradient",
                message: "generic indigo/purple gradient detected".to_string(),
                fix_hint: "use project semantic surface/accent tokens instead",
                penalty: 18,
            });
        }

        if (ll.contains("transition:") || ll.contains("animation:"))
            && (ll.contains(" linear") || ll.ends_with("linear;"))
            && !ll.contains("spin")
            && !ll.contains("marquee")
            && !ll.contains("progress")
            && linear_transition_line.is_none()
        {
            linear_transition_line = Some(line_no);
        }

        if ll.contains("class=\"card") || ll.contains("class='card") || ll.contains(".card ") {
            card_mentions += 1;
        }
        if ll.contains("kpi")
            || ll.contains("metric")
            || ll.contains("counter")
            || ll.contains("price")
            || ll.contains("stat-value")
        {
            numeric_metric_present = true;
        }
    }

    if let Some(line_no) = linear_transition_line {
        defects.push(UiCraftDefect {
            file: rel.to_string(),
            line: line_no,
            rule: "slop/uncalibrated-motion",
            message: "linear transition on non-continuous UI motion".to_string(),
            fix_hint: "use calibrated ease-out/cubic-bezier or spring physics",
            penalty: 10,
        });
    }

    if numeric_metric_present && !fp.has_tabular_nums {
        defects.push(UiCraftDefect {
            file: rel.to_string(),
            line: 1,
            rule: "slop/missing-tabular-nums",
            message: "numeric metric/KPI UI missing tabular-nums alignment".to_string(),
            fix_hint: "add font-variant-numeric: tabular-nums",
            penalty: 8,
        });
    }

    if card_mentions >= 6 && !fp.has_display_scale && !fp.has_hairline_border {
        defects.push(UiCraftDefect {
            file: rel.to_string(),
            line: 1,
            rule: "slop/card-soup",
            message: "repeated uniform card containers without display hierarchy".to_string(),
            fix_hint: "vary spatial scale, use hairline dividers, or asymmetric bento grouping",
            penalty: 14,
        });
    }

    (fp, defects)
}

fn merge_fp(dst: &mut UiStructuralFingerprint, src: &UiStructuralFingerprint) {
    dst.has_grid |= src.has_grid;
    dst.has_split_or_flex |= src.has_split_or_flex;
    dst.has_backdrop_blur |= src.has_backdrop_blur;
    dst.has_hairline_border |= src.has_hairline_border;
    dst.has_shadow |= src.has_shadow;
    dst.has_spring_or_bezier |= src.has_spring_or_bezier;
    dst.has_tabular_nums |= src.has_tabular_nums;
    dst.has_reduced_motion |= src.has_reduced_motion;
    dst.has_display_scale |= src.has_display_scale;
    dst.has_semantic_tokens |= src.has_semantic_tokens;
    dst.has_gradient |= src.has_gradient;
    dst.has_mono_pairing |= src.has_mono_pairing;
}

/// Analyze all touched UI files under `root` and compute an anti-slop `craft_score` (`0..=100`).
pub fn analyze_ui_craft(root: &Path, touched_files: &[PathBuf]) -> UiCraftReport {
    let mut report = UiCraftReport::default();
    let mut penalty_sum = 0i32;
    let mut bonus_sum = 0i32;

    for path in touched_files {
        let rel = path
            .strip_prefix(root)
            .unwrap_or(path.as_path())
            .to_string_lossy()
            .replace('\\', "/");
        if !is_scannable_ui_file(&rel) {
            continue;
        }
        let abs = if path.is_absolute() {
            path.clone()
        } else {
            root.join(path)
        };
        let Ok(source) = fs::read_to_string(&abs) else {
            continue;
        };
        report.files_scanned += 1;
        let (fp, defects) = analyze_ui_source(&rel, &source);
        merge_fp(&mut report.fingerprint, &fp);
        for d in defects {
            penalty_sum += d.penalty as i32;
            report.defects.push(d);
        }
    }

    if report.files_scanned == 0 {
        report.craft_score = 0;
        return report;
    }

    if report.fingerprint.has_semantic_tokens {
        bonus_sum += 8;
    }
    if report.fingerprint.has_spring_or_bezier {
        bonus_sum += 8;
    }
    if report.fingerprint.has_reduced_motion {
        bonus_sum += 6;
    }
    if report.fingerprint.has_tabular_nums {
        bonus_sum += 6;
    }
    if report.fingerprint.has_display_scale {
        bonus_sum += 6;
    }
    if report.fingerprint.has_mono_pairing {
        bonus_sum += 4;
    }
    if report.fingerprint.has_backdrop_blur || report.fingerprint.has_hairline_border {
        bonus_sum += 4;
    }

    let raw = 65 + bonus_sum - penalty_sum;
    report.craft_score = raw.clamp(0, 100) as u8;
    report
}

/// Convert anti-slop defects into `UiLintFinding` entries for `UiLintTier::All`.
pub fn lint_anti_slop(root: &Path, touched_files: &[PathBuf]) -> Vec<UiLintFinding> {
    let report = analyze_ui_craft(root, touched_files);
    report
        .defects
        .into_iter()
        .map(|d| UiLintFinding {
            file: d.file,
            line: d.line,
            rule: d.rule,
            tier: UiLintTier::All,
            message: d.message,
            fix_hint: d.fix_hint,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_divergent_genome_excludes_baseline_axes_and_emits_wire_block() {
        for seed in 0..32 {
            let g = sample_divergent_genome(
                seed,
                Some(LayoutAxis::AsymmetricBento),
                Some(SurfacePhysics::FlatHairline),
            );
            assert_ne!(g.layout, LayoutAxis::AsymmetricBento);
            assert_ne!(g.surface, SurfacePhysics::FlatHairline);
            let wire = g.to_wire_block();
            assert!(wire.starts_with("#UI_DNA/1 seed="));
            assert!(wire.contains("@AXIS "));
            assert!(wire.contains("@BAN "));
            assert!(wire.contains("@REVISIT "));
        }
    }

    #[test]
    fn detects_ui_creative_goals_with_word_boundaries() {
        assert!(is_ui_creative_goal("Redesign the onboarding screen"));
        assert!(is_ui_creative_goal("Add a new sidebar tab layout"));
        assert!(is_ui_creative_goal("Build prototype dashboard"));
        assert!(!is_ui_creative_goal("Fix sqlite migration deadlock"));
        assert!(!is_ui_creative_goal("Optimize cargo build cache"));
    }

    #[test]
    fn anti_slop_scoring_and_divergence_distance_separate_generic_from_crafted() {
        let generic = "\
            <style>\
            .hero { background: linear-gradient(135deg, #6366f1, #8b5cf6); transition: all 200ms linear; }\
            .kpi { font-size: 24px; }\
            .card .card .card .card .card .card { padding: 16px; }\
            </style>";
        let crafted = "\
            <style>\
            .shell { display: grid; color: var(--fg); backdrop-filter: blur(16px); border: 1px solid var(--border); }\
            .title { font-size: clamp(24px, 4vw, 48px); font-family: ui-monospace, monospace; }\
            .kpi { font-variant-numeric: tabular-nums; transition: transform 240ms cubic-bezier(0.22, 1, 0.36, 1); }\
            @media (prefers-reduced-motion: reduce) { .kpi { transition: none; } }\
            </style>";

        let (fp_gen, def_gen) = analyze_ui_source("screens/a.html", generic);
        let (fp_crf, def_crf) = analyze_ui_source("screens/b.html", crafted);

        assert!(def_gen.iter().any(|d| d.rule == "slop/generic-gradient"));
        assert!(def_gen.iter().any(|d| d.rule == "slop/uncalibrated-motion"));
        assert!(def_gen.iter().any(|d| d.rule == "slop/missing-tabular-nums"));
        assert!(def_crf.is_empty(), "expected zero defects, got {def_crf:?}");

        let dist = structural_divergence_distance(&fp_gen, &fp_crf);
        assert!(dist > 0.5, "expected high structural divergence, got {dist}");

        let dir = std::env::temp_dir().join(format!("chat-ui-creativity-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let p_gen = dir.join("gen.html");
        let p_crf = dir.join("crf.html");
        fs::write(&p_gen, generic).unwrap();
        fs::write(&p_crf, crafted).unwrap();

        let r_gen = analyze_ui_craft(&dir, &[p_gen]);
        let r_crf = analyze_ui_craft(&dir, &[p_crf]);
        assert!(
            r_crf.craft_score > r_gen.craft_score + 40,
            "crafted ({}) should clearly outscore generic ({})",
            r_crf.craft_score,
            r_gen.craft_score
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn anchor_and_rebel_prompts_are_orthogonal() {
        let a = build_anchor_prompt("Design telemetry cockpit");
        let b = build_rebel_prompt("Design telemetry cockpit", 42);
        assert!(a.contains("#ROLE a1=anchor"));
        assert!(b.contains("#ROLE a2=rebel"));
        assert!(b.contains("#UI_DNA/1"));
        assert!(b.contains("@BAN "));
    }
}
