//! Layout-stable surface motion for overlays and panels.
//!
//! GPUI lays out an element before it prepaints its hitboxes.  This wrapper
//! deliberately leaves layout alone, then moves the prepaint pass so the
//! visual position and hitboxes travel together.
use gpui::{
    AnyElement, App, Bounds, Corner, Element, ElementId, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, ParentElement, Pixels, Point, SharedString, Styled, Window, div, point,
    px,
};
use std::time::{Duration, Instant};

/// The small set of entrance directions shared by transient UI surfaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Dialog,
    Fade,
    LeftPanel,
    RightPanel,
    TabSwitch,
    Popover,
    PopoverAbove,
    SubmenuRight,
    SubmenuLeft,
    Accordion,
    Instant,
}

/// Evaluate a CSS-style cubic-bezier(x1, y1, x2, y2) at normalized time `t` in 0..=1.
pub fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    if t <= 0. || t >= 1. {
        return t;
    }
    let sample_x = |u: f32| -> f32 {
        let inv = 1. - u;
        3. * inv * inv * u * x1 + 3. * inv * u * u * x2 + u * u * u
    };
    let sample_dx = |u: f32| -> f32 {
        let inv = 1. - u;
        3. * inv * inv * x1 + 6. * inv * u * (x2 - x1) + 3. * u * u * (1. - x2)
    };
    let sample_y = |u: f32| -> f32 {
        let inv = 1. - u;
        3. * inv * inv * u * y1 + 3. * inv * u * u * y2 + u * u * u
    };

    // Newton-Raphson with bisection fallback for guaranteed monotonic convergence.
    let (mut lo, mut hi, mut u) = (0.0_f32, 1.0_f32, t);
    for _ in 0..6 {
        let err = sample_x(u) - t;
        if err.abs() < 1e-5 {
            return sample_y(u);
        }
        if err < 0. {
            lo = u;
        } else {
            hi = u;
        }
        let dx = sample_dx(u);
        if dx.abs() > 1e-6 {
            let next = u - err / dx;
            if next > lo && next < hi {
                u = next;
                continue;
            }
        }
        u = 0.5 * (lo + hi);
    }
    sample_y(u)
}

/// Smooth ease-out `(0.16, 1, 0.3, 1)` for panels, modals, and accordions.
pub fn ease_out(t: f32) -> f32 {
    cubic_bezier(0.16, 1.0, 0.3, 1.0, t)
}

/// Natural, unhurried deceleration `(0.22, 1, 0.36, 1)` for sidebars and view switches.
pub fn ease_out_natural(t: f32) -> f32 {
    cubic_bezier(0.22, 1.0, 0.36, 1.0, t)
}

/// Calm, cushioned ease-out `(0.22, 0.65, 0.3, 1)` from `generative-loaders`:
/// keeps the first frames of a reveal gentle so incoming text and rows never
/// pop abruptly before settling smoothly.
pub fn ease_cushion(t: f32) -> f32 {
    cubic_bezier(0.22, 0.65, 0.3, 1.0, t)
}

/// Strong ease-out `(0.23, 1, 0.32, 1)` for popovers, menus, and tooltips.
pub fn ease_out_snappy(t: f32) -> f32 {
    cubic_bezier(0.23, 1.0, 0.32, 1.0, t)
}

/// Critically-damped spring curve for fluid accordion and list height transitions
/// (inspired by Revisit animation 2119889892113273275#beat-1).
pub fn spring_fluid(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    if t <= 0. || t >= 1. {
        return t;
    }
    // Normalized critically-damped spring: 1 - (1 + ωt) * e^(-ωt), rescaled to hit 1.0 at t=1.
    let omega = 6.2_f32;
    let raw = |x: f32| 1. - (1. + omega * x) * (-omega * x).exp();
    (raw(t) / raw(1.)).clamp(0., 1.)
}

impl Surface {
    /// Picks the correct vertical entrance for an anchored popover.
    pub fn popover(corner: Corner) -> Self {
        match corner {
            Corner::TopLeft | Corner::TopRight => Self::Popover,
            Corner::BottomLeft | Corner::BottomRight => Self::PopoverAbove,
        }
    }

    /// Picks the horizontal entrance for a nested menu.
    pub fn submenu(opens_right: bool) -> Self {
        if opens_right {
            Self::SubmenuRight
        } else {
            Self::SubmenuLeft
        }
    }

    fn offset(self, progress: f32) -> Point<Pixels> {
        let remaining = 1. - progress;
        match self {
            Self::Dialog => point(px(0.), px(20. * remaining)),
            Self::Fade => Point::default(),
            Self::LeftPanel => Point::default(),
            Self::RightPanel => Point::default(),
            Self::TabSwitch => Point::default(),
            Self::Popover => point(px(0.), px(-5. * remaining)),
            Self::PopoverAbove => point(px(0.), px(5. * remaining)),
            Self::SubmenuRight => point(px(-4. * remaining), px(0.)),
            Self::SubmenuLeft => point(px(4. * remaining), px(0.)),
            Self::Accordion => point(px(0.), px(-8. * remaining)),
            Self::Instant => Point::default(),
        }
    }

    fn ease(self, t: f32) -> f32 {
        match self {
            Self::LeftPanel | Self::RightPanel | Self::TabSwitch => ease_out_natural(t),
            Self::Popover | Self::PopoverAbove | Self::SubmenuRight | Self::SubmenuLeft => {
                ease_out_snappy(t)
            }
            Self::Accordion => spring_fluid(t),
            _ => ease_out(t),
        }
    }

    pub fn duration(self, opening: bool) -> Duration {
        match (self, opening) {
            (Self::Instant, _) => Duration::ZERO,
            (Self::Dialog, true) => Duration::from_millis(260),
            (Self::Dialog, false) => Duration::from_millis(180),
            (Self::Fade, true) => Duration::from_millis(240),
            (Self::Fade, false) => Duration::from_millis(160),
            (Self::LeftPanel | Self::RightPanel, true) => Duration::from_millis(300),
            (Self::LeftPanel | Self::RightPanel, false) => Duration::from_millis(240),
            (Self::TabSwitch, true) => Duration::from_millis(220),
            (Self::TabSwitch, false) => Duration::from_millis(160),
            (Self::Popover | Self::PopoverAbove, true) => Duration::from_millis(210),
            (Self::Popover | Self::PopoverAbove, false) => Duration::from_millis(150),
            (Self::SubmenuRight | Self::SubmenuLeft, true) => Duration::from_millis(190),
            (Self::SubmenuRight | Self::SubmenuLeft, false) => Duration::from_millis(140),
            (Self::Accordion, true) => Duration::from_millis(280),
            (Self::Accordion, false) => Duration::from_millis(220),
        }
    }
}

/// Whether the operating system has asked for motion to be reduced.
///
/// `CHAT_REDUCE_MOTION=1` is useful in automated checks and on platforms where
/// GPUI does not currently expose the platform accessibility preference.
pub fn reduced() -> bool {
    if std::env::var_os("CHAT_REDUCE_MOTION").is_some_and(|value| value != "0") {
        return true;
    }

    system_reduced()
}

#[cfg(target_os = "macos")]
fn system_reduced() -> bool {
    use std::sync::Mutex;

    const CACHE_TTL: Duration = Duration::from_secs(2);
    static CACHE: Mutex<Option<(Instant, bool)>> = Mutex::new(None);

    let now = Instant::now();
    if let Ok(guard) = CACHE.lock()
        && let Some((checked_at, value)) = *guard
        && now.saturating_duration_since(checked_at) < CACHE_TTL
    {
        return value;
    }

    let value = query_system_reduced();
    if let Ok(mut guard) = CACHE.lock() {
        *guard = Some((now, value));
    }
    value
}

#[cfg(target_os = "macos")]
#[allow(unexpected_cfgs)]
fn query_system_reduced() -> bool {
    use objc::{class, msg_send, sel, sel_impl};

    // NSWorkspace is the public AppKit source for this accessibility setting.
    unsafe {
        let workspace: *mut objc::runtime::Object = msg_send![class!(NSWorkspace), sharedWorkspace];
        let reduced: bool = msg_send![workspace, accessibilityDisplayShouldReduceMotion];
        reduced
    }
}

#[cfg(not(target_os = "macos"))]
fn system_reduced() -> bool {
    false
}

/// Configuration for a velocity-preserving 120 Hz damped harmonic spring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringConfig {
    /// Spring stiffness (k). Higher values respond faster.
    pub stiffness: f32,
    /// Viscous damping (c). Critical damping is `2 * sqrt(stiffness * mass)`.
    pub damping: f32,
    /// Mass (m), normally 1.0.
    pub mass: f32,
    /// Position epsilon for settling to the exact target.
    pub rest_delta: f32,
    /// Velocity epsilon for settling to zero motion.
    pub rest_velocity: f32,
}

impl SpringConfig {
    /// Crisp, critically-damped spring for sidebars and side panels.
    pub const fn panel() -> Self {
        Self {
            stiffness: 320.0,
            damping: 35.8,
            mass: 1.0,
            rest_delta: 0.001,
            rest_velocity: 0.005,
        }
    }

    /// Snappy critically-damped spring for accordions and disclosures.
    pub const fn snappy() -> Self {
        Self {
            stiffness: 380.0,
            damping: 39.0,
            mass: 1.0,
            rest_delta: 0.001,
            rest_velocity: 0.005,
        }
    }

    /// Smooth spring for the composer launch glide from center to dock.
    pub const fn composer() -> Self {
        Self {
            stiffness: 260.0,
            damping: 32.2,
            mass: 1.0,
            rest_delta: 0.001,
            rest_velocity: 0.005,
        }
    }
}

/// Real-time damped harmonic spring integrator that preserves velocity across
/// mid-flight target reversals and settles cleanly at 60 Hz or 120 Hz.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
    last_tick: Instant,
}

impl Spring {
    /// Start a spring at `initial` heading toward `target`.
    pub fn new(initial: f32, target: f32, now: Instant) -> Self {
        Self {
            value: initial,
            velocity: 0.0,
            target,
            last_tick: now,
        }
    }

    /// Update the target without resetting velocity.
    pub fn set_target(&mut self, target: f32) {
        self.target = target;
    }

    /// Advance the spring to `now` using fixed-substep semi-implicit Euler
    /// integration (240 Hz internal substeps, clamped to 50 ms max dt).
    /// Returns `(value, active)`.
    pub fn step(&mut self, config: SpringConfig, now: Instant, reduce: bool) -> (f32, bool) {
        if reduce {
            self.value = self.target;
            self.velocity = 0.0;
            self.last_tick = now;
            return (self.value, false);
        }
        let dt_total = now
            .saturating_duration_since(self.last_tick)
            .as_secs_f32()
            .min(0.05);
        self.last_tick = now;

        if dt_total > 0.0 {
            const SUBSTEP: f32 = 1.0 / 240.0;
            let mut remaining = dt_total;
            let inv_mass = 1.0 / config.mass.max(0.001);
            while remaining > 0.0 {
                let h = remaining.min(SUBSTEP);
                let force = -config.stiffness * (self.value - self.target)
                    - config.damping * self.velocity;
                self.velocity += force * inv_mass * h;
                self.value += self.velocity * h;
                remaining -= h;
            }
        }

        let settled = (self.value - self.target).abs() <= config.rest_delta
            && self.velocity.abs() <= config.rest_velocity;
        if settled {
            self.value = self.target;
            self.velocity = 0.0;
            (self.value, false)
        } else {
            (self.value, true)
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct SpringTransition {
    target: bool,
    spring: Spring,
}

impl SpringTransition {
    fn settled(target: bool, now: Instant) -> Self {
        let v = target as u8 as f32;
        Self {
            target,
            spring: Spring::new(v, v, now),
        }
    }

    fn new(target: bool, started: Instant, now: Instant, config: SpringConfig, reduce: bool) -> Self {
        let initial = if reduce {
            target as u8 as f32
        } else {
            (!target) as u8 as f32
        };
        let mut spring = Spring::new(initial, target as u8 as f32, started);
        if started < now {
            spring.step(config, now, reduce);
        }
        Self { target, spring }
    }

    fn advance(&mut self, target: bool, config: SpringConfig, now: Instant, reduce: bool) -> (f32, bool) {
        if self.target != target {
            self.target = target;
            self.spring.set_target(target as u8 as f32);
        }
        let (val, active) = self.spring.step(config, now, reduce);
        (val.clamp(0.0, 1.0), active)
    }
}

#[derive(Clone, Copy, Debug)]
struct Transition {
    target: bool,
    from: f32,
    started: Instant,
}

impl Transition {
    fn new(target: bool, now: Instant) -> Self {
        Self {
            target,
            from: (!target) as u8 as f32,
            started: now,
        }
    }

    fn sample(self, surface: Surface, now: Instant, reduce: bool) -> f32 {
        if reduce {
            return self.target as u8 as f32;
        }

        let duration = surface.duration(self.target);
        if duration.is_zero() {
            return self.target as u8 as f32;
        }
        let elapsed = (now - self.started).as_secs_f32() / duration.as_secs_f32();
        let t = elapsed.clamp(0., 1.);
        let eased = surface.ease(t);
        self.from + ((self.target as u8 as f32) - self.from) * eased
    }

    fn running(self, surface: Surface, now: Instant, reduce: bool) -> bool {
        !reduce
            && !surface.duration(self.target).is_zero()
            && now - self.started < surface.duration(self.target)
    }
}

/// Which edge a collapsible side panel slides out from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelEdge {
    Left,
    Right,
}

/// Animates a panel's real layout width from `0` to `width` while keeping its
/// inner content at full `width` and clipping with `overflow_hidden`.
pub fn slide_width<E>(
    id: impl Into<ElementId>,
    open: bool,
    edge: PanelEdge,
    width: Pixels,
    surface: Surface,
    child: E,
) -> PanelReveal<E>
where
    E: IntoElement + 'static,
{
    PanelReveal {
        id: id.into(),
        open,
        edge,
        width,
        surface,
        started_at: None,
        child: Some(child),
    }
}

pub struct PanelReveal<E> {
    id: ElementId,
    open: bool,
    edge: PanelEdge,
    width: Pixels,
    surface: Surface,
    started_at: Option<Instant>,
    child: Option<E>,
}

impl<E> PanelReveal<E> {
    /// Continue a reveal from the original user action after a remount.
    pub fn started_at(mut self, started_at: Instant) -> Self {
        self.started_at = Some(started_at);
        self
    }
}

impl<E: IntoElement + 'static> IntoElement for PanelReveal<E> {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl<E: IntoElement + 'static> Element for PanelReveal<E> {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let global_id = global_id.expect("panel reveals always have an id");
        let open = self.open;
        let _ = self.surface;
        let now = Instant::now();
        let started_at = self.started_at;
        let reduce = reduced();

        window.with_element_state(global_id, |state: Option<SpringTransition>, window| {
            let config = SpringConfig::panel();
            let mut state = state.unwrap_or_else(|| match started_at {
                Some(started) => SpringTransition::new(open, started, now, config, reduce),
                None => SpringTransition::settled(open, now),
            });
            let (progress, active) = state.advance(open, config, now, reduce);
            if active {
                window.request_animation_frame();
            }

            let current_width = (self.width * progress).max(px(0.));
            let inner = div()
                .w(self.width)
                .h_full()
                .flex_shrink_0()
                .child(self.child.take().expect("panel reveal is laid out once"));
            let mut outer = div()
                .w(current_width)
                .h_full()
                .flex_shrink_0()
                .overflow_hidden()
                .flex();
            if self.edge == PanelEdge::Left {
                outer = outer.justify_end();
            }
            let mut child = outer.child(inner).into_any_element();
            let layout = child.request_layout(window, cx);
            ((layout, child), state)
        })
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        child.paint(window, cx);
    }
}

/// Cross-morphs a dual-state sidebar between its collapsed icon strip (`collapsed_width`)
/// and its expanded panel (`expanded_width`), anchored on the left so icons never slice
/// off-screen and settling directly onto `collapsed` at `progress == 0`.
pub fn sidebar_reveal<E1, E2>(
    id: impl Into<ElementId>,
    open: bool,
    expanded_width: Pixels,
    collapsed_width: Pixels,
    surface: Surface,
    expanded: E1,
    collapsed: E2,
) -> SidebarReveal<E1, E2>
where
    E1: IntoElement + 'static,
    E2: IntoElement + 'static,
{
    SidebarReveal {
        id: id.into(),
        open,
        expanded_width,
        collapsed_width,
        surface,
        started_at: None,
        expanded: Some(expanded),
        collapsed: Some(collapsed),
    }
}

pub struct SidebarReveal<E1, E2> {
    id: ElementId,
    open: bool,
    expanded_width: Pixels,
    collapsed_width: Pixels,
    surface: Surface,
    started_at: Option<Instant>,
    expanded: Option<E1>,
    collapsed: Option<E2>,
}

impl<E1, E2> SidebarReveal<E1, E2> {
    pub fn started_at(mut self, started_at: Instant) -> Self {
        self.started_at = Some(started_at);
        self
    }
}

impl<E1: IntoElement + 'static, E2: IntoElement + 'static> IntoElement for SidebarReveal<E1, E2> {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl<E1: IntoElement + 'static, E2: IntoElement + 'static> Element for SidebarReveal<E1, E2> {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let global_id = global_id.expect("sidebar reveals always have an id");
        let open = self.open;
        let _ = self.surface;
        let now = Instant::now();
        let started_at = self.started_at;
        let reduce = reduced();

        window.with_element_state(global_id, |state: Option<SpringTransition>, window| {
            let config = SpringConfig::panel();
            let mut state = state.unwrap_or_else(|| match started_at {
                Some(started) => SpringTransition::new(open, started, now, config, reduce),
                None => SpringTransition::settled(open, now),
            });
            let (progress, active) = state.advance(open, config, now, reduce);
            if active {
                window.request_animation_frame();
            }

            let expanded = self.expanded.take().expect("expanded child taken once");
            let collapsed = self.collapsed.take().expect("collapsed child taken once");

            let mut child = if progress <= 0.01 {
                div()
                    .w(self.collapsed_width)
                    .h_full()
                    .flex_shrink_0()
                    .child(collapsed)
                    .into_any_element()
            } else if progress >= 0.99 {
                div()
                    .w(self.expanded_width)
                    .h_full()
                    .flex_shrink_0()
                    .child(expanded)
                    .into_any_element()
            } else {
                let current_width = self.collapsed_width
                    + (self.expanded_width - self.collapsed_width) * progress;
                let exp_alpha = ((progress - 0.12) / 0.88).clamp(0., 1.);
                let col_alpha = (1. - progress * 2.4).clamp(0., 1.);
                let mut shell = div()
                    .relative()
                    .w(current_width)
                    .h_full()
                    .flex_shrink_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .w(self.expanded_width)
                            .h_full()
                            .opacity(exp_alpha)
                            .child(expanded),
                    );
                if col_alpha > 0.01 {
                    shell = shell.child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .bottom_0()
                            .w(self.collapsed_width)
                            .opacity(col_alpha)
                            .child(collapsed),
                    );
                }
                shell.into_any_element()
            };
            let layout = child.request_layout(window, cx);
            ((layout, child), state)
        })
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        child.paint(window, cx);
    }
}

/// Smoothly expands or collapses a vertical accordion section between `0` and `height`
/// with coordinated opacity and subtle vertical drift.
pub fn slide_height<E>(
    id: impl Into<ElementId>,
    open: bool,
    height: Pixels,
    surface: Surface,
    child: E,
) -> AccordionReveal<E>
where
    E: IntoElement + 'static,
{
    AccordionReveal {
        id: id.into(),
        open,
        height,
        surface,
        started_at: None,
        child: Some(child),
    }
}

pub struct AccordionReveal<E> {
    id: ElementId,
    open: bool,
    height: Pixels,
    surface: Surface,
    started_at: Option<Instant>,
    child: Option<E>,
}

impl<E> AccordionReveal<E> {
    pub fn started_at(mut self, started_at: Instant) -> Self {
        self.started_at = Some(started_at);
        self
    }
}

impl<E: IntoElement + 'static> IntoElement for AccordionReveal<E> {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl<E: IntoElement + 'static> Element for AccordionReveal<E> {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let global_id = global_id.expect("accordion reveals always have an id");
        let open = self.open;
        let _ = self.surface;
        let now = Instant::now();
        let started_at = self.started_at.unwrap_or(now);
        let reduce = reduced();

        window.with_element_state(global_id, |state: Option<SpringTransition>, window| {
            let config = SpringConfig::snappy();
            let mut state = state.unwrap_or_else(|| {
                SpringTransition::new(open, started_at, now, config, reduce)
            });
            let (progress, active) = state.advance(open, config, now, reduce);
            if active {
                window.request_animation_frame();
            }

            let inner_child = self.child.take().expect("accordion child taken once");
            let mut elem = if !active && open {
                div().w_full().child(inner_child).into_any_element()
            } else {
                let current_h = (self.height * progress).max(px(0.));
                let alpha = progress.clamp(0., 1.).powf(0.75);
                div()
                    .w_full()
                    .h(current_h)
                    .overflow_hidden()
                    .opacity(alpha)
                    .child(inner_child)
                    .into_any_element()
            };
            let layout = elem.request_layout(window, cx);
            ((layout, elem), state)
        })
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        child.paint(window, cx);
    }
}

/// Adds an opacity and visual-position transition without animating geometry.
///
/// Keep the wrapper in the tree while `visible` is false if an exit animation
/// is desired. The state samples its in-flight position before reversing, so a
/// pointer toggle never jumps through its resting position.
pub fn entrance<E>(
    id: impl Into<ElementId>,
    visible: bool,
    surface: Surface,
    child: E,
) -> Entrance<E>
where
    E: IntoElement + 'static,
{
    Entrance {
        id: id.into(),
        visible,
        surface,
        fill: false,
        started_at: None,
        child: Some(child),
    }
}

/// The full-size form of [`entrance`], for a surface inside a fixed panel.
pub fn entrance_fill<E>(
    id: impl Into<ElementId>,
    visible: bool,
    surface: Surface,
    child: E,
) -> Entrance<E>
where
    E: IntoElement + 'static,
{
    Entrance {
        id: id.into(),
        visible,
        surface,
        fill: true,
        started_at: None,
        child: Some(child),
    }
}

/// Subtle reveal for floating cards, menus, and side panel page transitions:
/// ~300ms `ease_out_natural` opacity fade with a 4px vertical settle.
pub fn pop_in<E>(id: impl Into<ElementId>, child: E) -> PopIn<E>
where
    E: IntoElement + 'static,
{
    PopIn {
        id: id.into(),
        duration: Duration::from_millis(300),
        offset_y: px(-4.),
        fill: false,
        started_at: None,
        child: Some(child),
    }
}

/// Spring-eased delayed entrance for staggered lists, activity steps, summary
/// rows, and newly launched user prompts.
///
/// Leaves layout untouched and translates only the prepaint pass so hitboxes
/// and scrolling stay stable. Requests zero frames once settled or under
/// reduced motion.
pub fn stagger_in<E>(
    id: impl Into<ElementId>,
    delay: Duration,
    duration: Duration,
    offset: Point<Pixels>,
    child: E,
) -> StaggerIn<E>
where
    E: IntoElement + 'static,
{
    StaggerIn {
        id: id.into(),
        delay,
        burst_group: None,
        duration,
        offset,
        started_at: None,
        child: Some(child),
    }
}

#[derive(Clone, Copy, Debug)]
struct StaggerState {
    started: Instant,
    delay: Duration,
}

/// Sample `(position_progress, opacity, animating)` for a delayed cascade entrance
/// using `generative-loaders`'s `cushion` curve (`0.22, 0.65, 0.3, 1`).
pub fn stagger_sample(
    elapsed: Duration,
    delay: Duration,
    duration: Duration,
    reduce: bool,
) -> (f32, f32, bool) {
    if reduce || duration.is_zero() {
        return (1.0, 1.0, false);
    }
    if elapsed < delay {
        return (0.0, 0.0, true);
    }
    let active_elapsed = elapsed.saturating_sub(delay);
    if active_elapsed >= duration {
        return (1.0, 1.0, false);
    }
    let t = (active_elapsed.as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0);
    let eased = ease_cushion(t);
    (eased, eased, true)
}

/// Per-character cascade delay matching `generative-loaders`:
/// `min(35ms, max(0, index - start) * 5ms)`.
pub fn cascade_char_delay(index: usize, start: usize) -> Duration {
    let delta = index.saturating_sub(start) as u64;
    Duration::from_millis(delta.saturating_mul(5).min(35))
}

/// Character-by-character cascade text reveal ported from `generative-loaders`
/// (`CascadeText`): previously seen prefix stays stable while newly appended
/// characters glide upward (`+4px -> 0`) and fade in (`0 -> 1`) over `280ms`
/// with `ease_cushion` and `5ms` per-char stagger (capped at `35ms`).
pub fn cascade_text(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    color: gpui::Hsla,
) -> CascadeText {
    CascadeText {
        id: id.into(),
        text: text.into(),
        color,
        duration: Duration::from_millis(280),
        offset_y: px(4.),
    }
}

#[derive(Clone, Debug)]
struct CascadeTextState {
    value: String,
    start: usize,
    started: Instant,
}

pub struct CascadeText {
    id: ElementId,
    text: SharedString,
    color: gpui::Hsla,
    duration: Duration,
    offset_y: Pixels,
}

impl IntoElement for CascadeText {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for CascadeText {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let global_id = global_id.expect("cascade_text elements always have an id");
        let now = Instant::now();
        let reduce = reduced();
        let text = self.text.as_ref();
        let duration = self.duration;
        let offset_y = self.offset_y;
        let color = self.color;

        window.with_element_state(global_id, |state: Option<CascadeTextState>, window| {
            let state = match state {
                Some(prev) if prev.value == text => prev,
                Some(prev) => {
                    let start = if text.starts_with(&prev.value) {
                        prev.value.chars().count()
                    } else {
                        0
                    };
                    CascadeTextState {
                        value: text.to_string(),
                        start,
                        started: now,
                    }
                }
                None => CascadeTextState {
                    value: text.to_string(),
                    start: 0,
                    started: now,
                },
            };

            let elapsed = now.saturating_duration_since(state.started);
            let total_chars = text.chars().count();
            let max_delay = if total_chars > state.start {
                cascade_char_delay(total_chars - 1, state.start)
            } else {
                Duration::ZERO
            };
            let animating = !reduce && elapsed < max_delay + duration && total_chars > state.start;

            let mut elem = if !animating {
                div()
                    .text_color(color)
                    .child(self.text.clone())
                    .into_any_element()
            } else {
                window.request_animation_frame();
                let mut container = div().flex().flex_row().items_baseline().overflow_hidden();
                // Keep already-settled prefix as one single text run.
                let prefix_byte = text
                    .char_indices()
                    .nth(state.start)
                    .map(|(b, _)| b)
                    .unwrap_or(text.len());
                if prefix_byte > 0 {
                    container = container.child(
                        div()
                            .text_color(color)
                            .child(text[..prefix_byte].to_string()),
                    );
                }
                // Animate newly arriving characters in a calm upward cascade.
                let mut char_idx = state.start;
                let suffix = &text[prefix_byte..];
                for ch in suffix.chars() {
                    let delay = cascade_char_delay(char_idx, state.start);
                    let (pos, alpha, _) = stagger_sample(elapsed, delay, duration, false);
                    let dy = offset_y * (1.0 - pos).max(0.0);
                    let glyph = if ch == ' ' {
                        "\u{00a0}".to_string()
                    } else {
                        ch.to_string()
                    };
                    container = container.child(visual_offset(
                        point(px(0.), dy),
                        div().text_color(color.opacity(color.a * alpha)).child(glyph),
                    ));
                    char_idx += 1;
                }
                container.into_any_element()
            };

            let layout = elem.request_layout(window, cx);
            ((layout, elem), state)
        })
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        child.paint(window, cx);
    }
}

/// Auto-stagger slot for items that mount in the same live burst (within 90ms
/// of the previous item in the same group), capped so bursts never lag behind.
pub fn live_burst_delay(group_id: usize, step_ms: u64, max_slots: usize) -> Duration {
    use std::cell::RefCell;
    use std::collections::HashMap;
    thread_local! {
        static BURSTS: RefCell<HashMap<usize, (Instant, usize)>> = RefCell::new(HashMap::new());
    }
    let now = Instant::now();
    let slot = BURSTS.with_borrow_mut(|map| {
        if map.len() > 32 {
            map.retain(|_, (at, _)| now.saturating_duration_since(*at) < Duration::from_secs(5));
        }
        let entry = map.entry(group_id).or_insert((now - Duration::from_secs(1), 0));
        if now.saturating_duration_since(entry.0) < Duration::from_millis(90) {
            entry.1 = (entry.1 + 1).min(max_slots);
        } else {
            entry.1 = 0;
        }
        entry.0 = now;
        entry.1
    });
    Duration::from_millis((slot as u64).saturating_mul(step_ms))
}

pub struct StaggerIn<E> {
    id: ElementId,
    delay: Duration,
    burst_group: Option<(usize, u64, usize)>,
    duration: Duration,
    offset: Point<Pixels>,
    started_at: Option<Instant>,
    child: Option<E>,
}

impl<E> StaggerIn<E> {
    /// Anchor the stagger clock to an explicit user/system action timestamp so
    /// remounts resume in-flight rather than restarting from invisible.
    pub fn started_at(mut self, started_at: Instant) -> Self {
        self.started_at = Some(started_at);
        self
    }

    /// Automatically stagger sibling items that mount within the same 90ms
    /// live burst, computing the delay only once when the item first mounts.
    pub fn live_burst(mut self, group_id: usize, step_ms: u64, max_slots: usize) -> Self {
        self.burst_group = Some((group_id, step_ms, max_slots));
        self
    }
}

impl<E: IntoElement + 'static> IntoElement for StaggerIn<E> {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl<E: IntoElement + 'static> Element for StaggerIn<E> {
    type RequestLayoutState = (AnyElement, f32);
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let global_id = global_id.expect("stagger_in elements always have an id");
        let now = Instant::now();
        let explicit_start = self.started_at;
        let base_delay = self.delay;
        let burst_group = self.burst_group;
        let duration = self.duration;
        let reduce = reduced();

        window.with_element_state(global_id, |state: Option<StaggerState>, window| {
            let state = match (explicit_start, state) {
                (Some(started), _) => StaggerState {
                    started,
                    delay: base_delay,
                },
                (None, Some(existing)) => existing,
                (None, None) => {
                    let extra = burst_group.map_or(Duration::ZERO, |(gid, step, max)| {
                        live_burst_delay(gid, step, max)
                    });
                    StaggerState {
                        started: now,
                        delay: base_delay + extra,
                    }
                }
            };
            let elapsed = now.saturating_duration_since(state.started);
            let (pos, alpha, animating) = stagger_sample(elapsed, state.delay, duration, reduce);
            if animating {
                window.request_animation_frame();
            }

            let mut child = div()
                .opacity(alpha)
                .child(self.child.take().expect("stagger_in is laid out once"))
                .into_any_element();
            let layout = child.request_layout(window, cx);
            ((layout, (child, pos)), state)
        })
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let remaining = (1.0 - state.1).max(0.0);
        let offset = point(self.offset.x * remaining, self.offset.y * remaining);
        window.with_element_offset(offset, |window| state.0.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        state.0.paint(window, cx);
    }
}

/// One-shot fade-and-drift exit overlay (e.g. dissolving the empty-thread mark
/// upward when the first prompt launches into the chat center).
pub fn dissolve_out<E>(
    id: impl Into<ElementId>,
    started_at: Instant,
    duration: Duration,
    offset: Point<Pixels>,
    child: E,
) -> DissolveOut<E>
where
    E: IntoElement + 'static,
{
    DissolveOut {
        id: id.into(),
        started_at,
        duration,
        offset,
        child: Some(child),
    }
}

pub struct DissolveOut<E> {
    id: ElementId,
    started_at: Instant,
    duration: Duration,
    offset: Point<Pixels>,
    child: Option<E>,
}

impl<E: IntoElement + 'static> IntoElement for DissolveOut<E> {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl<E: IntoElement + 'static> Element for DissolveOut<E> {
    type RequestLayoutState = (AnyElement, f32);
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let now = Instant::now();
        let reduce = reduced();
        let elapsed = now.saturating_duration_since(self.started_at);
        let (progress, active) = if reduce || self.duration.is_zero() || elapsed >= self.duration {
            (1.0, false)
        } else {
            let t = (elapsed.as_secs_f32() / self.duration.as_secs_f32()).clamp(0.0, 1.0);
            (ease_out_natural(t), true)
        };
        if active {
            window.request_animation_frame();
        }
        let alpha = (1.0 - progress).clamp(0.0, 1.0);
        let mut child = div()
            .size_full()
            .opacity(alpha)
            .child(self.child.take().expect("dissolve_out is laid out once"))
            .into_any_element();
        let layout = child.request_layout(window, cx);
        (layout, (child, progress))
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let offset = point(self.offset.x * state.1, self.offset.y * state.1);
        window.with_element_offset(offset, |window| state.0.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        state.0.paint(window, cx);
    }
}

/// Subtle tactile recoil impulse (dip down then spring back to rest) for the
/// docked composer when a message launches into the chat center.
pub fn launch_recoil<E>(
    triggered_at: Option<Instant>,
    amplitude: Pixels,
    duration: Duration,
    child: E,
) -> LaunchRecoil<E>
where
    E: IntoElement + 'static,
{
    LaunchRecoil {
        triggered_at,
        amplitude,
        duration,
        child: Some(child),
    }
}

/// Sample vertical recoil offset in `[0, amplitude]`: dips down quickly then
/// springs smoothly back to `0`.
pub fn recoil_offset(elapsed: Duration, duration: Duration, amplitude: Pixels, reduce: bool) -> (Pixels, bool) {
    if reduce || duration.is_zero() || elapsed >= duration {
        return (px(0.), false);
    }
    let t = (elapsed.as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0);
    // Damped single-lobe sine impulse: peaks around t ≈ 0.24, smoothly returns to 0.
    let envelope = (std::f32::consts::PI * t).sin() * (-2.6 * t).exp() * 1.95;
    (amplitude * envelope.clamp(0.0, 1.0), true)
}

/// Sample `(progress, flight_opacity, animating)` for an unclipped prompt
/// flying from the composer up into the chat transcript.
///
/// When `landed_at` is `None` (e.g. cold agent connect), the bubble flies to
/// the target position and holds softly until `Block::User` mounts, then
/// cross-fades cleanly over 70ms.
pub fn prompt_flight_sample(
    elapsed: Duration,
    duration: Duration,
    landed_elapsed: Option<Duration>,
    reduce: bool,
) -> (f32, f32, bool) {
    if reduce || duration.is_zero() {
        return (1.0, 0.0, false);
    }
    let t = (elapsed.as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0);
    let pos = ease_out_natural(t);
    let in_flight = elapsed < duration;

    // Cross-fade out once the bubble has landed AND the real Block::User exists.
    const HANDOFF_MS: f32 = 70.0;
    if !in_flight {
        if let Some(landed) = landed_elapsed {
            let fade_t = (landed.as_secs_f32() * 1000.0 / HANDOFF_MS).clamp(0.0, 1.0);
            let alpha = (1.0 - fade_t).clamp(0.0, 1.0);
            return (1.0, alpha, fade_t < 1.0);
        }
        // Hold softly at destination for up to 1.8s while waiting for cold connect.
        if elapsed < Duration::from_millis(1800) {
            return (1.0, 1.0, true);
        }
        return (1.0, 0.0, false);
    }

    // Smooth quick fade-in from 0.85 -> 1.0 as it lifts out of the composer.
    let alpha = (0.85 + 0.15 * (t * 4.0).clamp(0.0, 1.0)).clamp(0.0, 1.0);
    (pos, alpha, true)
}

/// Unclipped overlay that flies a newly submitted prompt bubble from `from_y`
/// (composer top) to `to_y` (transcript landing slot) in `chat-root` coordinates.
pub fn prompt_flight<E>(
    started_at: Instant,
    duration: Duration,
    landed_at: Option<Instant>,
    from_y: Pixels,
    to_y: Pixels,
    child: E,
) -> PromptFlightElement<E>
where
    E: IntoElement + 'static,
{
    PromptFlightElement {
        started_at,
        duration,
        landed_at,
        from_y,
        to_y,
        child: Some(child),
    }
}

pub struct PromptFlightElement<E> {
    started_at: Instant,
    duration: Duration,
    landed_at: Option<Instant>,
    from_y: Pixels,
    to_y: Pixels,
    child: Option<E>,
}

impl<E: IntoElement + 'static> IntoElement for PromptFlightElement<E> {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl<E: IntoElement + 'static> Element for PromptFlightElement<E> {
    type RequestLayoutState = (AnyElement, Pixels);
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let now = Instant::now();
        let elapsed = now.saturating_duration_since(self.started_at);
        let landed_elapsed = self
            .landed_at
            .map(|at| now.saturating_duration_since(at));
        let (pos, alpha, active) =
            prompt_flight_sample(elapsed, self.duration, landed_elapsed, reduced());
        if active {
            window.request_animation_frame();
        }
        let y = self.from_y + (self.to_y - self.from_y) * pos;
        let mut child = div()
            .w_full()
            .opacity(alpha)
            .child(self.child.take().expect("prompt_flight is laid out once"))
            .into_any_element();
        let layout = child.request_layout(window, cx);
        (layout, (child, y))
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_element_offset(point(px(0.), state.1), |window| {
            state.0.prepaint(window, cx)
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        state.0.paint(window, cx);
    }
}

pub struct LaunchRecoil<E> {
    triggered_at: Option<Instant>,
    amplitude: Pixels,
    duration: Duration,
    child: Option<E>,
}

impl<E: IntoElement + 'static> IntoElement for LaunchRecoil<E> {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl<E: IntoElement + 'static> Element for LaunchRecoil<E> {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut child = self
            .child
            .take()
            .expect("launch_recoil is laid out once")
            .into_any_element();
        let layout = child.request_layout(window, cx);
        (layout, child)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (dy, active) = match self.triggered_at {
            Some(at) => recoil_offset(
                Instant::now().saturating_duration_since(at),
                self.duration,
                self.amplitude,
                reduced(),
            ),
            None => (px(0.), false),
        };
        if active {
            window.request_animation_frame();
        }
        window.with_element_offset(point(px(0.), dy), |window| child.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        child.paint(window, cx);
    }
}

#[derive(Clone, Copy, Debug)]
struct PopInState {
    started: Instant,
}

fn pop_in_sample(elapsed: Duration, duration: Duration, reduce: bool) -> f32 {
    if reduce || duration.is_zero() {
        return 1.0;
    }
    let t = (elapsed.as_secs_f32() / duration.as_secs_f32()).clamp(0., 1.);
    ease_out_natural(t)
}

pub struct PopIn<E> {
    id: ElementId,
    duration: Duration,
    offset_y: Pixels,
    fill: bool,
    started_at: Option<Instant>,
    child: Option<E>,
}

impl<E: IntoElement + 'static> IntoElement for PopIn<E> {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl<E: IntoElement + 'static> Element for PopIn<E> {
    type RequestLayoutState = (AnyElement, f32);
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let global_id = global_id.expect("pop_in elements always have an id");
        let now = Instant::now();
        let started_at = self.started_at.unwrap_or(now);
        let duration = self.duration;
        let reduce = reduced();

        window.with_element_state(global_id, |state: Option<PopInState>, window| {
            let state = state.unwrap_or(PopInState {
                started: started_at,
            });
            let elapsed = now.saturating_duration_since(state.started);
            let progress = pop_in_sample(elapsed, duration, reduce);
            if !reduce && elapsed < duration {
                window.request_animation_frame();
            }

            let mut wrapper = div().opacity(progress);
            if self.fill {
                wrapper = wrapper.size_full().flex().flex_col().min_h_0();
            }
            let mut child = wrapper
                .child(self.child.take().expect("pop_in is laid out once"))
                .into_any_element();
            let layout = child.request_layout(window, cx);
            ((layout, (child, progress)), state)
        })
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let remaining = 1.0 - state.1;
        let offset = point(px(0.), self.offset_y * remaining);
        window.with_element_offset(offset, |window| state.0.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        state.0.paint(window, cx);
    }
}

/// Moves a subtree visually (and moves its hitboxes with it) without changing
/// the layout allocated to it. Callers provide their own sampled offset.
pub fn visual_offset<E>(offset: Point<Pixels>, child: E) -> VisualOffset<E>
where
    E: IntoElement + 'static,
{
    VisualOffset {
        offset,
        child: Some(child),
    }
}

pub struct VisualOffset<E> {
    offset: Point<Pixels>,
    child: Option<E>,
}

impl<E: IntoElement + 'static> IntoElement for VisualOffset<E> {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl<E: IntoElement + 'static> Element for VisualOffset<E> {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut child = self
            .child
            .take()
            .expect("visual offset is laid out once")
            .into_any_element();
        let layout = child.request_layout(window, cx);
        (layout, child)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_element_offset(self.offset, |window| child.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        child.paint(window, cx);
    }
}

pub struct Entrance<E> {
    id: ElementId,
    visible: bool,
    surface: Surface,
    fill: bool,
    started_at: Option<Instant>,
    child: Option<E>,
}

impl<E> Entrance<E> {
    /// Continue an entrance from the original user action after a remount.
    pub fn started_at(mut self, started_at: Instant) -> Self {
        self.started_at = Some(started_at);
        self
    }
}

impl<E: IntoElement + 'static> IntoElement for Entrance<E> {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl<E: IntoElement + 'static> Element for Entrance<E> {
    type RequestLayoutState = (AnyElement, f32);
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let global_id = global_id.expect("motion entrances always have an id");
        let visible = self.visible;
        let surface = self.surface;
        let now = Instant::now();
        let started_at = self.started_at.unwrap_or(now);
        let reduce = reduced();

        window.with_element_state(global_id, |state: Option<Transition>, window| {
            let mut state = state.unwrap_or_else(|| Transition::new(visible, started_at));
            let progress = state.sample(surface, now, reduce);
            if state.target != visible {
                state = Transition {
                    target: visible,
                    from: progress,
                    started: now,
                };
            }
            let progress = state.sample(surface, now, reduce);
            if state.running(surface, now, reduce) {
                window.request_animation_frame();
            }

            let mut wrapper = div().opacity(progress);
            if self.fill {
                wrapper = wrapper.size_full().flex().flex_col().min_h_0();
            }
            let mut child = wrapper
                .child(self.child.take().expect("motion entrance is laid out once"))
                .into_any_element();
            let layout = child.request_layout(window, cx);
            ((layout, (child, progress)), state)
        })
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let offset = self.surface.offset(state.1);
        window.with_element_offset(offset, |window| state.0.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        state.0.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transition_reverses_from_its_sampled_position() {
        let start = Instant::now();
        let opening = Transition::new(true, start);
        let halfway = start + Duration::from_millis(110);
        let from = opening.sample(Surface::Dialog, halfway, false);
        let closing = Transition {
            target: false,
            from,
            started: halfway,
        };
        let after_reverse = closing.sample(Surface::Dialog, halfway, false);

        assert!((from - after_reverse).abs() < f32::EPSILON);
        assert!(
            closing.sample(
                Surface::Dialog,
                halfway + Surface::Dialog.duration(false),
                false
            ) < 0.001
        );
    }

    #[test]
    fn reduced_motion_is_immediate() {
        let now = Instant::now();
        assert_eq!(
            Transition::new(true, now).sample(Surface::Dialog, now, true),
            1.
        );
        assert_eq!(
            Transition::new(false, now).sample(Surface::Dialog, now, true),
            0.
        );
    }

    #[test]
    fn remount_uses_the_original_action_start() {
        let action = Instant::now();
        let total = Surface::Popover.duration(true);
        let remount = action + total - Duration::from_millis(1);
        let original = Transition::new(true, action).sample(Surface::Popover, remount, false);
        let resumed = Transition::new(true, action).sample(Surface::Popover, remount, false);
        let replayed = Transition::new(true, remount).sample(Surface::Popover, remount, false);

        assert!(original > 0.999, "the original entrance is almost complete");
        assert!((original - resumed).abs() < f32::EPSILON);
        assert!(
            replayed < 0.001,
            "a remount must not restart from invisible"
        );
        assert_eq!(
            Transition::new(true, action).sample(
                Surface::Popover,
                action + total,
                false
            ),
            1.
        );
    }

    #[test]
    fn popovers_enter_from_their_anchor_edge() {
        assert!(Surface::popover(Corner::TopLeft).offset(0.).y < px(0.));
        assert!(Surface::popover(Corner::BottomRight).offset(0.).y > px(0.));
        assert!(Surface::submenu(true).offset(0.).x < px(0.));
        assert!(Surface::submenu(false).offset(0.).x > px(0.));
    }

    #[test]
    fn panel_width_transition_reverses_mid_flight_and_hits_endpoints() {
        let target = px(260.);
        let start = Instant::now();
        let opening = Transition::new(true, start);
        assert_eq!(target * opening.sample(Surface::LeftPanel, start, false), px(0.));

        let halfway = start + Duration::from_millis(95);
        let mid_progress = opening.sample(Surface::LeftPanel, halfway, false);
        assert!(mid_progress > 0. && mid_progress < 1.);

        let closing = Transition {
            target: false,
            from: mid_progress,
            started: halfway,
        };
        let at_reverse = closing.sample(Surface::LeftPanel, halfway, false);
        assert!((mid_progress - at_reverse).abs() < f32::EPSILON);

        let end = halfway + Surface::LeftPanel.duration(false);
        assert_eq!(target * closing.sample(Surface::LeftPanel, end, false), px(0.));
        assert_eq!(
            target * opening.sample(Surface::RightPanel, start + Surface::RightPanel.duration(true), false),
            target
        );
    }

    #[test]
    fn pop_in_honors_reduced_motion_and_eases_naturally() {
        let duration = Duration::from_millis(300);
        assert_eq!(pop_in_sample(Duration::ZERO, duration, true), 1.0);
        assert_eq!(pop_in_sample(Duration::ZERO, duration, false), 0.0);

        let mid = pop_in_sample(Duration::from_millis(120), duration, false);
        assert!(mid > 0.0 && mid < 1.0);
        assert!((mid - ease_out_natural(0.4)).abs() < 1e-5);

        assert_eq!(pop_in_sample(duration, duration, false), 1.0);
        assert_eq!(
            pop_in_sample(duration + Duration::from_millis(50), duration, false),
            1.0
        );
    }

    #[test]
    fn spring_converges_preserves_velocity_and_settles() {
        let start = Instant::now();
        let config = SpringConfig::panel();
        let mut spring = Spring::new(0.0, 1.0, start);

        // Advance 10 frames at 120 Hz (~83 ms)
        let mut t = start;
        let mut val = 0.0;
        let mut active = true;
        for _ in 0..10 {
            t += Duration::from_micros(8333);
            (val, active) = spring.step(config, t, false);
        }
        assert!(active);
        assert!(val > 0.2 && val < 0.95);
        assert!(spring.velocity > 0.0, "spring builds positive velocity");

        // Mid-flight reversal keeps momentum rather than snapping velocity to zero.
        let vel_before = spring.velocity;
        spring.set_target(0.0);
        t += Duration::from_micros(8333);
        let (after_rev, _) = spring.step(config, t, false);
        assert!(after_rev >= val - 0.02, "reversal decelerates smoothly");
        assert!(spring.velocity < vel_before);

        // Settles completely within ~600 ms so idle CPU drops to 0 frames.
        for _ in 0..80 {
            t += Duration::from_micros(8333);
            (val, active) = spring.step(config, t, false);
        }
        assert!(!active);
        assert_eq!(val, 0.0);
    }

    #[test]
    fn stagger_sample_waits_for_delay_then_eases_and_settles() {
        let delay = Duration::from_millis(40);
        let dur = Duration::from_millis(240);

        // Before delay: invisible and still animating.
        let (pos, alpha, active) = stagger_sample(Duration::from_millis(20), delay, dur, false);
        assert_eq!(pos, 0.0);
        assert_eq!(alpha, 0.0);
        assert!(active);

        // Mid-flight: smooth spring progress, alpha slightly ahead of position.
        let (pos, alpha, active) = stagger_sample(Duration::from_millis(120), delay, dur, false);
        assert!(active);
        assert!(pos > 0.2 && pos < 0.99, "mid pos: {pos}");
        assert!(alpha >= pos && alpha <= 1.0, "alpha leads slightly: {alpha} vs {pos}");

        // Settled: exact 1.0 and stops requesting frames.
        assert_eq!(
            stagger_sample(delay + dur, delay, dur, false),
            (1.0, 1.0, false)
        );

        // Reduced motion: immediate rest.
        assert_eq!(
            stagger_sample(Duration::ZERO, delay, dur, true),
            (1.0, 1.0, false)
        );
    }

    #[test]
    fn recoil_offset_peaks_then_returns_to_zero() {
        let dur = Duration::from_millis(220);
        let amp = px(3.5);
        assert_eq!(recoil_offset(Duration::ZERO, dur, amp, true), (px(0.), false));
        let (mid, active) = recoil_offset(Duration::from_millis(55), dur, amp, false);
        assert!(active && mid > px(1.0) && mid <= amp);
        assert_eq!(recoil_offset(dur, dur, amp, false), (px(0.), false));
    }

    #[test]
    fn prompt_flight_flies_holds_until_landed_and_hands_off() {
        let dur = Duration::from_millis(380);
        // Mid-flight: moving smoothly and visible.
        let (pos, alpha, active) =
            prompt_flight_sample(Duration::from_millis(140), dur, None, false);
        assert!(active && pos > 0.3 && pos < 0.99 && alpha >= 0.95);

        // Reached target before Block::User mounted: holds at destination.
        let (pos, alpha, active) =
            prompt_flight_sample(Duration::from_millis(450), dur, None, false);
        assert_eq!((pos, alpha, active), (1.0, 1.0, true));

        // Once landed and handoff completes: fades out and stops.
        let (pos, alpha, active) = prompt_flight_sample(
            Duration::from_millis(500),
            dur,
            Some(Duration::from_millis(80)),
            false,
        );
        assert_eq!((pos, alpha, active), (1.0, 0.0, false));

        // Reduced motion: immediate handoff.
        assert_eq!(
            prompt_flight_sample(Duration::ZERO, dur, None, true),
            (1.0, 0.0, false)
        );
    }

    #[test]
    fn cushion_curve_starts_calmer_than_steep_ease_out_and_caps_char_stagger() {
        let early = ease_cushion(0.15);
        assert!(early > 0.0 && early < ease_out_natural(0.15));
        assert_eq!(ease_cushion(0.0), 0.0);
        assert_eq!(ease_cushion(1.0), 1.0);
        assert_eq!(cascade_char_delay(0, 0), Duration::ZERO);
        assert_eq!(cascade_char_delay(3, 0), Duration::from_millis(15));
        assert_eq!(cascade_char_delay(20, 0), Duration::from_millis(35));
    }
}
