//! Full-window first-run welcome stage for fresh installs, replayable anytime
//! from the Chat menu or ⌘K launcher.
//!
//! Synthesizes editorial single-column pacing (Revisit `2109601862081261980`,
//! `2128804289061806420`) with measured cascading step transitions
//! (Revisit `2127497472540868790#beat-4`: 350ms stagger + slide-in) while
//! staying 100% bound to Chat++'s semantic `Palette` tokens and reduced-motion
//! preferences.
use super::ui::*;
use super::*;
use crate::{
    agent::AuthStatus,
    icons::Glyph,
    motion::{self, Surface},
    settings::{AppearanceMode, LightThemePreset, ThemePreset},
};
use gpui_component::{
    IconName, Sizable, TitleBar,
    button::{Button, ButtonVariants},
    kbd::Kbd,
    switch::Switch,
    tooltip::Tooltip,
};

/// Maximum content column width on the welcome stage.
const STAGE_WIDTH: f32 = 640.;
/// Duration of the upward dissolve when entering the workspace.
const EXIT_DURATION: Duration = Duration::from_millis(260);
/// Base duration for staggered element entrances on each step (matches Revisit beat-4).
const STEP_STAGGER_DURATION: Duration = Duration::from_millis(340);
/// Incremental delay between cascaded slots on a step.
const STEP_STAGGER_GAP_MS: u64 = 48;

const CURATED_DARK_THEMES: [ThemePreset; 6] = [
    ThemePreset::DraculaSoft,
    ThemePreset::OpenCode,
    ThemePreset::TokyoNight,
    ThemePreset::CatppuccinMocha,
    ThemePreset::Cosmos,
    ThemePreset::Aurora,
];

const CURATED_LIGHT_THEMES: [LightThemePreset; 6] = [
    LightThemePreset::CrispLight,
    LightThemePreset::Paper,
    LightThemePreset::CatppuccinLatte,
    LightThemePreset::MorningMist,
    LightThemePreset::Matcha,
    LightThemePreset::Alabaster,
];

/// Ordered steps of the full-window welcome flow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OnboardingStep {
    #[default]
    Welcome,
    Agents,
    Appearance,
    Workspace,
}

impl OnboardingStep {
    pub const ALL: [Self; 4] = [
        Self::Welcome,
        Self::Agents,
        Self::Appearance,
        Self::Workspace,
    ];

    pub const fn index(self) -> usize {
        match self {
            Self::Welcome => 0,
            Self::Agents => 1,
            Self::Appearance => 2,
            Self::Workspace => 3,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Welcome => "Welcome",
            Self::Agents => "Agents",
            Self::Appearance => "Appearance",
            Self::Workspace => "Workspace",
        }
    }

    pub const fn next(self) -> Option<Self> {
        match self {
            Self::Welcome => Some(Self::Agents),
            Self::Agents => Some(Self::Appearance),
            Self::Appearance => Some(Self::Workspace),
            Self::Workspace => None,
        }
    }

    pub const fn prev(self) -> Option<Self> {
        match self {
            Self::Welcome => None,
            Self::Agents => Some(Self::Welcome),
            Self::Appearance => Some(Self::Agents),
            Self::Workspace => Some(Self::Appearance),
        }
    }
}

/// Live UI state for the full-window welcome stage.
pub(super) struct OnboardingState {
    pub open: bool,
    pub exiting: bool,
    pub exit_started: Option<Instant>,
    pub exit_generation: u64,
    /// When true, closing a LoginTerminal tab smoothly resumes onboarding at Step 2.
    pub resume_after_login: bool,
    pub step: OnboardingStep,
    /// `1` when moving forward, `-1` when moving back, `0` on initial mount.
    pub direction: i8,
    pub step_started: Instant,
    pub transition_nonce: u64,
    pub focus: FocusHandle,
    pub scroll: ScrollHandle,
}

impl OnboardingState {
    pub fn new(open: bool, cx: &mut Context<Workspace>) -> Self {
        Self {
            open,
            exiting: false,
            exit_started: None,
            exit_generation: 0,
            resume_after_login: false,
            step: OnboardingStep::Welcome,
            direction: 0,
            step_started: Instant::now(),
            transition_nonce: 0,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        }
    }

    pub fn is_visible(&self) -> bool {
        self.open || self.exiting
    }
}

/// Wrap one element in a directional, cushion-eased stagger tied to the active
/// step transition so interactions within the same step never replay motion.
fn step_stagger(
    step: OnboardingStep,
    nonce: u64,
    slot: usize,
    direction: i8,
    started: Instant,
    child: impl IntoElement + 'static,
) -> motion::StaggerIn<impl IntoElement + 'static> {
    let delay = Duration::from_millis((slot as u64).saturating_mul(STEP_STAGGER_GAP_MS).min(240));
    let offset = if direction == 0 {
        point(px(0.), px(14.))
    } else {
        point(px(direction as f32 * 18.), px(10.))
    };
    let id = SharedString::from(format!("onboard-s{}-n{}-k{}", step.index(), nonce, slot));
    motion::stagger_in(id, delay, STEP_STAGGER_DURATION, offset, child).started_at(started)
}

impl Workspace {
    /// Open (or replay) the full-window welcome guide from the menu or ⌘K launcher.
    pub(super) fn open_onboarding(
        &mut self,
        _: &OpenOnboarding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_onboarding_at(OnboardingStep::Welcome, window, cx);
    }

    pub(super) fn show_onboarding_at(
        &mut self,
        step: OnboardingStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.popup = None;
        self.launcher.open = false;
        self.prefs_open = false;
        self.prefs_exiting = false;
        self.onboarding.open = true;
        self.onboarding.exiting = false;
        self.onboarding.exit_started = None;
        self.onboarding.exit_generation = self.onboarding.exit_generation.wrapping_add(1);
        self.onboarding.resume_after_login = false;
        self.onboarding.step = step;
        self.onboarding.direction = 0;
        self.onboarding.step_started = Instant::now();
        self.onboarding.transition_nonce = self.onboarding.transition_nonce.wrapping_add(1);
        self.onboarding.scroll.set_offset(point(px(0.), px(0.)));
        self.refresh_agent_auth();
        self.onboarding.focus.focus(window);
        cx.notify();
    }

    /// Jump to `target` with smooth directional step choreography.
    pub(super) fn set_onboarding_step(
        &mut self,
        target: OnboardingStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.onboarding.step == target {
            return;
        }
        self.onboarding.direction = if target.index() > self.onboarding.step.index() {
            1
        } else {
            -1
        };
        self.onboarding.step = target;
        self.onboarding.step_started = Instant::now();
        self.onboarding.transition_nonce = self.onboarding.transition_nonce.wrapping_add(1);
        self.onboarding.scroll.set_offset(point(px(0.), px(0.)));
        if target == OnboardingStep::Agents {
            self.refresh_agent_auth();
        }
        self.onboarding.focus.focus(window);
        cx.notify();
    }

    pub(super) fn onboarding_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.onboarding.step.next() {
            Some(next) => self.set_onboarding_step(next, window, cx),
            None => self.finish_onboarding(window, cx),
        }
    }

    pub(super) fn onboarding_prev(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(prev) = self.onboarding.step.prev() {
            self.set_onboarding_step(prev, window, cx);
        }
    }

    /// Mark onboarding completed, persist settings, dissolve out, and focus the composer.
    pub(super) fn finish_onboarding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.onboarding.resume_after_login = false;
        self.settings.onboarding_completed = Some(true);
        let _ = self.settings.save();
        self.dismiss_onboarding_overlay(window, cx);
    }

    /// Temporarily dismiss onboarding so a LoginTerminal tab is visible, remembering
    /// to resume at Step 2 once the user closes that login tab.
    fn start_onboarding_agent_login(
        &mut self,
        agent: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.onboarding.resume_after_login = true;
        self.onboarding.open = false;
        self.onboarding.exiting = false;
        self.onboarding.exit_started = None;
        self.onboarding.exit_generation = self.onboarding.exit_generation.wrapping_add(1);
        self.open_agent_login(agent, cx);
        self.focus.focus(window);
        cx.notify();
    }

    /// Re-open onboarding at the Agents step after a login terminal launched from setup closes.
    pub(super) fn maybe_resume_onboarding_after_login(&mut self, cx: &mut Context<Self>) {
        if !self.onboarding.resume_after_login {
            return;
        }
        self.onboarding.resume_after_login = false;
        self.onboarding.open = true;
        self.onboarding.exiting = false;
        self.onboarding.exit_started = None;
        self.onboarding.step = OnboardingStep::Agents;
        self.onboarding.direction = 0;
        self.onboarding.step_started = Instant::now();
        self.onboarding.transition_nonce = self.onboarding.transition_nonce.wrapping_add(1);
        self.refresh_agent_auth();
        // If the user just signed into an agent and the current default is still signed out,
        // promote the newly authenticated agent automatically.
        if self.agent_auth(self.settings.agent) == AuthStatus::SignedOut
            && let Some(signed_in) = (0..self.settings.agents.len())
                .find(|&i| self.agent_auth(i) == AuthStatus::SignedIn)
        {
            self.set_agent(signed_in, cx);
        }
        cx.notify();
    }

    fn dismiss_onboarding_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.onboarding.open = false;
        self.onboarding.exit_generation = self.onboarding.exit_generation.wrapping_add(1);
        if motion::reduced() {
            self.onboarding.exiting = false;
            self.onboarding.exit_started = None;
        } else {
            self.onboarding.exiting = true;
            self.onboarding.exit_started = Some(Instant::now());
            let generation = self.onboarding.exit_generation;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(EXIT_DURATION).await;
                let _ = this.update(cx, |s, cx| {
                    if !s.onboarding.open && s.onboarding.exit_generation == generation {
                        s.onboarding.exiting = false;
                        s.onboarding.exit_started = None;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        self.composer.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    /// Pick a sensible initial default agent on a fresh install when another CLI is already signed in.
    pub(super) fn pick_initial_signed_in_agent(&mut self, cx: &mut Context<Self>) {
        if self.agent_auth(self.settings.agent) != AuthStatus::SignedOut {
            return;
        }
        if let Some(ready) = (0..self.settings.agents.len())
            .find(|&i| self.agent_auth(i) == AuthStatus::SignedIn)
        {
            self.settings.agent = ready;
            if let Some(thread) = self.current_thread_mut()
                && thread.blocks.is_empty()
            {
                thread.agent = ready;
            }
            cx.notify();
        }
    }

    fn onboarding_welcome_step(&self, colors: Palette, _cx: &mut Context<Self>) -> Div {
        let step = OnboardingStep::Welcome;
        let nonce = self.onboarding.transition_nonce;
        let dir = self.onboarding.direction;
        let started = self.onboarding.step_started;

        let highlights = [
            (Glyph::Brain, "Multi-Agent Handoff", "Switch providers mid-thread"),
            (Glyph::FileDiff, "Live Git & Context", "Diffs, LSP & token budget"),
            (Glyph::ShieldCheck, "Local & Private", "Uses your existing CLI sign-in"),
        ];

        let mut pills = row().w_full().gap(px(10.)).justify_center().flex_wrap();
        for (i, (glyph, title, detail)) in highlights.into_iter().enumerate() {
            let card = row()
                .flex_1()
                .min_w(px(184.))
                .px(px(12.))
                .py(px(10.))
                .gap(px(10.))
                .rounded(px(colors.corner(10.)))
                .bg(rgb(colors.panel))
                .border_1()
                .border_color(rgb(colors.row_border))
                .child(
                    row()
                        .size(px(28.))
                        .flex_shrink_0()
                        .justify_center()
                        .rounded(px(colors.corner(7.)))
                        .bg(rgb(colors.blue_tint))
                        .child(icon(glyph).size(px(14.)).text_color(rgb(colors.blue))),
                )
                .child(
                    col()
                        .min_w_0()
                        .gap(px(1.))
                        .child(
                            div()
                                .text_size(px(crate::theme::scaled_ui(12.5)))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(colors.text))
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(crate::theme::scaled_ui(11.)))
                                .text_color(rgb(colors.muted))
                                .child(detail),
                        ),
                );
            pills = pills.child(step_stagger(step, nonce, 3 + i, dir, started, card));
        }

        col()
            .w_full()
            .items_center()
            .gap(px(18.))
            .child(step_stagger(
                step,
                nonce,
                0,
                dir,
                started,
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(super::retro_mac::RetroMac::new(colors, "chat++")),
            ))
            .child(step_stagger(
                step,
                nonce,
                1,
                dir,
                started,
                col()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(crate::theme::scaled_ui(28.)))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(colors.text))
                            .child("Welcome to Chat++"),
                    )
                    .child(
                        div()
                            .max_w(px(470.))
                            .text_center()
                            .text_size(px(crate::theme::scaled_ui(14.)))
                            .line_height(relative(1.5))
                            .text_color(rgb(colors.muted))
                            .child(
                                "A native macOS workspace for Claude Code, Codex, Antigravity (Gemini), and Grok — paired with live context intelligence, Git, and terminal.",
                            ),
                    ),
            ))
            .child(div().w_full().pt(px(8.)).child(pills))
    }

    fn onboarding_agents_step(&self, colors: Palette, cx: &mut Context<Self>) -> Div {
        let step = OnboardingStep::Agents;
        let nonce = self.onboarding.transition_nonce;
        let dir = self.onboarding.direction;
        let started = self.onboarding.step_started;

        let signed_in_count = (0..self.settings.agents.len())
            .filter(|&i| self.agent_auth(i) == AuthStatus::SignedIn)
            .count();

        let status_summary = if signed_in_count > 0 {
            let noun = if signed_in_count == 1 { "agent" } else { "agents" };
            (
                format!("{signed_in_count} {noun} ready"),
                colors.green,
                colors.green_tint,
            )
        } else {
            (
                "Sign in to a CLI to start chatting".to_string(),
                colors.amber,
                colors.amber_tint,
            )
        };

        let mut list = col()
            .w_full()
            .rounded(px(colors.corner(12.)))
            .bg(rgb(colors.panel))
            .border_1()
            .border_color(rgb(colors.border))
            .overflow_hidden();

        let total = self.settings.agents.len();
        for (i, spec) in self.settings.agents.iter().enumerate() {
            let is_last = i + 1 == total;
            let is_default = self.settings.agent == i;
            let auth = self.agent_auth(i);
            let sign_in_cmd = spec.sign_in();
            let copy_id: ElementId = ("onboard-copy-login", i).into();
            let copied = super::md::recently_copied(&copy_id);

            let agent_row = row()
                .id(("onboard-agent-row", i))
                .debug_selector(move || format!("onboard-agent-row-{i}"))
                .w_full()
                .px(px(16.))
                .py(px(13.))
                .gap(px(12.))
                .when(!is_last, |s| {
                    s.border_b_1().border_color(rgb(colors.row_border))
                })
                .when(auth != AuthStatus::SignedOut, |s| {
                    s.cursor_pointer()
                        .hover(|h| h.bg(rgb(colors.hover)))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.set_agent(i, cx);
                        }))
                })
                .child(
                    row()
                        .size(px(36.))
                        .flex_shrink_0()
                        .justify_center()
                        .rounded(px(colors.corner(9.)))
                        .bg(rgb(colors.background))
                        .border_1()
                        .border_color(rgb(if is_default {
                            colors.blue
                        } else {
                            colors.row_border
                        }))
                        .child(
                            icon(super::chrome::agent_glyph(Some(spec)))
                                .size(px(17.))
                                .text_color(rgb(if is_default {
                                    colors.blue
                                } else {
                                    colors.muted
                                })),
                        ),
                )
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(3.))
                        .child(
                            row()
                                .min_w_0()
                                .gap(px(7.))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(crate::theme::scaled_ui(13.5)))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(colors.text))
                                        .child(spec.name.clone()),
                                )
                                .when(is_default, |s| {
                                    s.child(
                                        row()
                                            .h(px(19.))
                                            .px(px(7.))
                                            .rounded_full()
                                            .bg(rgb(colors.blue_tint))
                                            .text_size(px(crate::theme::scaled_ui(11.)))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(colors.blue))
                                            .child("Default"),
                                    )
                                }),
                        )
                        .child(
                            row()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .size(px(6.))
                                        .rounded_full()
                                        .bg(rgb(match auth {
                                            AuthStatus::SignedIn => colors.green,
                                            AuthStatus::SignedOut => colors.quiet,
                                            AuthStatus::Unknown => colors.blue,
                                        })),
                                )
                                .child(
                                    div()
                                        .text_size(px(crate::theme::scaled_ui(12.)))
                                        .text_color(rgb(match auth {
                                            AuthStatus::SignedIn => colors.green,
                                            AuthStatus::SignedOut => colors.muted,
                                            AuthStatus::Unknown => colors.muted,
                                        }))
                                        .child(match auth {
                                            AuthStatus::SignedIn => "Signed in locally",
                                            AuthStatus::SignedOut => "Not signed in",
                                            AuthStatus::Unknown => "Custom ACP adapter",
                                        }),
                                ),
                        ),
                )
                .child(
                    row()
                        .flex_shrink_0()
                        .gap(px(6.))
                        .when(auth == AuthStatus::SignedIn && !is_default, |s| {
                            s.child(
                                row()
                                    .id(("onboard-use-agent", i))
                                    .h(px(28.))
                                    .px(px(11.))
                                    .rounded(px(colors.corner(7.)))
                                    .border_1()
                                    .border_color(rgb(colors.border))
                                    .cursor_pointer()
                                    .tab_index(0)
                                    .text_size(px(crate::theme::scaled_ui(12.)))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(colors.text))
                                    .hover(|h| h.bg(rgb(colors.hover)))
                                    .focus(|f| f.border_color(rgb(colors.blue)))
                                    .child("Set default")
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        cx.stop_propagation();
                                        s.set_agent(i, cx);
                                    })),
                            )
                        })
                        .when(auth == AuthStatus::SignedIn && is_default, |s| {
                            s.child(
                                row()
                                    .h(px(28.))
                                    .px(px(10.))
                                    .gap(px(5.))
                                    .rounded(px(colors.corner(7.)))
                                    .bg(rgb(colors.green_tint))
                                    .text_size(px(crate::theme::scaled_ui(12.)))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(colors.green))
                                    .child(icon(IconName::Check).size(px(12.)))
                                    .child("Selected"),
                            )
                        })
                        .when_some(
                            (auth == AuthStatus::SignedOut).then_some(sign_in_cmd).flatten(),
                            |s, login_cmd| {
                                let copy_tip = if copied {
                                    "Copied login command".to_string()
                                } else {
                                    format!("Copy login command: {login_cmd}")
                                };
                                s.child(
                                    row()
                                        .id(("onboard-sign-in", i))
                                        .h(px(28.))
                                        .px(px(11.))
                                        .gap(px(6.))
                                        .rounded(px(colors.corner(7.)))
                                        .bg(rgb(colors.background))
                                        .border_1()
                                        .border_color(rgb(colors.border))
                                        .cursor_pointer()
                                        .tab_index(0)
                                        .text_size(px(crate::theme::scaled_ui(12.)))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(colors.text))
                                        .hover(|h| {
                                            h.bg(rgb(colors.blue_tint))
                                                .border_color(rgb(colors.blue))
                                                .text_color(rgb(colors.blue))
                                        })
                                        .focus(|f| f.border_color(rgb(colors.blue)))
                                        .child(icon(Glyph::Terminal).size(px(12.)))
                                        .child("Sign in")
                                        .on_click(cx.listener(move |s, _, window, cx| {
                                            cx.stop_propagation();
                                            s.start_onboarding_agent_login(i, window, cx);
                                        })),
                                )
                                .child(
                                    row()
                                        .id(copy_id.clone())
                                        .size(px(28.))
                                        .justify_center()
                                        .rounded(px(colors.corner(7.)))
                                        .border_1()
                                        .border_color(rgb(colors.border))
                                        .cursor_pointer()
                                        .tab_index(0)
                                        .text_color(rgb(if copied {
                                            colors.green
                                        } else {
                                            colors.muted
                                        }))
                                        .hover(|h| {
                                            h.bg(rgb(colors.hover)).text_color(rgb(colors.text))
                                        })
                                        .focus(|f| f.border_color(rgb(colors.blue)))
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(copy_tip.clone()).build(w, cx)
                                        })
                                        .child(
                                            icon(if copied {
                                                IconName::Check
                                            } else {
                                                IconName::Copy
                                            })
                                            .size(px(12.5)),
                                        )
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            cx.stop_propagation();
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                login_cmd.clone(),
                                            ));
                                            super::md::mark_copied(copy_id.clone(), cx);
                                        })),
                                )
                            },
                        ),
                );

            list = list.child(step_stagger(step, nonce, 2 + i, dir, started, agent_row));
        }

        col()
            .w_full()
            .gap(px(18.))
            .child(step_stagger(
                step,
                nonce,
                0,
                dir,
                started,
                col()
                    .gap(px(8.))
                    .child(
                        row()
                            .w_full()
                            .justify_between()
                            .child(
                                row()
                                    .h(px(24.))
                                    .px(px(10.))
                                    .gap(px(6.))
                                    .rounded_full()
                                    .bg(rgb(status_summary.2))
                                    .text_size(px(crate::theme::scaled_ui(11.5)))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(status_summary.1))
                                    .child(status_summary.0),
                            )
                            .child(
                                row()
                                    .id("onboard-refresh-auth")
                                    .h(px(26.))
                                    .px(px(9.))
                                    .gap(px(5.))
                                    .rounded(px(colors.corner(6.)))
                                    .border_1()
                                    .border_color(rgb(colors.border))
                                    .cursor_pointer()
                                    .tab_index(0)
                                    .text_size(px(crate::theme::scaled_ui(12.)))
                                    .text_color(rgb(colors.muted))
                                    .hover(|h| {
                                        h.bg(rgb(colors.hover)).text_color(rgb(colors.text))
                                    })
                                    .focus(|f| f.border_color(rgb(colors.blue)))
                                    .tooltip(|w, cx| {
                                        Tooltip::new("Re-scan local CLI credentials").build(w, cx)
                                    })
                                    .child(icon(Glyph::RotateCcw).size(px(12.)))
                                    .child("Refresh")
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.refresh_agent_auth();
                                        s.pick_initial_signed_in_agent(cx);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .pt(px(4.))
                            .text_size(px(crate::theme::scaled_ui(24.)))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(colors.text))
                            .child("Connect your coding agents"),
                    )
                    .child(
                        div()
                            .text_size(px(crate::theme::scaled_ui(13.5)))
                            .line_height(relative(1.5))
                            .text_color(rgb(colors.muted))
                            .child(
                                "Chat++ never stores API keys. It connects over ACP using whatever sign-in your local CLIs already hold.",
                            ),
                    ),
            ))
            .child(step_stagger(step, nonce, 1, dir, started, list))
            .child(step_stagger(
                step,
                nonce,
                3 + total,
                dir,
                started,
                div()
                    .text_size(px(crate::theme::scaled_ui(12.)))
                    .text_color(rgb(colors.quiet))
                    .child("You can add custom ACP adapters or switch providers anytime in Settings (⌘,)."),
            ))
    }

    fn onboarding_appearance_step(&self, colors: Palette, cx: &mut Context<Self>) -> Div {
        let step = OnboardingStep::Appearance;
        let nonce = self.onboarding.transition_nonce;
        let dir = self.onboarding.direction;
        let started = self.onboarding.step_started;

        let current_mode = self.settings.appearance_mode;
        let mut mode_track = row()
            .id("onboard-appearance-mode")
            .p(px(3.))
            .gap(px(3.))
            .rounded_full()
            .bg(rgb(colors.chrome))
            .border_1()
            .border_color(rgb(colors.border));

        for mode in AppearanceMode::ALL {
            let active = current_mode == mode;
            let glyph: gpui_component::Icon = match mode {
                AppearanceMode::System => Glyph::Monitor.into(),
                AppearanceMode::Light => IconName::Sun.into(),
                AppearanceMode::Dark => IconName::Moon.into(),
            };
            let id = match mode {
                AppearanceMode::System => "onboard-mode-system",
                AppearanceMode::Light => "onboard-mode-light",
                AppearanceMode::Dark => "onboard-mode-dark",
            };
            let mut seg = row()
                .id(id)
                .debug_selector(move || id.into())
                .h(px(28.))
                .px(px(12.))
                .gap(px(6.))
                .rounded_full()
                .cursor_pointer()
                .tab_index(0)
                .on_click(cx.listener(move |s, _, w, cx| s.set_appearance_mode(mode, w, cx)));

            if active {
                seg = seg
                    .bg(rgb(colors.background))
                    .border_1()
                    .border_color(rgb(colors.border))
                    .child(icon(glyph).size(px(13.)).text_color(rgb(colors.blue)))
                    .child(
                        div()
                            .text_size(px(crate::theme::scaled_ui(12.5)))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(colors.text))
                            .child(mode.label()),
                    );
            } else {
                seg = seg
                    .text_color(rgb(colors.muted))
                    .hover(|h| h.bg(rgb(colors.hover)).text_color(rgb(colors.text)))
                    .focus(|f| f.border_1().border_color(rgb(colors.blue)))
                    .child(icon(glyph).size(px(13.)))
                    .child(
                        div()
                            .text_size(px(crate::theme::scaled_ui(12.5)))
                            .child(mode.label()),
                    );
            }
            mode_track = mode_track.child(seg);
        }

        let mut swatch_grid = div().w_full().flex().flex_wrap().gap(px(10.));
        if colors.dark {
            for (i, &preset) in CURATED_DARK_THEMES.iter().enumerate() {
                let selected = self.settings.theme_preset == preset;
                let card = Self::theme_swatch_card(
                    colors,
                    ("onboard-dark-swatch", i),
                    Palette::dark(preset),
                    preset.label(),
                    preset.subtitle(),
                    selected,
                    selected,
                )
                .cursor_pointer()
                .on_click(cx.listener(move |s, _, w, cx| {
                    s.set_theme_preset(preset, true, w, cx);
                }));
                swatch_grid = swatch_grid.child(step_stagger(step, nonce, 2 + i, dir, started, card));
            }
        } else {
            for (i, &preset) in CURATED_LIGHT_THEMES.iter().enumerate() {
                let selected = self.settings.light_theme_preset == preset;
                let card = Self::theme_swatch_card(
                    colors,
                    ("onboard-light-swatch", i),
                    Palette::light(preset),
                    preset.label(),
                    preset.subtitle(),
                    selected,
                    selected,
                )
                .cursor_pointer()
                .on_click(cx.listener(move |s, _, w, cx| {
                    s.set_light_theme_preset(preset, true, w, cx);
                }));
                swatch_grid = swatch_grid.child(step_stagger(step, nonce, 2 + i, dir, started, card));
            }
        }

        let this = cx.weak_entity();
        let glass_on = self.settings.glass != Some(false);
        let glass_row = row()
            .w_full()
            .px(px(14.))
            .py(px(11.))
            .justify_between()
            .rounded(px(colors.corner(10.)))
            .bg(rgb(colors.panel))
            .border_1()
            .border_color(rgb(colors.row_border))
            .child(
                col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(crate::theme::scaled_ui(13.)))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(colors.text))
                            .child("Frosted glass vibrancy"),
                    )
                    .child(
                        div()
                            .text_size(px(crate::theme::scaled_ui(11.5)))
                            .text_color(rgb(colors.muted))
                            .child("Native Metal backdrop blur behind dark themes on macOS."),
                    ),
            )
            .child(
                Switch::new("onboard-glass-switch")
                    .checked(glass_on)
                    .on_click(move |on, window, cx| {
                        let on = *on;
                        let _ = this.update(cx, |s, cx| s.set_glass(on, window, cx));
                    }),
            );

        col()
            .w_full()
            .gap(px(18.))
            .child(step_stagger(
                step,
                nonce,
                0,
                dir,
                started,
                col()
                    .gap(px(8.))
                    .child(
                        row()
                            .w_full()
                            .justify_between()
                            .child(
                                col()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .text_size(px(crate::theme::scaled_ui(24.)))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(colors.text))
                                            .child("Choose your look"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(crate::theme::scaled_ui(13.5)))
                                            .text_color(rgb(colors.muted))
                                            .child("Pick a starting palette — previewed live across the window."),
                                    ),
                            )
                            .child(mode_track),
                    ),
            ))
            .child(step_stagger(step, nonce, 1, dir, started, swatch_grid))
            .child(step_stagger(step, nonce, 8, dir, started, glass_row))
            .child(step_stagger(
                step,
                nonce,
                9,
                dir,
                started,
                row()
                    .gap(px(6.))
                    .text_size(px(crate::theme::scaled_ui(12.)))
                    .text_color(rgb(colors.quiet))
                    .child("Browse all 51 light & dark themes anytime with")
                    .child(Kbd::new(Keystroke::parse("cmd-k").expect("valid keystroke")))
                    .child(Kbd::new(Keystroke::parse("cmd-t").expect("valid keystroke"))),
            ))
    }

    fn onboarding_workspace_step(&self, colors: Palette, cx: &mut Context<Self>) -> Div {
        let step = OnboardingStep::Workspace;
        let nonce = self.onboarding.transition_nonce;
        let dir = self.onboarding.direction;
        let started = self.onboarding.step_started;

        let added_projects: Vec<(String, String)> = self
            .projects
            .iter()
            .skip(1)
            .filter_map(|p| {
                let path = p.path.as_deref()?;
                Some((p.name.clone(), tilde(path)))
            })
            .collect();

        let mut projects_card = col()
            .w_full()
            .p(px(16.))
            .gap(px(12.))
            .rounded(px(colors.corner(12.)))
            .bg(rgb(colors.panel))
            .border_1()
            .border_color(rgb(colors.border));

        if added_projects.is_empty() {
            projects_card = projects_card.child(
                row()
                    .w_full()
                    .justify_between()
                    .gap(px(16.))
                    .child(
                        row()
                            .flex_1()
                            .min_w_0()
                            .gap(px(12.))
                            .child(
                                row()
                                    .size(px(38.))
                                    .flex_shrink_0()
                                    .justify_center()
                                    .rounded(px(colors.corner(9.)))
                                    .bg(rgb(colors.blue_tint))
                                    .child(
                                        icon(Glyph::FolderPlus)
                                            .size(px(18.))
                                            .text_color(rgb(colors.blue)),
                                    ),
                            )
                            .child(
                                col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(px(crate::theme::scaled_ui(13.5)))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(colors.text))
                                            .child("Add your first repository"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(crate::theme::scaled_ui(12.)))
                                            .text_color(rgb(colors.muted))
                                            .child(
                                                "Or skip for now and start directly in pathless Conversations.",
                                            ),
                                    ),
                            ),
                    )
                    .child(
                        Button::new("onboard-add-project")
                            .label("Add folder…")
                            .icon(Glyph::FolderPlus)
                            .outline()
                            .small()
                            .on_click(cx.listener(|s, _, window, cx| {
                                s.add_project(&AddProject, window, cx);
                            })),
                    ),
            );
        } else {
            let count = added_projects.len();
            projects_card = projects_card.child(
                row()
                    .w_full()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(crate::theme::scaled_ui(12.5)))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(colors.green))
                            .child(if count == 1 {
                                "1 repository added".to_string()
                            } else {
                                format!("{count} repositories added")
                            }),
                    )
                    .child(
                        Button::new("onboard-add-another-project")
                            .label("Add another…")
                            .icon(Glyph::FolderPlus)
                            .ghost()
                            .small()
                            .on_click(cx.listener(|s, _, window, cx| {
                                s.add_project(&AddProject, window, cx);
                            })),
                    ),
            );
            for (name, path) in added_projects.into_iter().take(4) {
                projects_card = projects_card.child(
                    row()
                        .w_full()
                        .px(px(10.))
                        .py(px(8.))
                        .gap(px(10.))
                        .rounded(px(colors.corner(8.)))
                        .bg(rgb(colors.background))
                        .border_1()
                        .border_color(rgb(colors.row_border))
                        .child(icon(IconName::Folder).size(px(14.)).text_color(rgb(colors.blue)))
                        .child(
                            div()
                                .text_size(px(crate::theme::scaled_ui(13.)))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(colors.text))
                                .child(name),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(mono())
                                .text_size(px(crate::theme::scaled_mono(11.5)))
                                .text_color(rgb(colors.muted))
                                .child(path),
                        ),
                );
            }
        }

        let shortcuts = [
            ("cmd-k", "Command Launcher", "Jump to tabs, threads, files & themes"),
            ("cmd-shift-k", "Quick Composer", "Dispatch a task from anywhere"),
            ("ctrl-space", "On-Device Voice", "Dictate prompts completely locally"),
            ("cmd-j", "Embedded Terminal", "Multi-session terminal alongside chat"),
        ];

        let mut shortcut_grid = div().w_full().flex().flex_wrap().gap(px(10.));
        for (i, (key, title, desc)) in shortcuts.into_iter().enumerate() {
            let tile = row()
                .w(px(315.))
                .px(px(13.))
                .py(px(11.))
                .gap(px(10.))
                .justify_between()
                .rounded(px(colors.corner(10.)))
                .bg(rgb(colors.panel))
                .border_1()
                .border_color(rgb(colors.row_border))
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(crate::theme::scaled_ui(12.5)))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(colors.text))
                                .child(title),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(crate::theme::scaled_ui(11.5)))
                                .text_color(rgb(colors.muted))
                                .child(desc),
                        ),
                )
                .child(Kbd::new(Keystroke::parse(key).expect("valid keystroke")));
            shortcut_grid = shortcut_grid.child(step_stagger(step, nonce, 3 + i, dir, started, tile));
        }

        col()
            .w_full()
            .gap(px(18.))
            .child(step_stagger(
                step,
                nonce,
                0,
                dir,
                started,
                col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(crate::theme::scaled_ui(24.)))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(colors.text))
                            .child("Ready to build"),
                    )
                    .child(
                        div()
                            .text_size(px(crate::theme::scaled_ui(13.5)))
                            .line_height(relative(1.5))
                            .text_color(rgb(colors.muted))
                            .child(
                                "Open a repository folder to unlock Git diffs, codebase indexing, and LSP — or jump straight into chat.",
                            ),
                    ),
            ))
            .child(step_stagger(step, nonce, 1, dir, started, projects_card))
            .child(step_stagger(
                step,
                nonce,
                2,
                dir,
                started,
                col()
                    .w_full()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(crate::theme::scaled_ui(11.5)))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(colors.muted))
                            .child("ESSENTIAL SHORTCUTS"),
                    )
                    .child(shortcut_grid),
            ))
    }

    pub(super) fn onboarding_view(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = palette(cx);
        let step = self.onboarding.step;

        let top_bar = TitleBar::new()
            .bg(transparent_black())
            .child(
                row()
                    .w_full()
                    .min_w_0()
                    .pr_3()
                    .justify_between()
                    .child(
                        row()
                            .gap(px(7.))
                            .child(
                                icon(Glyph::Sparkle)
                                    .size(px(13.))
                                    .text_color(rgb(colors.blue)),
                            )
                            .child(
                                div()
                                    .text_size(px(crate::theme::scaled_ui(12.5)))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(colors.muted))
                                    .child("Chat++"),
                            ),
                    )
                    .child(
                        row()
                            .id("onboard-skip")
                            .debug_selector(|| "onboard-skip".into())
                            .h(px(26.))
                            .px(px(10.))
                            .rounded(px(colors.corner(6.)))
                            .cursor_pointer()
                            .tab_index(0)
                            .text_size(px(crate::theme::scaled_ui(12.)))
                            .text_color(rgb(colors.muted))
                            .hover(|h| h.bg(rgb(colors.hover)).text_color(rgb(colors.text)))
                            .focus(|f| f.border_1().border_color(rgb(colors.blue)))
                            .tooltip(|w, cx| Tooltip::new("Skip setup · esc").build(w, cx))
                            .child("Skip")
                            .on_click(cx.listener(|s, _, window, cx| {
                                s.finish_onboarding(window, cx);
                            })),
                    ),
            );

        let stage_content = match step {
            OnboardingStep::Welcome => self.onboarding_welcome_step(colors, cx),
            OnboardingStep::Agents => self.onboarding_agents_step(colors, cx),
            OnboardingStep::Appearance => self.onboarding_appearance_step(colors, cx),
            OnboardingStep::Workspace => self.onboarding_workspace_step(colors, cx),
        };

        let mut dots = row().gap(px(6.)).items_center();
        for s in OnboardingStep::ALL {
            let active = s == step;
            let visited = s.index() < step.index();
            let tip = s.label();
            dots = dots.child(
                div()
                    .id(("onboard-step-dot", s.index()))
                    .debug_selector(move || format!("onboard-step-dot-{}", s.index()))
                    .h(px(6.))
                    .w(px(if active { 26. } else { 6. }))
                    .rounded_full()
                    .bg(rgb(if active {
                        colors.blue
                    } else if visited {
                        colors.muted
                    } else {
                        colors.border
                    }))
                    .cursor_pointer()
                    .hover(|h| h.bg(rgb(colors.blue)))
                    .tooltip(move |w, cx| Tooltip::new(tip).build(w, cx))
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.set_onboarding_step(s, window, cx);
                    })),
            );
        }

        let primary_label = match step {
            OnboardingStep::Welcome => "Get started",
            OnboardingStep::Agents | OnboardingStep::Appearance => "Continue",
            OnboardingStep::Workspace => "Open workspace",
        };

        let footer = row()
            .w_full()
            .max_w(px(STAGE_WIDTH))
            .mx_auto()
            .px(px(4.))
            .py(px(18.))
            .justify_between()
            .items_center()
            .child(
                row()
                    .gap(px(12.))
                    .child(dots)
                    .child(
                        div()
                            .font_family(mono())
                            .text_size(px(crate::theme::scaled_mono(11.)))
                            .text_color(rgb(colors.quiet))
                            .child(format!(
                                "{} / {} · {}",
                                step.index() + 1,
                                OnboardingStep::ALL.len(),
                                step.label()
                            )),
                    ),
            )
            .child(
                row()
                    .gap(px(8.))
                    .when(step.prev().is_some(), |r| {
                        r.child(
                            row()
                                .id("onboard-back")
                                .debug_selector(|| "onboard-back".into())
                                .h(px(34.))
                                .px(px(14.))
                                .gap(px(6.))
                                .rounded(px(colors.corner(8.)))
                                .border_1()
                                .border_color(rgb(colors.border))
                                .cursor_pointer()
                                .tab_index(0)
                                .text_size(px(crate::theme::scaled_ui(13.)))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(colors.muted))
                                .hover(|h| {
                                    h.bg(rgb(colors.hover)).text_color(rgb(colors.text))
                                })
                                .focus(|f| f.border_color(rgb(colors.blue)))
                                .child(icon(IconName::ArrowLeft).size(px(13.)))
                                .child("Back")
                                .on_click(cx.listener(|s, _, window, cx| {
                                    s.onboarding_prev(window, cx);
                                })),
                        )
                    })
                    .child(
                        row()
                            .id("onboard-next")
                            .debug_selector(|| "onboard-next".into())
                            .h(px(34.))
                            .px(px(16.))
                            .gap(px(7.))
                            .rounded(px(colors.corner(8.)))
                            .bg(rgb(colors.blue))
                            .cursor_pointer()
                            .tab_index(0)
                            .text_size(px(crate::theme::scaled_ui(13.)))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(colors.primary_text))
                            .hover(|h| h.opacity(0.92))
                            .focus(|f| {
                                f.border_1().border_color(rgb(colors.text))
                            })
                            .child(primary_label)
                            .child(icon(IconName::ArrowRight).size(px(13.)))
                            .on_click(cx.listener(|s, _, window, cx| {
                                s.onboarding_next(window, cx);
                            })),
                    ),
            );

        // Inside an overflow_y_scroll container Taffy resolves percentage heights
        // against MaxContent; an explicit viewport-derived min_h keeps every step
        // vertically centered when it fits while still scrolling on short windows.
        let min_stage_h = (window.viewport_size().height - px(BAR + 71.)).max(px(0.));
        let stage_body = div()
            .id("onboarding-scroll")
            .debug_selector(|| "onboarding-scroll".into())
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.onboarding.scroll)
            .child(
                col()
                    .w_full()
                    .min_h(min_stage_h)
                    .px(px(28.))
                    .py(px(24.))
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .debug_selector(|| "onboarding-step-content".into())
                            .w_full()
                            .max_w(px(STAGE_WIDTH))
                            .child(stage_content),
                    ),
            );

        let full_stage = col()
            .id("onboarding-stage")
            .debug_selector(|| "onboarding-stage".into())
            .relative()
            .size_full()
            .occlude()
            .bg(colors.surface_bg())
            .track_focus(&self.onboarding.focus)
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, window, cx| {
                let m = e.keystroke.modifiers;
                if m.platform || m.control || m.alt || m.function {
                    return;
                }
                match e.keystroke.key.as_str() {
                    "escape" => {
                        cx.stop_propagation();
                        s.finish_onboarding(window, cx);
                    }
                    "enter" | "right" => {
                        cx.stop_propagation();
                        s.onboarding_next(window, cx);
                    }
                    "left" => {
                        if s.onboarding.step.prev().is_some() {
                            cx.stop_propagation();
                            s.onboarding_prev(window, cx);
                        }
                    }
                    _ => {}
                }
            }))
            .when(step == OnboardingStep::Welcome, |s| {
                s.child(
                    div()
                        .absolute()
                        .inset_0()
                        .child(super::ink_field::InkField::new(colors)),
                )
            })
            .child(
                col()
                    .relative()
                    .size_full()
                    .child(top_bar)
                    .child(stage_body)
                    .child(
                        div()
                            .w_full()
                            .px(px(28.))
                            .border_t_1()
                            .border_color(rgb(colors.row_border))
                            .child(footer),
                    ),
            )
            .when(self.onboarding.exiting, |s| {
                s.child(
                    div()
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                )
            });

        let animated: AnyElement = if self.onboarding.exiting
            && let Some(started) = self.onboarding.exit_started
        {
            motion::dissolve_out(
                SharedString::from(format!("onboarding-exit-{}", self.onboarding.exit_generation)),
                started,
                EXIT_DURATION,
                point(px(0.), px(-16.)),
                full_stage,
            )
            .into_any_element()
        } else {
            motion::entrance_fill("onboarding-scrim", self.onboarding.open, Surface::Fade, full_stage)
                .into_any_element()
        };

        div().absolute().inset_0().child(animated).into_any_element()
    }
}
