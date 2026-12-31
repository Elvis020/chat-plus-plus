//! Small building blocks shared by every view, in Gitflow's visual roles.
use super::*;
use crate::menu::Entry;
use gpui_component::{Icon, IconName, Sizable, spinner::Spinner};

/// Shared layout rhythm: tab strip and panel headers line up.
pub const BAR: f32 = 34.;
pub const RAIL: f32 = 52.;
pub const CHROME_ICON: f32 = 16.;
pub const CHROME_BUTTON: f32 = 28.;
pub const COMPACT_ICON: f32 = 13.;
pub const COMPACT_BUTTON: f32 = 22.;

enum IconButtonSize {
    Chrome,
    Compact,
}

pub fn row() -> Div {
    div().flex().items_center()
}
pub fn col() -> Div {
    div().flex().flex_col()
}
pub fn label(colors: Palette, text: impl Into<SharedString>) -> Div {
    div()
        .text_color(rgb(colors.muted))
        .text_size(px(crate::theme::scaled_ui(12.)))
        .child(text.into())
}
pub fn icon(name: impl Into<Icon>) -> Icon {
    name.into().size(px(14.))
}

fn icon_control(
    colors: Palette,
    id: impl Into<ElementId>,
    name: impl Into<Icon>,
    tip: &'static str,
    size: IconButtonSize,
    selected: bool,
) -> Stateful<Div> {
    let (button_size, icon_size, radius) = match size {
        IconButtonSize::Chrome => (CHROME_BUTTON, CHROME_ICON, colors.corner(7.)),
        IconButtonSize::Compact => (COMPACT_BUTTON, COMPACT_ICON, colors.corner(6.)),
    };

    row()
        .id(id)
        .size(px(button_size))
        .flex_shrink_0()
        .justify_center()
        .rounded(px(radius))
        // Reserve the focus ring's space so keyboard focus never shifts a toolbar.
        .border_1()
        .border_color(transparent_black())
        .cursor_pointer()
        .tab_index(0)
        // Preserve the workspace focus when using a toolbar button with the mouse.
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .text_color(rgb(if selected { colors.blue } else { colors.muted }))
        .when(selected, |s| s.bg(rgb(colors.blue_tint)))
        .hover(move |s| {
            s.bg(rgb(if selected {
                colors.blue_tint
            } else {
                colors.hover
            }))
            .text_color(rgb(if selected { colors.blue } else { colors.text }))
        })
        .focus(move |s| {
            s.border_color(rgb(if selected { colors.blue } else { colors.text }))
                .bg(rgb(if selected {
                    colors.blue_tint
                } else {
                    colors.hover
                }))
                .text_color(rgb(if selected { colors.blue } else { colors.text }))
        })
        // Mouse-only feedback: shortcut and keyboard activation stay immediate.
        .active(|s| s.pt(px(1.)).opacity(0.85))
        .child(name.into().size(px(icon_size)))
        .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(tip).build(w, cx))
}

/// Primary toolbar/chrome icon button: a uniform 28px target with a 16px glyph.
pub fn icon_button(
    colors: Palette,
    id: impl Into<ElementId>,
    name: impl Into<Icon>,
    tip: &'static str,
) -> Stateful<Div> {
    icon_control(colors, id, name, tip, IconButtonSize::Chrome, false)
}

/// An icon toggle that reads as "on" through color.
pub fn toggle(
    colors: Palette,
    id: &'static str,
    name: impl Into<Icon>,
    tip: &'static str,
    on: bool,
) -> Stateful<Div> {
    icon_control(colors, id, name, tip, IconButtonSize::Chrome, on)
        .debug_selector(move || id.into())
}

/// Primary title/status bar icon button: a uniform 28px target with a 16px glyph.
pub fn chrome_icon_button(
    colors: Palette,
    id: impl Into<ElementId>,
    name: impl Into<Icon>,
    tip: &'static str,
    selected: bool,
) -> Stateful<Div> {
    icon_control(colors, id, name, tip, IconButtonSize::Chrome, selected)
}

/// Dense inline icon button: a uniform 22px target with a 13px glyph.
pub fn compact_icon_button(
    colors: Palette,
    id: impl Into<ElementId>,
    name: impl Into<Icon>,
    tip: &'static str,
) -> Stateful<Div> {
    icon_control(colors, id, name, tip, IconButtonSize::Compact, false)
}

pub fn divider(colors: Palette) -> Div {
    div()
        .w(px(1.))
        .h(px(16.))
        .mx_1()
        .flex_shrink_0()
        .bg(rgb(colors.border))
}
pub fn pill(text: impl Into<SharedString>, fg: u32, bg: u32) -> Div {
    div()
        .flex_shrink_0()
        .px(px(6.))
        .h(px(18.))
        .flex()
        .items_center()
        .gap(px(4.))
        .rounded(px(4.))
        .bg(rgb(bg))
        .text_color(rgb(fg))
        .font_family(mono())
        .text_size(px(crate::theme::scaled_mono(11.)))
        .font_weight(FontWeight::MEDIUM)
        .child(text.into())
}

/// A calm semantic status pill with a hairline tint border (`live`, `waiting`, `new`).
pub fn semantic_pill(text: impl Into<SharedString>, fg: u32, bg: u32) -> Div {
    div()
        .flex_shrink_0()
        .px(px(6.))
        .h(px(17.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(rgb(bg))
        .border_1()
        .border_color(Hsla::from(rgb(fg)).opacity(0.28))
        .text_color(rgb(fg))
        .font_family(mono())
        .text_size(px(crate::theme::scaled_mono(10.)))
        .font_weight(FontWeight::MEDIUM)
        .child(text.into())
}

/// A subtle pulsating dot indicator for live agent runs.
pub fn pulsating_dot(id: impl Into<ElementId>, color: u32) -> AnyElement {
    use gpui::{Animation, AnimationExt};
    use std::time::Duration;

    if crate::motion::reduced() {
        return div()
            .size(px(12.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .child(div().size(px(7.)).rounded_full().bg(rgb(color)))
            .into_any_element();
    }

    let halo = div()
        .size(px(12.))
        .rounded_full()
        .bg(Hsla::from(rgb(color)).opacity(0.32))
        .with_animation(
            id,
            Animation::new(Duration::from_millis(1600))
                .repeat()
                .with_easing(gpui::pulsating_between(0.15, 0.85)),
            |el, delta| el.opacity(delta),
        );

    div()
        .relative()
        .size(px(12.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(halo)
        .child(div().absolute().size(px(6.)).rounded_full().bg(rgb(color)))
        .into_any_element()
}

/// A 2x2 grid of dots with a smooth clockwise chase animation for working threads.
pub fn working_dots((prefix, key): (&'static str, usize), color: u32) -> AnyElement {
    use gpui::{Animation, AnimationExt};
    use std::time::Duration;

    let dot = move |alpha: f32| div().size(px(4.)).rounded_full().bg(rgb(color)).opacity(alpha);
    if crate::motion::reduced() {
        return col()
            .size(px(12.))
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .gap(px(2.))
            .child(row().gap(px(2.)).child(dot(0.95)).child(dot(0.70)))
            .child(row().gap(px(2.)).child(dot(0.30)).child(dot(0.45)))
            .into_any_element();
    }

    col()
        .size(px(12.))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .gap(px(2.))
        .with_animation(
            (prefix, key),
            Animation::new(Duration::from_millis(1200)).repeat(),
            move |el, delta| {
                let alpha = |phase: f32| {
                    let t = (delta + 1.0 - phase).fract();
                    let wave = 0.5 + 0.5 * (t * std::f32::consts::TAU).cos();
                    0.22 + 0.78 * wave
                };
                el.child(row().gap(px(2.)).child(dot(alpha(0.0))).child(dot(alpha(0.25))))
                    .child(row().gap(px(2.)).child(dot(alpha(0.75))).child(dot(alpha(0.50))))
            },
        )
        .into_any_element()
}

/// Linearly blend two 24-bit RGB colors in sRGB space and return an opaque `Hsla`.
fn lerp_rgb(base: u32, highlight: u32, t: f32) -> Hsla {
    let a = gpui::rgb(base);
    let b = gpui::rgb(highlight);
    let t = t.clamp(0., 1.);
    gpui::Rgba {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: 1.0,
    }
    .into()
}

/// Compute per-run `(byte_len, highlight_weight)` slices for a sweeping left-to-right
/// shimmer band at normalized phase `delta` in `0.0..=1.0`. Adjacent base-color
/// characters merge into a single run to keep text shaping cheap.
fn shimmer_weights(text: &str, delta: f32) -> Vec<(usize, f32)> {
    const HALF_WIDTH: f32 = 0.22;
    let total = text.chars().count();
    if total == 0 {
        return Vec::new();
    }
    let center = -0.30 + delta * 1.60;
    let denom = (total.saturating_sub(1)).max(1) as f32;
    let mut runs: Vec<(usize, f32)> = Vec::with_capacity(total.min(24));
    for (idx, ch) in text.chars().enumerate() {
        let frac = idx as f32 / denom;
        let dist = (frac - center).abs() / HALF_WIDTH;
        let weight = if dist >= 1.0 {
            0.0
        } else {
            0.5 * (1.0 + (dist * std::f32::consts::PI).cos())
        };
        let len = ch.len_utf8();
        if let Some((prev_len, prev_w)) = runs.last_mut()
            && (*prev_w - weight).abs() < 0.02
        {
            *prev_len += len;
        } else {
            runs.push((len, weight));
        }
    }
    runs
}

/// Left-to-right sweeping highlight over muted text (borrowed from beautifului.dev's
/// `<Shimmer>` for active task plan steps): base `quiet` ink with a bright `text`
/// band gliding across over 1.8s. Falls back to static bright text under reduced motion.
pub fn shimmer_text(
    (prefix, key): (&'static str, usize),
    text: impl Into<SharedString>,
    base: u32,
    highlight: u32,
) -> AnyElement {
    use gpui::{Animation, AnimationExt, Font, FontFeatures, FontStyle, StyledText, TextRun};
    use std::time::Duration;

    let text: SharedString = text.into();
    if crate::motion::reduced() || text.is_empty() {
        return div().text_color(rgb(highlight)).child(text).into_any_element();
    }

    div()
        .with_animation(
            (prefix, key),
            Animation::new(Duration::from_millis(1800)).repeat(),
            move |el, delta| {
                let font = Font {
                    family: crate::theme::ui_font(),
                    features: FontFeatures::default(),
                    fallbacks: None,
                    weight: FontWeight::NORMAL,
                    style: FontStyle::Normal,
                };
                let runs = shimmer_weights(text.as_ref(), delta)
                    .into_iter()
                    .map(|(len, weight)| TextRun {
                        len,
                        font: font.clone(),
                        color: lerp_rgb(base, highlight, weight),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    })
                    .collect();
                el.child(StyledText::new(text.clone()).with_runs(runs))
            },
        )
        .into_any_element()
}

pub fn count_badge(colors: Palette, n: usize) -> Div {
    div()
        .flex_shrink_0()
        .min_w(px(18.))
        .h(px(16.))
        .px(px(4.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .bg(rgb(colors.hover))
        .font_family(mono())
        .text_size(px(crate::theme::scaled_mono(11.)))
        .text_color(rgb(colors.muted))
        .child(n.to_string())
}
/// A branch name behind its glyph, in mono on a quiet chip.
pub fn branch_chip(colors: Palette, text: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .max_w(px(220.))
        .px(px(6.))
        .h(px(18.))
        .flex()
        .items_center()
        .gap(px(4.))
        .rounded(px(4.))
        .bg(rgb(colors.blue_tint))
        .text_color(rgb(colors.blue))
        .font_family(mono())
        .text_size(px(crate::theme::scaled_mono(11.5)))
        .child(icon(crate::icons::Glyph::Branch).size(px(11.)))
        .child(div().flex_1().min_w_0().truncate().child(text.into()))
}
/// One line of text that ends in an ellipsis when it runs out of room. GPUI's
/// own truncation keeps whatever width the text was first measured at, which in
/// a flex row is rarely its final one, so this fits the text once bounds are known.
/// The element has no width of its own: give it one, or let a flex row stretch it.
pub fn one_line(text: impl Into<SharedString>, height: f32) -> Div {
    line_with_detail(text, None, height)
}

/// `one_line` with a trailing note in another colour, such as a file's folder.
/// Both share one line, so the note is what gives way first.
pub fn line_with_detail(text: impl Into<SharedString>, detail: Option<(SharedString, Hsla)>, height: f32) -> Div {
    let main = single_line_text(&text.into());
    let detail = detail.map(|(text, color)| (single_line_text(&text), color));
    div().h(px(height)).child(
        canvas(
            move |bounds, window, cx| {
                let style = window.text_style();
                let size = style.font_size.to_pixels(window.rem_size());
                let mut text = main.to_string();
                let mut runs = vec![style.to_run(main.len())];
                if let Some((detail, color)) = &detail {
                    let joined = format!("  {detail}");
                    runs.push(TextRun { color: *color, ..style.to_run(joined.len()) });
                    text.push_str(&joined);
                }
                let fitted = cx.text_system().line_wrapper(style.font(), size).truncate_line(text.into(), bounds.size.width, "…", &mut runs);
                window.text_system().shape_line(fitted, size, &runs, None)
            },
            move |bounds, line, window, cx| {
                let _ = line.paint(bounds.origin, bounds.size.height, window, cx);
            },
        )
        .size_full(),
    )
}

// Normalize before computing run lengths: shape_line rejects newlines, and
// replacing Unicode separators can change the number of UTF-8 bytes.
fn single_line_text(text: &str) -> String {
    text.replace("\r\n", " ").replace(['\n', '\r', '\u{2028}', '\u{2029}'], " ")
}

/// How wide `text` is in the interface font at `size`, for sizing to content.
pub fn text_width(window: &Window, text: &str, size: f32) -> Pixels {
    text_width_in(window, text, size, crate::theme::ui_font())
}
/// How wide `text` is in `family` at `size`.
pub fn text_width_in(window: &Window, text: &str, size: f32, family: SharedString) -> Pixels {
    let text = single_line_text(text);
    let mut run = window.text_style().to_run(text.len());
    run.font.family = family;
    window.text_system().shape_line(text.to_string().into(), px(size), &[run], None).width
}

#[cfg(test)]
mod single_line_tests {
    use super::single_line_text;

    #[test]
    fn flattens_line_breaks_and_preserves_unicode() {
        assert_eq!(single_line_text("hello\r\n世界\n🙂\rnext\u{2028}line\u{2029}end"), "hello 世界 🙂 next line end");
        assert_eq!(single_line_text(""), "");
        assert_eq!(single_line_text("  café\t🙂  "), "  café\t🙂  ");
    }
}

pub fn spinner(colors: Palette) -> AnyElement {
    if crate::motion::reduced() {
        icon(IconName::Loader)
            .xsmall()
            .text_color(rgb(colors.amber))
            .into_any_element()
    } else {
        Spinner::new()
            .xsmall()
            .color(rgb(colors.amber).into())
            .into_any_element()
    }
}
/// "+12 −3" in the change colors; zero sides are left out.
pub fn stat(colors: Palette, adds: u32, dels: u32) -> Div {
    row()
        .flex_shrink_0()
        .gap(px(5.))
        .font_family(mono())
        .text_size(px(crate::theme::scaled_mono(11.5)))
        .when(adds > 0, |s| s.child(div().text_color(rgb(colors.green)).child(format!("+{adds}"))))
        .when(dels > 0, |s| s.child(div().text_color(rgb(colors.red)).child(format!("−{dels}"))))
}
/// A centered placeholder for empty states.
pub fn empty(colors: Palette, glyph: impl Into<Icon>, title: impl Into<SharedString>, detail: impl Into<SharedString>) -> Div {
    col()
        .flex_1()
        .size_full()
        .items_center()
        .justify_center()
        .gap_2()
        .p_6()
        .child(icon(glyph).size(px(22.)).text_color(rgb(colors.quiet)))
        .child(div().font_weight(FontWeight::MEDIUM).child(title.into()))
        .child(
            label(colors, detail)
                .max_w(px(420.))
                .text_center()
                .line_height(relative(1.45)),
        )
}

impl Workspace {
    /// Wrap a popover trigger so its painted bounds are known when it is clicked.
    pub(super) fn anchor(&self, id: &'static str, trigger: impl IntoElement) -> Div {
        let anchors = self.anchors.clone();
        div().relative().flex_shrink_0().child(trigger).child(
            canvas(
                move |bounds, _, _| {
                    anchors.borrow_mut().insert(id, bounds);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
    }
    /// A trigger that opens a popover built from live workspace state.
    pub(super) fn popover_trigger(
        &self,
        id: &'static str,
        trigger: Stateful<Div>,
        corner: Corner,
        width: f32,
        search: Option<&'static str>,
        build: impl Fn(&Workspace, WeakEntity<Workspace>, &App) -> Vec<Entry> + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        let weak = cx.weak_entity();
        let build: crate::menu::Builder = Rc::new(move |cx: &App| {
            weak.upgrade().map(|w| build(w.read(cx), weak.clone(), cx)).unwrap_or_default()
        });
        self.anchor(
            id,
            trigger.on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                // Mouse-down outside already closed this trigger's menu: treat the click as a toggle.
                if s.dismissed.take().is_some_and(|(a, at)| a == id && at.elapsed() < Duration::from_millis(400)) {
                    return;
                }
                s.open_popover(
                    !e.is_keyboard(),
                    id,
                    e.position(),
                    corner,
                    width,
                    search,
                    build.clone(),
                    w,
                    cx,
                )
            })),
        )
    }
}

/// A quiet heading inside a side panel, with a rule running to the edge.
pub fn section(colors: Palette, title: impl Into<SharedString>, count: Option<usize>) -> Div {
    row()
        .h(px(30.))
        .px_3()
        .gap_2()
        .text_size(px(crate::theme::scaled_ui(12.)))
        .text_color(rgb(colors.muted))
        .child(title.into())
        .when_some(count, |s, n| s.child(count_badge(colors, n)))
        .child(div().flex_1().h(px(1.)).bg(rgb(colors.row_border)))
}
pub fn card(colors: Palette) -> Div {
    col()
        .rounded(px(colors.corner(8.)))
        .border_1()
        .border_color(rgb(colors.border))
        .bg(rgb(colors.background))
        .overflow_hidden()
}

/// The file name and its directory, split for "name dir" rows.
pub fn split_path(path: &str) -> (&str, &str) {
    match path.rsplit_once('/') {
        Some((dir, name)) => (name, dir),
        None => (path, ""),
    }
}

#[cfg(test)]
mod tests {
    // No glob import: `gpui::test` would shadow the built-in `#[test]`.
    use super::{shimmer_weights, split_path};

    #[test]
    fn splits_paths() {
        assert_eq!(split_path("src/workspace/ui.rs"), ("ui.rs", "src/workspace"));
        assert_eq!(split_path("README.md"), ("README.md", ""));
    }

    #[test]
    fn shimmer_weights_preserve_utf8_len_and_sweep_left_to_right() {
        let sample = "Pulling last summer’s pistachio sales";
        let early = shimmer_weights(sample, 0.2);
        let late = shimmer_weights(sample, 0.8);
        assert_eq!(early.iter().map(|(len, _)| *len).sum::<usize>(), sample.len());
        assert_eq!(late.iter().map(|(len, _)| *len).sum::<usize>(), sample.len());
        let peak_offset = |runs: &[(usize, f32)]| -> usize {
            let mut offset = 0;
            let mut best = (0usize, -1.0_f32);
            for &(len, weight) in runs {
                if weight > best.1 {
                    best = (offset, weight);
                }
                offset += len;
            }
            best.0
        };
        assert!(peak_offset(&late) > peak_offset(&early));
    }
}
