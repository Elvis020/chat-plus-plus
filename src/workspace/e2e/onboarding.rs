use super::{Driver, E2E, boot};
use crate::{
    settings::{Settings, ThemePreset},
    ui_lint::{UiLintTier, lint_touched_files},
    workspace::{OpenOnboarding, onboarding::OnboardingStep},
};
use gpui::{Focusable as _, px};
use std::path::PathBuf;

fn assert_vertically_centered(d: &mut Driver<'_>, step: &str) {
    let scroll = d
        .cx
        .debug_bounds("onboarding-scroll")
        .unwrap_or_else(|| panic!("{step}: onboarding-scroll bounds missing"));
    let content = d
        .cx
        .debug_bounds("onboarding-step-content")
        .unwrap_or_else(|| panic!("{step}: onboarding-step-content bounds missing"));
    let scroll_mid = f32::from(scroll.center().y);
    let content_mid = f32::from(content.center().y);
    let delta = (scroll_mid - content_mid).abs();
    assert!(
        delta <= 16.0,
        "{step}: expected vertical centering inside onboarding-scroll (scroll_mid={scroll_mid:.1}, content_mid={content_mid:.1}, delta={delta:.1})"
    );
}

fn empty_config_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("chat-e2e-onboard-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[gpui::test]
fn fresh_install_opens_full_window_onboarding_and_persists_completion(cx: &mut gpui::TestAppContext) {
    let _one = E2E.lock().unwrap_or_else(|e| e.into_inner());
    let config = empty_config_dir("fresh");

        // 1. Fresh install (no settings.json): onboarding opens automatically on Welcome.
    {
        let mut d = boot(cx, &config);
        d.cx.simulate_resize(gpui::size(px(1200.), px(860.)));
        d.settle();

        assert!(d.read(|s| s.onboarding.open));
        assert_eq!(d.read(|s| s.onboarding.step), OnboardingStep::Welcome);
        assert_vertically_centered(&mut d, "Welcome");

        // Step forward through Welcome -> Agents -> Appearance -> Workspace.
        d.cx.simulate_keystrokes("right");
        d.settle();
        assert_eq!(d.read(|s| s.onboarding.step), OnboardingStep::Agents);
        assert_eq!(d.read(|s| s.onboarding.direction), 1);
        assert_vertically_centered(&mut d, "Agents");

        d.cx.simulate_keystrokes("right");
        d.settle();
        assert_eq!(d.read(|s| s.onboarding.step), OnboardingStep::Appearance);
        assert_vertically_centered(&mut d, "Appearance");

        // Live theme switch inside Appearance step persists and updates preset.
        d.cx.update(|window, cx| {
            d.ws.update(cx, |s, cx| {
                s.set_theme_preset(ThemePreset::TokyoNight, true, window, cx);
            });
        });
        d.settle();
        assert_eq!(d.read(|s| s.settings.theme_preset), ThemePreset::TokyoNight);

        // Navigate back then forward to confirm directional state.
        d.cx.simulate_keystrokes("left");
        d.settle();
        assert_eq!(d.read(|s| s.onboarding.step), OnboardingStep::Agents);
        assert_eq!(d.read(|s| s.onboarding.direction), -1);

        d.cx.simulate_keystrokes("right");
        d.cx.simulate_keystrokes("right");
        d.settle();
        assert_eq!(d.read(|s| s.onboarding.step), OnboardingStep::Workspace);
        assert_vertically_centered(&mut d, "Workspace");

        // Pressing Enter on the last step completes onboarding and persists settings.json.
        d.cx.simulate_keystrokes("enter");
        d.settle();
        assert!(!d.read(|s| s.onboarding.open));
        assert_eq!(d.read(|s| s.settings.onboarding_completed), Some(true));
        assert!(d.cx.update(|window, cx| {
            d.ws.read(cx).composer.read(cx).focus_handle(cx).is_focused(window)
        }));

        let saved: Settings =
            serde_json::from_slice(&std::fs::read(config.join("settings.json")).unwrap()).unwrap();
        assert_eq!(saved.onboarding_completed, Some(true));
        assert_eq!(saved.theme_preset, ThemePreset::TokyoNight);

        // Replay onboarding via the OpenOnboarding action, then Escape to dismiss.
        d.cx.dispatch_action(OpenOnboarding);
        d.settle();
        assert!(d.read(|s| s.onboarding.open));
        assert_eq!(d.read(|s| s.onboarding.step), OnboardingStep::Welcome);

        d.cx.simulate_keystrokes("escape");
        d.settle();
        assert!(!d.read(|s| s.onboarding.open));
    }

    // 2. Subsequent launch against the same config does NOT re-open onboarding.
    {
        let mut d = boot(cx, &config);
        d.settle();
        assert!(!d.read(|s| s.onboarding.open));
    }

    let _ = std::fs::remove_dir_all(&config);
}

#[gpui::test]
fn existing_install_never_auto_opens_onboarding(cx: &mut gpui::TestAppContext) {
    let _one = E2E.lock().unwrap_or_else(|e| e.into_inner());
    let config = empty_config_dir("existing");
    std::fs::write(config.join("settings.json"), "{}").unwrap();
    let mut d = boot(cx, &config);
    d.settle();
    assert!(!d.read(|s| s.onboarding.open));
    let _ = std::fs::remove_dir_all(&config);
}

#[test]
fn onboarding_ui_lint_is_clean() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let findings = lint_touched_files(
        &root,
        &[PathBuf::from("src/workspace/onboarding.rs")],
        UiLintTier::All,
    );
    assert!(
        findings.is_empty(),
        "onboarding UI lint findings:\n{}",
        findings
            .iter()
            .map(|f| f.format_diagnostic())
            .collect::<Vec<_>>()
            .join("\n")
    );
    let touched_rec = lint_touched_files(
        &root,
        &[
            PathBuf::from("src/workspace/launcher.rs"),
            PathBuf::from("src/workspace/preferences.rs"),
        ],
        UiLintTier::Recommended,
    );
    let clickable_findings: Vec<_> = touched_rec
        .into_iter()
        .filter(|f| f.rule == "gpui/clickable-affordance")
        .collect();
    assert!(
        clickable_findings.is_empty(),
        "clickable-affordance false positives in touched files:\n{}",
        clickable_findings
            .iter()
            .map(|f| f.format_diagnostic())
            .collect::<Vec<_>>()
            .join("\n")
    );
}
