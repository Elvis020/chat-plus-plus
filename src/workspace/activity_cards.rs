//! Activity cards, shell/tool/thought blocks, kanban board, and changes card.
use super::chat::{COLUMN, duration, middle_truncate};
use super::ui::*;
use super::*;
use crate::{
    agent::{Kind, Status},
    icons::Glyph,
    model::ToolCall,
};
use gpui_component::{Icon, IconName, tooltip::Tooltip};

/// How much of a tool's output an opened tool call shows: the end, where results are.
const TOOL_OUTPUT_LINES: usize = 200;

/// How big an image a tool returned is drawn when its call is opened.
const TOOL_IMAGE: (f32, f32) = (180., 120.);

/// Agent thought updates often arrive as short lines separated by blank lines.
/// Empty lines are spacing, not another selectable update.
pub(super) fn thought_lines(text: &str) -> Vec<SharedString> {
    let lines = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| SharedString::from(line.to_string()))
        .collect::<Vec<_>>();
    if lines.is_empty() { vec![SharedString::default()] } else { lines }
}

/// Files a run changed, merged by path with summed line counts. Failed edit
/// attempts are left out because they changed nothing.
pub(super) fn run_edits(blocks: &[Block]) -> Vec<(PathBuf, usize, usize)> {
    let mut out: Vec<(PathBuf, usize, usize)> = Vec::new();
    for block in blocks {
        let Block::Tool(tool) = block else { continue };
        if tool.status == Status::Failed {
            continue;
        }
        for diff in &tool.diffs {
            let (adds, dels) = crate::model::count(diff.old.as_deref().unwrap_or(""), &diff.new);
            if let Some(entry) = out.iter_mut().find(|e| e.0 == diff.path) {
                entry.1 += adds;
                entry.2 += dels;
            } else {
                out.push((diff.path.clone(), adds, dels));
            }
        }
    }
    out
}

/// Look up the turn's duration for an activity run: live active work duration
/// while running, or the enclosing `TurnEnded` duration once finished.
pub(super) fn turn_duration_for_run(
    blocks: &[Block],
    end: usize,
    live: bool,
    live_worked_ms: Option<u64>,
) -> Option<u64> {
    if live {
        return live_worked_ms;
    }
    for block in blocks.get(end..).unwrap_or(&[]) {
        match block {
            Block::TurnEnded { worked_ms, .. } => return Some(*worked_ms),
            Block::User(_) => break,
            // A later run in the same turn carries the time instead, so the
            // total is not repeated on every run.
            Block::Tool(_) | Block::Thought(_) => break,
            _ => {}
        }
    }
    None
}

/// Largest estimated tool output token count in `blocks` when at or above `HEAVY_TOOL_OUTPUT_TOKENS`.
pub(super) fn heavy_tool_spike_tokens(blocks: &[Block]) -> Option<u64> {
    blocks
        .iter()
        .filter_map(|block| match block {
            Block::Tool(tool) => Some(crate::model::est_tokens_bytes(tool.output.len() as u64)),
            _ => None,
        })
        .filter(|&tokens| tokens >= crate::model::HEAVY_TOOL_OUTPUT_TOKENS)
        .max()
}

/// Quiet inline summary for an activity timeline: "3 steps · 12s" or "Running · 5s".
pub(super) fn action_card_summary(blocks: &[Block], live: bool, elapsed_ms: Option<u64>) -> String {
    if live {
        return match elapsed_ms {
            Some(ms) if ms >= 1000 => format!("Running · {}", duration(ms)),
            _ => "Running…".to_string(),
        };
    }
    let mut steps = 0usize;
    let mut thoughts = 0usize;
    let mut failed = 0usize;
    for block in blocks {
        match block {
            Block::Tool(tool) => {
                steps += 1;
                if tool.status == Status::Failed {
                    failed += 1;
                }
            }
            Block::Thought(_) => thoughts += 1,
            _ => {}
        }
    }
    let mut parts = Vec::new();
    if steps > 0 {
        parts.push(format!(
            "{steps} {}",
            if steps == 1 { "step" } else { "steps" }
        ));
    } else if thoughts > 0 {
        parts.push("Thought".to_string());
    } else {
        parts.push("Activity".to_string());
    }
    if failed > 0 {
        parts.push(format!("{failed} failed"));
    }
    if let Some(ms) = elapsed_ms
        && ms >= 1000
    {
        parts.push(duration(ms));
    }
    parts.join(" · ")
}

fn heavy_tool_pill(colors: Palette, id: SharedString, tokens: u64) -> Stateful<Div> {
    let formatted = super::side::compact_tokens_label(tokens);
    let tip = format!(
        "Heavy tool output (~{formatted} tokens) — remains in context on subsequent turns"
    );
    div()
        .id(id)
        .px(px(5.))
        .py(px(1.))
        .flex_shrink_0()
        .rounded(px(4.))
        .bg(rgb(colors.amber_tint))
        .font_family(mono())
        .text_size(px(crate::theme::scaled_mono(10.)))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(colors.amber))
        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
        .child(format!("{formatted} tok"))
}

/// A tool's output without the lines that are just an image, `![alt](<path>)`
/// or `![alt](path)` to a file here, and those images' paths in order.
pub(super) fn output_images(output: &str) -> (String, Vec<std::path::PathBuf>) {
    let mut pictures = Vec::new();
    let mut rest = Vec::new();
    for line in output.lines() {
        match image_line(line.trim()) {
            Some(path) => pictures.push(path),
            None => rest.push(line),
        }
    }
    if pictures.is_empty() {
        return (output.to_string(), pictures);
    }
    // Drop the blank lines left around where the images were.
    let text = rest.join("\n");
    let mut text = text.trim().to_string();
    while text.contains("\n\n\n") {
        text = text.replace("\n\n\n", "\n\n");
    }
    (text, pictures)
}

fn image_line(line: &str) -> Option<std::path::PathBuf> {
    let rest = line.strip_prefix("![")?;
    let (_, target) = rest.split_once("](")?;
    let target = target.strip_suffix(')')?;
    let target = target.strip_prefix('<').and_then(|t| t.strip_suffix('>')).unwrap_or(target);
    let target = target.strip_prefix("file://").unwrap_or(target);
    let path = std::path::PathBuf::from(target);
    (path.is_absolute() && path.is_file()).then_some(path)
}

impl Workspace {
    /// Semantic icon for each tool kind in the action timeline card.
    #[allow(dead_code)]
    fn tool_kind_icon(kind: Kind) -> Icon {
        match kind {
            Kind::Think => Glyph::Brain.into(),
            Kind::Read | Kind::Move => Glyph::FileText.into(),
            Kind::Search => IconName::Search.into(),
            Kind::Execute => Glyph::Terminal.into(),
            Kind::Edit => Glyph::Pencil.into(),
            Kind::Delete => IconName::Delete.into(),
            Kind::Fetch => IconName::Globe.into(),
            Kind::Other => Glyph::Plug.into(),
        }
    }

    /// Relative weights for proportional duration bars inside an action timeline card.
    #[cfg(test)]
    pub(super) fn tool_step_weights(blocks: &[Block]) -> Vec<u64> {
        blocks
            .iter()
            .map(|block| match block {
                Block::Tool(tool) => {
                    let output_weight = (tool.output.len() as u64 / 40).clamp(1, 20);
                    let kind_weight = match tool.kind {
                        Kind::Execute => 4,
                        Kind::Search | Kind::Fetch => 3,
                        Kind::Edit => 3,
                        _ => 2,
                    };
                    output_weight + kind_weight
                }
                Block::Thought(text) => (text.len() as u64 / 80).clamp(1, 10),
                _ => 1,
            })
            .collect()
    }

    pub(super) fn shell_block(
        &self,
        colors: Palette,
        thread_id: usize,
        block_idx: usize,
        shell: &crate::model::ShellExecution,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let key = (thread_id, block_idx);
        let has_output = !shell.output.trim().is_empty();
        let collapsed = self.open_tools.contains(&key);
        let show_output = has_output && !collapsed;
        let cwd_label = super::tilde(&shell.cwd);
        let cmd_tip = format!("$ {}\n{}", shell.command, cwd_label);
        let attach_tip = if !shell.attached_to_agent {
            "Detached from agent context · Click to attach to next prompt"
        } else if shell.consumed {
            "Already sent to agent · Click to re-attach"
        } else {
            "Attached to next prompt · Click to detach"
        };
        let attach_label = if !shell.attached_to_agent {
            "Detach"
        } else if shell.consumed {
            "Sent"
        } else {
            "Attached"
        };

        let status_badge: AnyElement = if shell.running {
            row()
                .gap(px(4.))
                .items_center()
                .flex_shrink_0()
                .child(spinner(colors))
                .child(
                    div()
                        .font_family(mono())
                        .text_size(px(crate::theme::scaled_mono(10.5)))
                        .text_color(rgb(colors.amber))
                        .child("Running…"),
                )
                .into_any_element()
        } else if let Some(code) = shell.exit_code {
            let ok = code == 0;
            div()
                .flex_shrink_0()
                .px(px(6.))
                .py(px(1.))
                .rounded(px(colors.corner(4.)))
                .bg(rgb(if ok { colors.green_tint } else { colors.red_tint }))
                .font_family(mono())
                .text_size(px(crate::theme::scaled_mono(10.5)))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(if ok { colors.green } else { colors.red }))
                .child(format!("exit {code}"))
                .into_any_element()
        } else {
            div()
                .flex_shrink_0()
                .px(px(6.))
                .py(px(1.))
                .rounded(px(colors.corner(4.)))
                .bg(rgb(colors.hover))
                .font_family(mono())
                .text_size(px(crate::theme::scaled_mono(10.5)))
                .text_color(rgb(colors.quiet))
                .child("stopped")
                .into_any_element()
        };

        let header = row()
            .id(SharedString::from(format!("shell-header-{thread_id}-{block_idx}")))
            .h(px(30.))
            .px_3()
            .gap_2()
            .items_center()
            .when(has_output, |s| {
                s.cursor_pointer()
                    .hover(|s| s.bg(Hsla::from(rgb(colors.hover)).opacity(0.5)))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if !s.open_tools.remove(&key) {
                            s.open_tools.insert(key);
                        }
                        cx.notify();
                    }))
            })
            .child(
                div()
                    .flex_shrink_0()
                    .font_family(mono())
                    .text_size(px(crate::theme::scaled_mono(11.5)))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(if shell.running { colors.amber } else { colors.green }))
                    .child("$"),
            )
            .child(
                div()
                    .id(SharedString::from(format!("shell-cmd-{thread_id}-{block_idx}")))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(mono())
                    .text_size(px(crate::theme::scaled_mono(11.5)))
                    .text_color(rgb(colors.text))
                    .tooltip(move |w, cx| Tooltip::new(cmd_tip.clone()).build(w, cx))
                    .child(shell.command.clone()),
            )
            .child(status_badge)
            .child(
                row()
                    .id(SharedString::from(format!("shell-attach-{thread_id}-{block_idx}")))
                    .debug_selector(move || format!("shell-attach-{block_idx}"))
                    .flex_shrink_0()
                    .h(px(20.))
                    .px(px(6.))
                    .items_center()
                    .rounded(px(colors.corner(4.)))
                    .border_1()
                    .border_color(rgb(if shell.attached_to_agent && !shell.consumed {
                        colors.green
                    } else {
                        colors.border
                    }))
                    .bg(rgb(if shell.attached_to_agent && !shell.consumed {
                        colors.green_tint
                    } else {
                        colors.chrome
                    }))
                    .font_family(mono())
                    .text_size(px(crate::theme::scaled_mono(10.)))
                    .text_color(rgb(if shell.attached_to_agent && !shell.consumed {
                        colors.green
                    } else {
                        colors.quiet
                    }))
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.85))
                    .tooltip(move |w, cx| Tooltip::new(attach_tip).build(w, cx))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        cx.stop_propagation();
                        if let Some(t) = s.current_thread_mut()
                            && let Some(Block::Shell(exec)) = t.blocks.get_mut(block_idx)
                        {
                            exec.attached_to_agent = !exec.attached_to_agent;
                            if exec.attached_to_agent {
                                exec.consumed = false;
                            }
                            t.invalidate_transcript();
                            s.save_soon(cx);
                            cx.notify();
                        }
                    }))
                    .child(attach_label),
            )
            .when(has_output, |s| {
                s.child(
                    icon(if show_output {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .size(px(11.5))
                    .text_color(rgb(colors.quiet))
                    .flex_shrink_0(),
                )
            });

        let mut card = col()
            .id(SharedString::from(format!("shell-block-{thread_id}-{block_idx}")))
            .debug_selector(move || format!("shell-block-{block_idx}"))
            .my(px(4.))
            .w_full()
            .rounded(px(colors.corner(4.)))
            .border_1()
            .border_color(rgb(colors.border))
            .bg(rgb(colors.panel))
            .overflow_hidden()
            .child(header);

        if show_output {
            let trimmed = shell.output.trim_end();
            let mut lines = trimmed.lines().map(super::syntax::expand_tabs).collect::<Vec<_>>();
            let hidden = lines.len().saturating_sub(TOOL_OUTPUT_LINES);
            lines.drain(..hidden);
            card = card.child(
                div()
                    .id(SharedString::from(format!("shell-output-{thread_id}-{block_idx}")))
                    .max_h(px(220.))
                    .overflow_scroll()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(rgb(colors.row_border))
                    .bg(rgb(colors.background))
                    .font_family(mono())
                    .text_size(px(crate::theme::mono_size()))
                    .line_height(relative(1.45))
                    .text_color(rgb(colors.muted))
                    .when(hidden > 0, |s| {
                        s.child(
                            div()
                                .text_color(rgb(colors.quiet))
                                .child(format!("… {hidden} earlier lines")),
                        )
                    })
                    .children(
                        lines
                            .into_iter()
                            .map(|l| div().whitespace_nowrap().min_h(px(4.)).child(l)),
                    ),
            );
        }
        card
    }

    /// Thought progress stays one flush-left row tall, showing the latest
    /// update with middle truncation so long thoughts never indent or clip the end.
    pub(super) fn thought_block(&self, colors: Palette, _thread: usize, _block: usize, text: &str, _cx: &mut Context<Self>) -> Div {
        let lines = thought_lines(text);
        let latest = lines.last().map(|s| s.as_ref()).unwrap_or("");
        let shown = middle_truncate(latest, 76);
        row()
            .h(px(24.))
            .px(px(8.))
            .gap(px(6.))
            .items_center()
            .text_size(px(crate::theme::scaled_ui(12.)))
            .text_color(rgb(colors.quiet))
            .child(one_line(shown, 18.).flex_1().min_w_0())
            .when(lines.len() > 1, |s| {
                s.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(crate::theme::scaled_ui(10.5)))
                        .text_color(Hsla::from(rgb(colors.quiet)).opacity(0.7))
                        .child(format!("{}", lines.len())),
                )
            })
    }

    /// Compact OpenCode status glyph for a tool step: ● running, ✓ done, ✗ failed, ○ pending.
    fn tool_status_glyph(colors: Palette, status: Status) -> AnyElement {
        match status {
            Status::Running => div()
                .flex_shrink_0()
                .font_family(mono())
                .text_size(px(crate::theme::scaled_mono(11.)))
                .text_color(rgb(colors.amber))
                .child("●")
                .into_any_element(),
            Status::Done => div()
                .flex_shrink_0()
                .font_family(mono())
                .text_size(px(crate::theme::scaled_mono(11.)))
                .text_color(rgb(colors.green))
                .child("✓")
                .into_any_element(),
            Status::Failed => div()
                .flex_shrink_0()
                .font_family(mono())
                .text_size(px(crate::theme::scaled_mono(11.)))
                .text_color(rgb(colors.red))
                .child("✗")
                .into_any_element(),
            Status::Pending => div()
                .flex_shrink_0()
                .font_family(mono())
                .text_size(px(crate::theme::scaled_mono(11.)))
                .text_color(rgb(colors.quiet))
                .child("○")
                .into_any_element(),
        }
    }

    /// One line per tool call: what ran, on what, and how it went. A call that
    /// edited files gets a line per file instead, each opening its diff.
    pub(super) fn tool_block(&self, window: &Window, colors: Palette, thread: usize, index: usize, tool: &ToolCall, cx: &mut Context<Self>) -> Div {
        if tool.diffs.is_empty()
            && let Some((badge, target)) = subagent_delegation(tool)
        {
            return self.delegation_card(colors, thread, index, tool, badge, target, &[], cx);
        }
        let verb = match tool.kind {
            Kind::Think => "Think",
            Kind::Read => "Read",
            Kind::Search => "Search",
            Kind::Execute => "Run",
            Kind::Edit => "Edit",
            Kind::Delete => "Delete",
            Kind::Move => "Move",
            Kind::Fetch => "Fetch",
            Kind::Other => "Tool",
        };
        if !tool.diffs.is_empty() {
            let mut lines = col().gap(px(2.));
            for (i, diff) in tool.diffs.iter().enumerate() {
                let (adds, dels) = crate::model::count(diff.old.as_deref().unwrap_or(""), &diff.new);
                let path = diff.path.clone();
                let (kind_icon, kind_tint) = super::file_kind::file_kind(&path);
                let file_mark = Icon::empty()
                    .path(kind_icon)
                    .size(px(12.5))
                    .text_color(rgb(kind_tint.color(colors)));
                lines = lines.child(
                    row()
                        .id(("edit", index * 1000 + i))
                        .h(px(24.))
                        .px(px(6.))
                        .gap(px(6.))
                        .rounded(px(colors.corner(4.)))
                        .font_family(mono())
                        .text_size(px(crate::theme::scaled_mono(11.5)))
                        .cursor_pointer()
                        .when(tool.status == Status::Running, |s| {
                            s.bg(Hsla::from(rgb(colors.hover)).opacity(0.45))
                        })
                        .hover(|s| s.bg(Hsla::from(rgb(colors.hover)).opacity(0.7)))
                        .child(Self::tool_status_glyph(colors, tool.status))
                        .child(div().text_color(rgb(colors.quiet)).child(match (tool.status, diff.old.is_some()) {
                            (Status::Pending, _) => "Wants to edit",
                            (Status::Failed, _) => "Didn't edit",
                            (_, false) => "Created",
                            _ => "Edited",
                        }))
                        .child(file_mark)
                        .child(self.path_label(window, colors, &diff.path, px(COLUMN - 250.)))
                        .when(adds > 0 || dels > 0, |s| {
                            s.child(
                                row()
                                    .flex_shrink_0()
                                    .gap(px(4.))
                                    .font_family(mono())
                                    .text_size(px(crate::theme::scaled_mono(11.)))
                                    .when(adds > 0, |s| s.child(div().text_color(rgb(colors.green)).child(format!("+{adds}"))))
                                    .when(dels > 0, |s| s.child(div().text_color(rgb(colors.red)).child(format!("-{dels}")))),
                            )
                        })
                        .on_mouse_down(MouseButton::Right, {
                            let path = path.clone();
                            cx.listener(move |s, e: &MouseDownEvent, window, cx| s.diff_menu(path.clone(), e.position, window, cx))
                        })
                        .on_click(cx.listener(move |s, _, _, cx| s.open(TabKind::Diff(path.clone()), cx))),
                );
            }
            return lines;
        }
        // Command output and the like: its last line says how the call went.
        // Images it returned are drawn, not shown as their markdown.
        let (output, pictures) = output_images(&tool.output);
        let output = output.trim_end();
        let detail = match output.lines().last().map(str::trim).filter(|l| !l.is_empty()) {
            Some(last) => last.to_string(),
            None if pictures.len() == 1 => "1 image".to_string(),
            None if !pictures.is_empty() => format!("{} images", pictures.len()),
            None => String::new(),
        };
        let key = (thread, index);
        let open = self.open_tools.contains(&key);
        let prose = tool.kind == Kind::Think;
        let read_path = (tool.kind == Kind::Read).then(|| tool.locations.first()).flatten();
        let group = SharedString::from(format!("tool-{thread}-{index}"));
        let line = row()
            .id(("tool", index))
            .group(group.clone())
            .h(px(24.))
            .px(px(6.))
            .gap(px(6.))
            .rounded(px(colors.corner(4.)))
            .font_family(mono())
            .text_size(px(crate::theme::scaled_mono(11.5)))
            .text_color(rgb(colors.muted))
            .cursor_pointer()
            .when(tool.status == Status::Running, |s| {
                s.bg(Hsla::from(rgb(colors.hover)).opacity(0.45))
            })
            .hover(|s| s.bg(Hsla::from(rgb(colors.hover)).opacity(0.7)))
            .when(open, |s| s.bg(Hsla::from(rgb(colors.hover)).opacity(0.7)))
            .child(Self::tool_status_glyph(colors, tool.status))
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(rgb(colors.quiet))
                    .child(verb),
            )
            .when_some(read_path, |s, path| {
                let (kind_icon, kind_tint) = super::file_kind::file_kind(path);
                s.child(
                    Icon::empty()
                        .path(kind_icon)
                        .size(px(12.5))
                        .text_color(rgb(kind_tint.color(colors))),
                )
            })
            .child(
                line_with_detail(
                    self.compact_title(&tool.title, 72),
                    (!detail.is_empty() && (open || tool.status == Status::Failed))
                        .then(|| (SharedString::from(detail), Hsla::from(rgb(colors.quiet)))),
                    18.,
                )
                .flex_1()
                .min_w_0()
                .font_family(mono())
                .text_size(px(crate::theme::scaled_mono(11.5)))
                .text_color(rgb(if open { colors.text } else { colors.muted })),
            )
            // The chevron shows on hover, and stays while the call is open.
            .child(
                div()
                    .flex_shrink_0()
                    .when(!open, |s| s.opacity(0.).group_hover(group, |s| s.opacity(1.)))
                    .child(icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }).size(px(11.5)).text_color(rgb(colors.quiet))),
            )
            .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                if !s.open_tools.remove(&key) {
                    s.open_tools.insert(key);
                    if !e.is_keyboard() {
                        let motion_id = s.next_motion_action();
                        s.tool_detail_motion.insert(key, motion_id);
                    }
                } else {
                    s.tool_detail_motion.remove(&key);
                }
                cx.notify();
            }));
        if !open {
            return div().child(line);
        }
        // Opened: the whole command, wrapped, and what it printed.
        let mut lines = output.lines().map(super::syntax::expand_tabs).collect::<Vec<_>>();
        let hidden = lines.len().saturating_sub(TOOL_OUTPUT_LINES);
        lines.drain(..hidden);
        let motion_id = self.tool_detail_motion.get(&key).copied();
        let surface =
            if motion_id.is_some_and(super::MotionAction::active) && !crate::motion::reduced() {
                crate::motion::Surface::Accordion
            } else {
                crate::motion::Surface::Instant
            };
        col().child(line).child(
            crate::motion::entrance(
                SharedString::from(format!(
                    "tool-detail-{thread}-{index}-{}",
                    motion_id.map_or(0, super::MotionAction::id)
                )),
                true,
                surface,
                col()
                    .mt_1()
                    .mb_2()
                    .ml(px(16.))
                    .rounded(px(colors.corner(4.)))
                    .border_1()
                    .border_color(rgb(colors.row_border))
                    .bg(rgb(colors.panel))
                    .overflow_hidden()
                    .child(
                        div()
                            .px_3()
                            .py_2()
                            .text_size(px(crate::theme::scaled_ui(11.5)))
                            .line_height(relative(1.5))
                            .when(!prose, |s| {
                                s.font_family(mono())
                                    .text_size(px(crate::theme::mono_size()))
                            })
                            .child(tool.title.clone()),
                    )
                    .when(!lines.is_empty(), |s| {
                        s.child(
                            div()
                                .id(("tool-output", index))
                                .max_h(px(260.))
                                .overflow_scroll()
                                .px_3()
                                .py_2()
                                .border_t_1()
                                .border_color(rgb(colors.row_border))
                                .font_family(mono())
                                .text_size(px(crate::theme::mono_size()))
                                .line_height(relative(1.5))
                                .text_color(rgb(colors.muted))
                                .when(hidden > 0, |s| {
                                    s.child(
                                        div()
                                            .text_color(rgb(colors.quiet))
                                            .child(format!("… {hidden} earlier lines")),
                                    )
                                })
                                .children(
                                    lines
                                        .into_iter()
                                        .map(|l| div().whitespace_nowrap().min_h(px(4.)).child(l)),
                                ),
                        )
                    })
                    .when(!pictures.is_empty(), |s| {
                        s.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_2()
                                .px_3()
                                .py_2()
                                .border_t_1()
                                .border_color(rgb(colors.row_border))
                                .children(pictures.into_iter().enumerate().map(|(n, path)| {
                                    let open = path.clone();
                                    div()
                                        .id(("tool-image", index * 100 + n))
                                        .w(px(TOOL_IMAGE.0))
                                        .h(px(TOOL_IMAGE.1))
                                        .rounded(px(colors.corner(4.)))
                                        .overflow_hidden()
                                        .border_1()
                                        .border_color(rgb(colors.border))
                                        .bg(rgb(colors.background))
                                        .cursor_pointer()
                                        .hover(|s| s.border_color(rgb(colors.quiet)))
                                        .tooltip({
                                            let tip = super::tilde(&path);
                                            move |w, cx| Tooltip::new(tip.clone()).build(w, cx)
                                        })
                                        .child(img(path).size_full().object_fit(ObjectFit::Contain))
                                        .on_click(cx.listener(move |s, _, _, cx| {
                                            s.open(TabKind::File(open.clone()), cx)
                                        }))
                                })),
                        )
                    }),
            )
            .started_at(
                motion_id.map_or_else(std::time::Instant::now, super::MotionAction::started_at),
            ),
        )
    }

    pub(super) fn working_header(&self, _colors: Palette, _ready: bool, _worked_ms: Option<u64>) -> Stateful<Div> {
        div().id("working-header")
    }

    /// One compact, clickable file chip: kind icon, name, and line counts.
    /// Opens the file's diff. Shared by the collapsed work row and the board.
    fn edit_chip(
        &self,
        colors: Palette,
        id: SharedString,
        path: &Path,
        adds: usize,
        dels: usize,
        full: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let open_path = path.to_path_buf();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_string)
            .unwrap_or_else(|| path.display().to_string());
        let tip = super::tilde(path);
        let (kind_icon, kind_tint) = super::file_kind::file_kind(path);
        row()
            .id(id)
            .h(px(22.))
            .px(px(7.))
            .gap(px(5.))
            .items_center()
            .flex_shrink_0()
            .rounded(px(colors.corner(6.)))
            .bg(rgb(colors.panel))
            .border_1()
            .border_color(rgb(colors.row_border))
            .font_family(mono())
            .text_size(px(crate::theme::scaled_mono(11.)))
            .cursor_pointer()
            .hover(|s| s.border_color(rgb(colors.border)).bg(rgb(colors.hover)))
            .active(|s| s.opacity(0.8))
            .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
            .on_click(cx.listener(move |s, _, _, cx| s.open(TabKind::Diff(open_path.clone()), cx)))
            .child(
                Icon::empty()
                    .path(kind_icon)
                    .size(px(12.))
                    .text_color(rgb(kind_tint.color(colors))),
            )
            .child(div().max_w(px(180.)).truncate().text_color(rgb(colors.text)).child(name))
            .when(full, |s| s.child(div().flex_1()))
            .when(adds > 0, |s| s.child(div().text_color(rgb(colors.green)).child(format!("+{adds}"))))
            .when(dels > 0, |s| s.child(div().text_color(rgb(colors.red)).child(format!("−{dels}"))))
    }

    /// A small quiet link that opens the Changes panel, for "+N more" overflow.
    fn more_changes_link(colors: Palette, id: SharedString, label: String, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id(id)
            .h(px(22.))
            .px(px(6.))
            .flex()
            .items_center()
            .flex_shrink_0()
            .rounded(px(colors.corner(6.)))
            .font_family(mono())
            .text_size(px(crate::theme::scaled_mono(10.5)))
            .text_color(rgb(colors.quiet))
            .cursor_pointer()
            .hover(|s| s.text_color(rgb(colors.text)).bg(rgb(colors.hover)))
            .active(|s| s.opacity(0.8))
            .tooltip(|w, cx| Tooltip::new("Open the Changes panel").build(w, cx))
            .on_click(cx.listener(|s, _, _, cx| {
                s.side = Side::Changes;
                s.set_side_open(true, true, cx);
            }))
            .child(label)
    }

    /// Format milliseconds as a compact `m:ss` clock (e.g. `0:04`, `2:15`).
    fn plan_clock(ms: u64) -> String {
        let secs = ms / 1000;
        format!("{}:{:02}", secs / 60, secs % 60)
    }

    /// The agent's plan as a structured Task Plan card (adapted from beautifului.dev):
    /// green check for done tasks, our preserved animated dot grid + sweeping shimmer
    /// text highlight for the active task, dashed hollow ring for upcoming tasks,
    /// status pill + elapsed clock header, step-progress footer, and a clickable
    /// folded summary bar once all steps finish.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn plan_checklist(
        &self,
        colors: Palette,
        thread_id: usize,
        plan_key: (usize, usize),
        key: &'static str,
        plan: &[(crate::agent::Step, String)],
        busy: bool,
        awaiting_user: bool,
        elapsed_ms: Option<u64>,
        cx: &mut Context<Self>,
    ) -> Div {
        use crate::agent::Step;

        let total = plan.len();
        let done = plan.iter().filter(|(s, _)| *s == Step::Done).count();
        let all_done = total > 0 && done == total;
        let step_word = if total == 1 { "step" } else { "steps" };

        // Once finished and not busy, fold into a single-line summary bar unless expanded.
        if all_done && !busy && !self.open_plans.contains(&plan_key) {
            let summary = match elapsed_ms.filter(|&ms| ms >= 1000) {
                Some(ms) => format!("Plan finished in {}", Self::plan_clock(ms)),
                None => "Plan finished".to_string(),
            };
            let fold_motion = self
                .plan_motion
                .get(&plan_key)
                .copied()
                .filter(|m| m.started_at().elapsed() < Duration::from_millis(550));
            let bar = col()
                .w_full()
                .rounded(px(colors.corner(10.)))
                .border_1()
                .border_color(rgb(colors.row_border))
                .bg(Hsla::from(rgb(colors.panel)).opacity(0.72))
                .overflow_hidden()
                .child(
                    row()
                        .id(SharedString::from(format!("{key}-fold-{}-{}", plan_key.0, plan_key.1)))
                        .w_full()
                        .px(px(14.))
                        .py(px(9.))
                        .gap(px(8.))
                        .items_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(Hsla::from(rgb(colors.hover)).opacity(0.45)))
                        .active(|s| s.opacity(0.85))
                        .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                            s.open_plans.insert(plan_key);
                            if !e.is_keyboard() {
                                let motion_id = s.next_motion_action();
                                s.plan_motion.insert(plan_key, motion_id);
                            } else {
                                s.plan_motion.remove(&plan_key);
                            }
                            s.transcript_summary_revision
                                .set(s.transcript_summary_revision.get().wrapping_add(1));
                            cx.notify();
                        }))
                        .child(
                            icon(IconName::CircleCheck)
                                .size(px(14.))
                                .text_color(rgb(colors.green))
                                .flex_shrink_0(),
                        )
                        .child(
                            div()
                                .text_size(px(crate::theme::scaled_ui(12.5)))
                                .font_weight(FontWeight::MEDIUM)
                                .child(crate::motion::cascade_text(
                                    SharedString::from(format!(
                                        "{key}-fold-title-{}-{}",
                                        plan_key.0, plan_key.1
                                    )),
                                    summary,
                                    rgb(colors.text).into(),
                                )),
                        )
                        .child(
                            div()
                                .font_family(mono())
                                .text_size(px(crate::theme::scaled_mono(11.)))
                                .text_color(rgb(colors.quiet))
                                .child(format!("· {total} {step_word}")),
                        )
                        .child(div().flex_1())
                        .child(
                            icon(IconName::ChevronDown)
                                .size(px(12.))
                                .text_color(rgb(colors.quiet))
                                .flex_shrink_0(),
                        ),
                );
            if let Some(motion) = fold_motion
                && !crate::motion::reduced()
            {
                return col().w_full().child(
                    crate::motion::stagger_in(
                        SharedString::from(format!(
                            "{key}-fold-enter-{}-{}-{}",
                            plan_key.0,
                            plan_key.1,
                            motion.id()
                        )),
                        Duration::ZERO,
                        Duration::from_millis(280),
                        point(px(0.), px(4.)),
                        bar,
                    )
                    .started_at(motion.started_at()),
                );
            }
            return bar;
        }

        let active_step_num = plan
            .iter()
            .position(|(s, _)| *s == Step::Doing)
            .map(|i| i + 1)
            .unwrap_or_else(|| (done + 1).min(total.max(1)));

        let status_badge: AnyElement = if busy && awaiting_user {
            div()
                .flex_shrink_0()
                .px(px(8.))
                .py(px(2.))
                .rounded_full()
                .bg(rgb(colors.amber_tint))
                .text_size(px(crate::theme::scaled_ui(11.)))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(colors.amber))
                .child("Waiting for you")
                .into_any_element()
        } else if busy {
            div()
                .flex_shrink_0()
                .px(px(8.))
                .py(px(2.))
                .rounded_full()
                .bg(rgb(colors.green_tint))
                .text_size(px(crate::theme::scaled_ui(11.)))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(colors.green))
                .child("Running")
                .into_any_element()
        } else if all_done {
            row()
                .flex_shrink_0()
                .gap(px(6.))
                .items_center()
                .child(
                    div()
                        .px(px(8.))
                        .py(px(2.))
                        .rounded_full()
                        .bg(rgb(colors.green_tint))
                        .text_size(px(crate::theme::scaled_ui(11.)))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(colors.green))
                        .child("Done"),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("{key}-collapse-{}-{}", plan_key.0, plan_key.1)))
                        .size(px(20.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(colors.corner(5.)))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(colors.hover)))
                        .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                            s.open_plans.remove(&plan_key);
                            if !e.is_keyboard() {
                                let motion_id = s.next_motion_action();
                                s.plan_motion.insert(plan_key, motion_id);
                            } else {
                                s.plan_motion.remove(&plan_key);
                            }
                            s.transcript_summary_revision
                                .set(s.transcript_summary_revision.get().wrapping_add(1));
                            cx.notify();
                        }))
                        .child(
                            icon(IconName::ChevronUp)
                                .size(px(12.))
                                .text_color(rgb(colors.quiet)),
                        ),
                )
                .into_any_element()
        } else {
            div()
                .flex_shrink_0()
                .font_family(mono())
                .text_size(px(crate::theme::scaled_mono(11.)))
                .text_color(rgb(colors.quiet))
                .child(format!("{done}/{total}"))
                .into_any_element()
        };

        let header = row()
            .w_full()
            .px(px(14.))
            .py(px(9.))
            .gap(px(8.))
            .items_center()
            .border_b_1()
            .border_color(rgb(colors.row_border))
            .child(
                div()
                    .text_size(px(crate::theme::scaled_ui(12.5)))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(colors.text))
                    .child("Task plan"),
            )
            .child(
                div()
                    .font_family(mono())
                    .text_size(px(crate::theme::scaled_mono(11.)))
                    .text_color(rgb(colors.quiet))
                    .child(if busy {
                        elapsed_ms
                            .map(Self::plan_clock)
                            .unwrap_or_else(|| format!("{total} {step_word}"))
                    } else {
                        format!("{total} {step_word}")
                    }),
            )
            .child(div().flex_1())
            .child(status_badge);

        let mut rows = col().w_full().px(px(14.)).py(px(6.));
        for (idx, (step, text)) in plan.iter().enumerate() {
            let is_active = *step == Step::Doing && busy;
            let mark: AnyElement = match step {
                Step::Done => icon(IconName::CircleCheck)
                    .size(px(14.))
                    .text_color(rgb(colors.green))
                    .into_any_element(),
                // Preserve our 2x2 animated dot grid for the in-progress task.
                Step::Doing if busy => working_dots(
                    (key, thread_id.saturating_mul(256).saturating_add(idx)),
                    colors.muted,
                ),
                // Upcoming (or stopped) step: dashed hollow ring.
                Step::Doing | Step::Todo => div()
                    .size(px(14.))
                    .rounded_full()
                    .border_1()
                    .border_dashed()
                    .border_color(rgb(colors.muted))
                    .into_any_element(),
            };
            let label: AnyElement = if is_active {
                shimmer_text(
                    (key, thread_id.saturating_mul(256).saturating_add(idx).saturating_add(100_000)),
                    text.clone(),
                    colors.quiet,
                    colors.text,
                )
            } else {
                let text_color = if *step == Step::Done {
                    colors.quiet
                } else {
                    colors.text
                };
                crate::motion::cascade_text(
                    SharedString::from(format!(
                        "{key}-todo-text-{}-{}-{idx}",
                        plan_key.0, plan_key.1
                    )),
                    text.clone(),
                    rgb(text_color).into(),
                )
                .into_any_element()
            };
            let step_row = row()
                .min_h(px(28.))
                .py(px(4.))
                .gap(px(12.))
                .items_center()
                .child(
                    div()
                        .w(px(16.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(mark),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(crate::theme::scaled_ui(13.)))
                        .line_height(px(19.))
                        .child(label),
                );
            let plan_unfold = self
                .plan_motion
                .get(&plan_key)
                .copied()
                .filter(|m| m.started_at().elapsed() < Duration::from_millis(900));
            if !crate::motion::reduced()
                && (plan_unfold.is_some() || busy)
            {
                let delay = Duration::from_millis((idx.min(8) as u64) * 32);
                let mut animated = crate::motion::stagger_in(
                    SharedString::from(format!(
                        "{key}-step-enter-{}-{}-{idx}-{}",
                        plan_key.0,
                        plan_key.1,
                        plan_unfold.map_or(0, super::MotionAction::id)
                    )),
                    delay,
                    Duration::from_millis(280),
                    point(px(0.), px(5.)),
                    step_row,
                );
                if let Some(motion) = plan_unfold {
                    animated = animated.started_at(motion.started_at());
                }
                rows = rows.child(animated);
            } else {
                rows = rows.child(step_row);
            }
        }

        let mut card = col()
            .w_full()
            .rounded(px(colors.corner(10.)))
            .border_1()
            .border_color(rgb(colors.row_border))
            .bg(Hsla::from(rgb(colors.panel)).opacity(0.72))
            .overflow_hidden()
            .child(header)
            .child(rows);

        if busy {
            let footer_note = if awaiting_user {
                format!("Paused on step {active_step_num}")
            } else {
                format!("Step {active_step_num} of {total}")
            };
            card = card.child(
                row()
                    .w_full()
                    .px(px(14.))
                    .py(px(7.))
                    .gap(px(8.))
                    .items_center()
                    .border_t_1()
                    .border_color(rgb(colors.row_border))
                    .bg(Hsla::from(rgb(colors.hover)).opacity(0.26))
                    .child(
                        div()
                            .font_family(mono())
                            .text_size(px(crate::theme::scaled_mono(11.)))
                            .text_color(rgb(colors.quiet))
                            .child(footer_note),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .id(SharedString::from(format!("{key}-stop-{}-{}", plan_key.0, plan_key.1)))
                            .flex_shrink_0()
                            .h(px(22.))
                            .px(px(9.))
                            .flex()
                            .items_center()
                            .rounded_full()
                            .border_1()
                            .border_color(rgb(colors.border))
                            .text_size(px(crate::theme::scaled_ui(11.)))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(colors.muted))
                            .cursor_pointer()
                            .hover(|s| {
                                s.text_color(rgb(colors.red))
                                    .border_color(Hsla::from(rgb(colors.red)).opacity(0.45))
                                    .bg(Hsla::from(rgb(colors.red_tint)).opacity(0.6))
                            })
                            .active(|s| s.opacity(0.8))
                            .on_click(cx.listener(|s, _, _, cx| {
                                cx.stop_propagation();
                                s.stop(cx);
                            }))
                            .child("Stop"),
                    ),
            );
        }

        card
    }

    /// "+N more" under a column. Clicking shows every card in this board.
    fn overflow_note(colors: Palette, key: (usize, usize), more: usize, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id(SharedString::from(format!("board-more-{}-{}-{more}", key.0, key.1)))
            .h(px(22.))
            .px(px(6.))
            .flex()
            .items_center()
            .rounded(px(colors.corner(6.)))
            .font_family(mono())
            .text_size(px(crate::theme::scaled_mono(10.5)))
            .text_color(rgb(colors.quiet))
            .cursor_pointer()
            .hover(|s| s.text_color(rgb(colors.text)).bg(rgb(colors.hover)))
            .active(|s| s.opacity(0.8))
            .on_click(cx.listener(move |s, _, _, cx| {
                s.open_boards.insert(key);
                s.transcript_summary_revision
                    .set(s.transcript_summary_revision.get().wrapping_add(1));
                cx.notify();
            }))
            .child(format!("+{more} more"))
            .into_any_element()
    }

    /// Borderless indented list of activity steps: inline file edit lines
    /// (`Edited <icon> file.rs +28 -65`), clickable tool rows, and quiet
    /// thought notes. While live, caps to the newest steps so the running step
    /// stays in view; clicking "+N more" reveals the full run.
    fn activity_timeline_feed(
        &self,
        window: &Window,
        colors: Palette,
        thread: &Thread,
        start: usize,
        end: usize,
        live: bool,
        summary_motion: Option<super::MotionAction>,
        cx: &mut Context<Self>,
    ) -> Div {
        let thread_id = thread.id;
        let slice = &thread.blocks[start..end];
        let board_key = (thread_id, start);
        let cap = if self.open_boards.contains(&board_key) {
            usize::MAX
        } else {
            24
        };

        let mut subagent_ids: std::collections::HashSet<&str> = std::collections::HashSet::new();
        for block in slice {
            if let Block::Tool(t) = block
                && t.diffs.is_empty()
                && subagent_delegation(t).is_some()
            {
                subagent_ids.insert(t.id.as_str());
            }
        }
        let mut children_by_parent: std::collections::HashMap<&str, Vec<&ToolCall>> =
            std::collections::HashMap::new();
        let mut indices: Vec<usize> = Vec::new();
        for (offset, block) in slice.iter().enumerate() {
            match block {
                Block::Tool(t) => {
                    if let Some(parent_id) = t
                        .subagent
                        .as_ref()
                        .and_then(|m| m.parent_id.as_deref())
                        .filter(|pid| subagent_ids.contains(*pid))
                    {
                        children_by_parent.entry(parent_id).or_default().push(t);
                    } else {
                        indices.push(start + offset);
                    }
                }
                Block::Thought(text) if !text.trim().is_empty() => indices.push(start + offset),
                _ => {}
            }
        }

        let total = indices.len();
        let hidden = total.saturating_sub(cap);
        let visible_indices: Vec<usize> = if hidden > 0 {
            if live {
                indices[total - cap..].to_vec()
            } else {
                indices[..cap].to_vec()
            }
        } else {
            indices
        };

        let mut feed = col()
            .w_full()
            .ml(px(7.))
            .pl(px(12.))
            .border_l_1()
            .border_color(Hsla::from(rgb(colors.border)).opacity(0.65))
            .gap(px(2.));
        if hidden > 0 && live {
            feed = feed.child(Self::overflow_note(colors, board_key, hidden, cx));
        }

        let reduced = crate::motion::reduced();
        let live_motion = live && !reduced;
        let live_burst_group = thread_id.wrapping_mul(100_003).wrapping_add(start);
        let cascade_motion = summary_motion
            .filter(|m| !reduced && m.started_at().elapsed() < Duration::from_millis(950));
        let mut row_slot: usize = 0;
        for index in visible_indices {
            let Some(block) = thread.blocks.get(index) else {
                continue;
            };
            match block {
                Block::Tool(tool) if !tool.diffs.is_empty() => {
                    for (diff_idx, diff) in tool.diffs.iter().enumerate() {
                        let (adds, dels) =
                            crate::model::count(diff.old.as_deref().unwrap_or(""), &diff.new);
                        let verb = if diff.old.is_none() { "Created" } else { "Edited" };
                        let (kind_icon, kind_tint) = super::file_kind::file_kind(&diff.path);
                        let name = diff
                            .path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .map(str::to_string)
                            .unwrap_or_else(|| super::tilde(&diff.path));
                        let tip = super::tilde(&diff.path);
                        let open_path = diff.path.clone();
                        let edit_row = row()
                            .id(SharedString::from(format!(
                                "tl-edit-{thread_id}-{index}-{diff_idx}"
                            )))
                            .h(px(24.))
                            .px(px(4.))
                            .gap(px(6.))
                            .items_center()
                            .rounded(px(colors.corner(4.)))
                            .cursor_pointer()
                            .hover(|s| s.bg(Hsla::from(rgb(colors.hover)).opacity(0.45)))
                            .active(|s| s.opacity(0.8))
                            .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.open(TabKind::Diff(open_path.clone()), cx)
                            }))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(crate::theme::scaled_ui(12.5)))
                                    .text_color(rgb(colors.muted))
                                    .child(verb),
                            )
                            .child(
                                Icon::empty()
                                    .path(kind_icon)
                                    .size(px(13.))
                                    .flex_shrink_0()
                                    .text_color(rgb(kind_tint.color(colors))),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(crate::theme::scaled_ui(12.5)))
                                    .text_color(rgb(colors.text))
                                    .child(name),
                            )
                            .when(adds > 0 || dels > 0, |s| {
                                s.child(stat(colors, adds as u32, dels as u32))
                            })
                            .when(tool.status == Status::Failed, |s| {
                                s.child(
                                    div()
                                        .flex_shrink_0()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded_full()
                                        .bg(rgb(colors.red_tint))
                                        .font_family(mono())
                                        .text_size(px(crate::theme::scaled_mono(10.)))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(colors.red))
                                        .child("failed"),
                                )
                            });
                        let slot = row_slot;
                        row_slot += 1;
                        feed = feed.child(if let Some(motion) = cascade_motion {
                            crate::motion::stagger_in(
                                SharedString::from(format!(
                                    "tl-edit-cascade-{thread_id}-{index}-{diff_idx}-{}",
                                    motion.id()
                                )),
                                Duration::from_millis((slot.min(8) as u64) * 32),
                                Duration::from_millis(280),
                                point(px(0.), px(5.)),
                                edit_row,
                            )
                            .started_at(motion.started_at())
                            .into_any_element()
                        } else if live_motion {
                            crate::motion::stagger_in(
                                SharedString::from(format!(
                                    "tl-edit-enter-{thread_id}-{index}-{diff_idx}"
                                )),
                                Duration::ZERO,
                                Duration::from_millis(280),
                                point(px(0.), px(5.)),
                                edit_row,
                            )
                            .live_burst(live_burst_group, 28, 6)
                            .into_any_element()
                        } else {
                            edit_row.into_any_element()
                        });
                    }
                }
                Block::Tool(tool) => {
                    let step = if tool.diffs.is_empty()
                        && let Some((badge, target)) = subagent_delegation(tool)
                    {
                        let children = children_by_parent
                            .get(tool.id.as_str())
                            .map(Vec::as_slice)
                            .unwrap_or(&[]);
                        self.delegation_card(
                            colors, thread_id, index, tool, badge, target, children, cx,
                        )
                    } else {
                        self.tool_timeline_step(window, colors, thread_id, index, tool, cx)
                    };
                    let slot = row_slot;
                    row_slot += 1;
                    feed = feed.child(if let Some(motion) = cascade_motion {
                        crate::motion::stagger_in(
                            SharedString::from(format!(
                                "tl-tool-cascade-{thread_id}-{index}-{}",
                                motion.id()
                            )),
                            Duration::from_millis((slot.min(8) as u64) * 32),
                            Duration::from_millis(280),
                            point(px(0.), px(5.)),
                            step,
                        )
                        .started_at(motion.started_at())
                        .into_any_element()
                    } else if live_motion {
                        crate::motion::stagger_in(
                            SharedString::from(format!("tl-tool-enter-{thread_id}-{index}")),
                            Duration::ZERO,
                            Duration::from_millis(280),
                            point(px(0.), px(5.)),
                            step,
                        )
                        .live_burst(live_burst_group, 28, 6)
                        .into_any_element()
                    } else {
                        step.into_any_element()
                    });
                }
                Block::Thought(text) => {
                    let lines = thought_lines(text);
                    let latest = lines.last().map(|s| s.as_ref()).unwrap_or("");
                    let thought_body: AnyElement = if live_motion {
                        crate::motion::cascade_text(
                            SharedString::from(format!("tl-thought-text-{thread_id}-{index}")),
                            latest.to_string(),
                            rgb(colors.quiet).into(),
                        )
                        .into_any_element()
                    } else {
                        div().child(latest.to_string()).into_any_element()
                    };
                    let step = row()
                        .h(px(22.))
                        .px(px(4.))
                        .gap(px(6.))
                        .items_center()
                        .text_size(px(crate::theme::scaled_ui(12.)))
                        .text_color(rgb(colors.quiet))
                        .child(div().flex_1().min_w_0().truncate().child(thought_body));
                    let slot = row_slot;
                    row_slot += 1;
                    feed = feed.child(if let Some(motion) = cascade_motion {
                        crate::motion::stagger_in(
                            SharedString::from(format!(
                                "tl-thought-cascade-{thread_id}-{index}-{}",
                                motion.id()
                            )),
                            Duration::from_millis((slot.min(8) as u64) * 32),
                            Duration::from_millis(280),
                            point(px(0.), px(4.)),
                            step,
                        )
                        .started_at(motion.started_at())
                        .into_any_element()
                    } else if live_motion {
                        crate::motion::stagger_in(
                            SharedString::from(format!("tl-thought-enter-{thread_id}-{index}")),
                            Duration::ZERO,
                            Duration::from_millis(280),
                            point(px(0.), px(4.)),
                            step,
                        )
                        .live_burst(live_burst_group, 28, 6)
                        .into_any_element()
                    } else {
                        step.into_any_element()
                    });
                }
                _ => {}
            }
        }

        if hidden > 0 && !live {
            feed = feed.child(Self::overflow_note(colors, board_key, hidden, cx));
        }

        feed
    }

    /// One borderless disclosure row per stretch of agent work: reads,
    /// thoughts, commands and file edits together. Collapsed, it is a single
    /// quiet line (plus edited file chips on finished runs). Expanded, clean
    /// indented step lines open right underneath without a heavy box border.
    pub(super) fn action_timeline_card(
        &self,
        window: &Window,
        colors: Palette,
        thread: &Thread,
        start: usize,
        end: usize,
        live: bool,
        collapsible: bool,
        expanded: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let thread_id = thread.id;
        let slice = &thread.blocks[start..end];
        let has_live_subagent = slice.iter().any(|b| {
            matches!(
                b,
                Block::Tool(t) if t.subagent.as_ref().is_some_and(|m| m.live)
            )
        });
        let expanded = expanded || has_live_subagent;
        let elapsed_ms =
            turn_duration_for_run(&thread.blocks, end, live, thread.active_turn_worked_ms());
        let edits = run_edits(slice);
        let (adds, dels) = edits.iter().fold((0, 0), |(a, d), e| (a + e.1, d + e.2));
        let heavy_tok = heavy_tool_spike_tokens(slice);
        let failed_count = slice
            .iter()
            .filter(|b| matches!(b, Block::Tool(t) if t.status == Status::Failed))
            .count();
        let turn_start = thread
            .blocks
            .iter()
            .rposition(|b| matches!(b, Block::User(_)))
            .map_or(0, |i| i + 1);
        let show_live_plan = live && !thread.plan.is_empty();
        let show_turn_plan = !live
            && !thread.plan.is_empty()
            && start >= turn_start
            && !thread.blocks[end..]
                .iter()
                .any(|b| matches!(b, Block::Thought(_) | Block::Tool(_)));
        let plan_counts = ((show_turn_plan || show_live_plan) && !thread.plan.is_empty()).then(|| {
            let total = thread.plan.len();
            let done = thread
                .plan
                .iter()
                .filter(|(s, _)| *s == crate::agent::Step::Done)
                .count();
            (done, total)
        });

        let header_label = if live {
            let (focus, _) = super::chat::live_turn_focus(
                thread.ready,
                thread.awaiting_user(),
                slice,
                &thread.plan,
                |title, max| self.compact_title(title, max),
            );
            focus
        } else {
            action_card_summary(slice, false, None)
        };
        let duration_label = elapsed_ms.filter(|&ms| ms >= 1000).map(duration);

        let mut header = row()
            .id(SharedString::from(format!("summary-{thread_id}-{start}")))
            .w_full()
            .h(px(26.))
            .px(px(4.))
            .gap(px(8.))
            .items_center()
            .rounded(px(colors.corner(5.)))
            .text_size(px(crate::theme::scaled_ui(12.5)))
            .text_color(rgb(if live || expanded { colors.muted } else { colors.quiet }))
            .when(live || has_live_subagent, |s| {
                s.child(pulsating_dot(
                    ("activity-live-dot", thread_id),
                    if live { colors.amber } else { colors.blue },
                ))
            })
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(crate::motion::cascade_text(
                        SharedString::from(format!(
                            "summary-label-{thread_id}-{start}-{}",
                            if live { "live" } else { "done" }
                        )),
                        header_label,
                        rgb(if live || expanded {
                            colors.muted
                        } else {
                            colors.quiet
                        })
                        .into(),
                    )),
            )
            .when_some(plan_counts, |s, (done, total)| {
                let label = if done == total {
                    format!("{done}/{total} done")
                } else {
                    format!("{done}/{total}")
                };
                s.child(
                    div()
                        .flex_shrink_0()
                        .font_family(mono())
                        .text_size(px(crate::theme::scaled_mono(11.)))
                        .text_color(rgb(if done == total {
                            colors.green
                        } else {
                            colors.quiet
                        }))
                        .child(label),
                )
            })
            .when_some(duration_label, |s, dur| {
                s.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(crate::theme::scaled_ui(12.)))
                        .text_color(rgb(colors.quiet))
                        .child(dur),
                )
            })
            .when(collapsible, |s| {
                s.child(
                    icon(if expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .size(px(11.5))
                    .text_color(rgb(colors.quiet))
                    .flex_shrink_0(),
                )
            })
            .when(!live && !edits.is_empty(), |s| {
                s.child(stat(colors, adds as u32, dels as u32))
            })
            .when(failed_count > 0, |s| {
                s.child(
                    div()
                        .flex_shrink_0()
                        .px(px(6.))
                        .py(px(1.))
                        .rounded_full()
                        .bg(rgb(colors.red_tint))
                        .font_family(mono())
                        .text_size(px(crate::theme::scaled_mono(10.)))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(colors.red))
                        .child(format!("{failed_count} failed")),
                )
            })
            .when_some(heavy_tok, |s, tok| {
                s.child(heavy_tool_pill(
                    colors,
                    SharedString::from(format!("heavy-tool-summary-{thread_id}-{start}")),
                    tok,
                ))
            })
            .when(live, |s| {
                s.child(div().flex_1())
                    .child(
                        div()
                            .id(SharedString::from(format!("activity-esc-{thread_id}-{start}")))
                            .flex_shrink_0()
                            .h(px(20.))
                            .px(px(5.))
                            .flex()
                            .items_center()
                            .rounded(px(colors.corner(5.)))
                            .font_family(mono())
                            .text_size(px(crate::theme::scaled_mono(10.5)))
                            .text_color(rgb(colors.quiet))
                            .cursor_pointer()
                            .hover(|s| {
                                s.text_color(rgb(colors.red))
                                    .bg(Hsla::from(rgb(colors.red_tint)).opacity(0.6))
                            })
                            .active(|s| s.opacity(0.8))
                            .on_click(cx.listener(|s, _, _, cx| {
                                cx.stop_propagation();
                                s.stop(cx);
                            }))
                            .child("esc to interrupt"),
                    )
            });

        if collapsible {
            header = header
                .cursor_pointer()
                .hover(|s| {
                    s.bg(Hsla::from(rgb(colors.hover)).opacity(0.45))
                        .text_color(rgb(colors.text))
                })
                .active(|s| s.opacity(0.8))
                .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                    let key = (thread_id, start);
                    if !s.open_summaries.remove(&key) {
                        s.open_summaries.insert(key);
                        if !e.is_keyboard() {
                            let motion_id = s.next_motion_action();
                            s.summary_detail_motion.insert(key, motion_id);
                        }
                    } else {
                        s.summary_detail_motion.remove(&key);
                    }
                    s.transcript_summary_revision
                        .set(s.transcript_summary_revision.get().wrapping_add(1));
                    cx.notify();
                }));
        }

        let live_checklist = show_live_plan.then(|| {
            self.plan_checklist(
                colors,
                thread_id,
                (thread_id, start),
                "activity-plan-step",
                &thread.plan,
                true,
                thread.awaiting_user(),
                elapsed_ms,
                cx,
            )
            .debug_selector(|| "chat-plan-toggle".into())
        });

        if !expanded {
            // Collapsed: on finished runs, keep edited file chips visible right under the line.
            const CHIPS: usize = 5;
            let chips = (!live && !edits.is_empty()).then(|| {
                let mut chips_row = row().pl(px(14.)).pt(px(2.)).gap(px(5.)).flex_wrap();
                let reduce = crate::motion::reduced();
                for (i, (path, a, d)) in edits.iter().take(CHIPS).enumerate() {
                    let chip = self.edit_chip(
                        colors,
                        SharedString::from(format!("work-chip-{thread_id}-{start}-{i}")),
                        path,
                        *a,
                        *d,
                        false,
                        cx,
                    );
                    if reduce {
                        chips_row = chips_row.child(chip);
                    } else {
                        chips_row = chips_row.child(crate::motion::stagger_in(
                            SharedString::from(format!("work-chip-enter-{thread_id}-{start}-{i}")),
                            Duration::from_millis(45 + (i as u64) * 28),
                            Duration::from_millis(280),
                            point(px(0.), px(4.)),
                            chip,
                        ));
                    }
                }
                if edits.len() > CHIPS {
                    let more = Self::more_changes_link(
                        colors,
                        SharedString::from(format!("work-chip-more-{thread_id}-{start}")),
                        format!("+{} more", edits.len() - CHIPS),
                        cx,
                    );
                    if reduce {
                        chips_row = chips_row.child(more);
                    } else {
                        chips_row = chips_row.child(crate::motion::stagger_in(
                            SharedString::from(format!("work-chip-more-enter-{thread_id}-{start}")),
                            Duration::from_millis(45 + (CHIPS as u64) * 28),
                            Duration::from_millis(280),
                            point(px(0.), px(4.)),
                            more,
                        ));
                    }
                }
                chips_row
            });
            let header_el: AnyElement = if !live && !crate::motion::reduced() {
                crate::motion::stagger_in(
                    SharedString::from(format!("summary-header-enter-{thread_id}-{start}")),
                    Duration::ZERO,
                    Duration::from_millis(280),
                    point(px(0.), px(4.)),
                    header,
                )
                .into_any_element()
            } else {
                header.into_any_element()
            };
            return col()
                .my(px(2.))
                .gap(px(4.))
                .children(live_checklist)
                .child(header_el)
                .children(chips);
        }

        let summary_key = (thread_id, start);
        let motion_id = self.summary_detail_motion.get(&summary_key).copied();
        let summary_motion = collapsible.then_some(motion_id).flatten();
        let feed = self.activity_timeline_feed(
            window,
            colors,
            thread,
            start,
            end,
            live,
            summary_motion,
            cx,
        );

        // While the turn runs, only the live group is bounded and follows its
        // newest step. When the turn ends it falls back to the normal list.
        let body = if live {
            self.live_activity.window(
                (thread_id, start),
                feed.into_any_element(),
                super::live_activity::max_height(window.viewport_size().height),
                super::live_activity::fade_color(&colors),
                crate::motion::reduced(),
            )
        } else if let Some(motion) = summary_motion
            && !crate::motion::reduced()
            && motion.started_at().elapsed() < Duration::from_millis(950)
        {
            let est_rows = (end.saturating_sub(start)).clamp(1, 14) as f32;
            let est_height = px((est_rows * 28.0 + 14.0).min(380.0));
            crate::motion::slide_height(
                SharedString::from(format!(
                    "timeline-drawer-{thread_id}-{start}-{}",
                    motion.id()
                )),
                true,
                est_height,
                crate::motion::Surface::Accordion,
                feed,
            )
            .started_at(motion.started_at())
            .into_any_element()
        } else {
            feed.into_any_element()
        };

        let checklist = live_checklist.or_else(|| {
            show_turn_plan.then(|| {
                self.plan_checklist(
                    colors,
                    thread_id,
                    (thread_id, start),
                    "activity-plan-step",
                    &thread.plan,
                    false,
                    false,
                    elapsed_ms,
                    cx,
                )
            })
        });

        col()
            .my(px(3.))
            .gap(px(4.))
            .children(checklist)
            .child(header)
            .child(body)
    }

    fn tool_timeline_step(
        &self,
        window: &Window,
        colors: Palette,
        thread: usize,
        index: usize,
        tool: &ToolCall,
        cx: &mut Context<Self>,
    ) -> Div {
        if !tool.diffs.is_empty() {
            return self.tool_block(window, colors, thread, index, tool, cx);
        }
        if let Some((badge, target)) = subagent_delegation(tool) {
            return self.delegation_card(colors, thread, index, tool, badge, target, &[], cx);
        }
        let (output, pictures) = output_images(&tool.output);
        let output = output.trim_end();
        let detail = match output
            .lines()
            .last()
            .map(str::trim)
            .filter(|l| !l.is_empty())
        {
            Some(last) => last.to_string(),
            None if pictures.len() == 1 => "1 image".to_string(),
            None if !pictures.is_empty() => format!("{} images", pictures.len()),
            None => String::new(),
        };
        let key = (thread, index);
        let open = self.open_tools.contains(&key);
        let prose = tool.kind == Kind::Think;
        let read_path = (tool.kind == Kind::Read)
            .then(|| tool.locations.first())
            .flatten();
        let verb = match (tool.kind, tool.status == Status::Running) {
            (Kind::Think, _) => "Thinking",
            (Kind::Read, true) => "Reading",
            (Kind::Read, false) => "Read",
            (Kind::Search, true) => "Searching",
            (Kind::Search, false) => "Searched",
            (Kind::Execute, true) => "Running",
            (Kind::Execute, false) => "Ran",
            (Kind::Edit, true) => "Editing",
            (Kind::Edit, false) => "Edited",
            (Kind::Delete, true) => "Deleting",
            (Kind::Delete, false) => "Deleted",
            (Kind::Move, true) => "Moving",
            (Kind::Move, false) => "Moved",
            (Kind::Fetch, true) => "Fetching",
            (Kind::Fetch, false) => "Fetched",
            (Kind::Other, true) => "Running",
            (Kind::Other, false) => "Ran",
        };

        let group = SharedString::from(format!("tool-{thread}-{index}"));
        let row_line = row()
            .id(("tool", index))
            .group(group.clone())
            .h(px(24.))
            .px(px(4.))
            .gap(px(6.))
            .rounded(px(colors.corner(4.)))
            .items_center()
            .text_size(px(crate::theme::scaled_ui(12.5)))
            .text_color(rgb(colors.muted))
            .cursor_pointer()
            .when(tool.status == Status::Running, |s| {
                s.bg(Hsla::from(rgb(colors.hover)).opacity(0.35))
            })
            .hover(|s| s.bg(Hsla::from(rgb(colors.hover)).opacity(0.5)))
            .when(open, |s| s.bg(Hsla::from(rgb(colors.hover)).opacity(0.5)))
            .when(matches!(tool.status, Status::Running | Status::Failed), |s| {
                s.child(Self::tool_status_glyph(colors, tool.status))
            })
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(rgb(if tool.status == Status::Running {
                        colors.text
                    } else if tool.status == Status::Failed {
                        colors.red
                    } else {
                        colors.muted
                    }))
                    .child(verb),
            )
            .when_some(read_path, |s, path| {
                let (kind_icon, kind_tint) = super::file_kind::file_kind(path);
                s.child(
                    Icon::empty()
                        .path(kind_icon)
                        .size(px(12.5))
                        .text_color(rgb(kind_tint.color(colors))),
                )
            })
            .child(
                line_with_detail(
                    self.compact_title(&tool.title, 72),
                    (!detail.is_empty() && (open || tool.status == Status::Failed))
                        .then(|| (SharedString::from(detail), Hsla::from(rgb(colors.quiet)))),
                    18.,
                )
                .flex_1()
                .min_w_0()
                .font_family(mono())
                .text_size(px(crate::theme::scaled_mono(11.5)))
                .text_color(rgb(if tool.status == Status::Failed {
                    colors.red
                } else if open || tool.status == Status::Running {
                    colors.text
                } else {
                    colors.muted
                })),
            )
            .when(tool.status == Status::Failed, |s| {
                s.child(
                    div()
                        .flex_shrink_0()
                        .px(px(6.))
                        .py(px(1.))
                        .rounded_full()
                        .bg(rgb(colors.red_tint))
                        .font_family(mono())
                        .text_size(px(crate::theme::scaled_mono(10.)))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(colors.red))
                        .child("failed"),
                )
            })
            .child(
                div()
                    .flex_shrink_0()
                    .when(!open, |s| s.opacity(0.).group_hover(group, |s| s.opacity(1.)))
                    .child(
                        icon(if open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .size(px(11.))
                        .text_color(rgb(colors.quiet)),
                    ),
            )
            .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                if !s.open_tools.remove(&key) {
                    s.open_tools.insert(key);
                    if !e.is_keyboard() {
                        let motion_id = s.next_motion_action();
                        s.tool_detail_motion.insert(key, motion_id);
                    }
                } else {
                    s.tool_detail_motion.remove(&key);
                }
                cx.notify();
            }));

        if !open {
            return div().child(row_line);
        }

        let mut lines = output
            .lines()
            .map(super::syntax::expand_tabs)
            .collect::<Vec<_>>();
        let hidden = lines.len().saturating_sub(TOOL_OUTPUT_LINES);
        lines.drain(..hidden);
        let motion_id = self.tool_detail_motion.get(&key).copied();
        let surface = if motion_id.is_some_and(super::MotionAction::active)
            && !crate::motion::reduced()
        {
            crate::motion::Surface::Accordion
        } else {
            crate::motion::Surface::Instant
        };

        col().child(row_line).child(crate::motion::entrance(
            SharedString::from(format!(
                "tool-detail-{thread}-{index}-{}",
                motion_id.map_or(0, super::MotionAction::id)
            )),
            true,
            surface,
            col()
                .mt_1()
                .mb_1()
                .ml(px(16.))
                .rounded(px(colors.corner(4.)))
                .border_1()
                .border_color(rgb(colors.row_border))
                .bg(rgb(colors.panel))
                .overflow_hidden()
                .child(
                    div()
                        .px_3()
                        .py_2()
                        .text_size(px(crate::theme::scaled_ui(11.5)))
                        .line_height(relative(1.5))
                        .when(!prose, |s| {
                            s.font_family(mono())
                                .text_size(px(crate::theme::mono_size()))
                        })
                        .child(tool.title.clone()),
                )
                .when(!lines.is_empty(), |s| {
                    s.child(
                        div()
                            .id(("tool-output", index))
                            .max_h(px(240.))
                            .overflow_scroll()
                            .px_3()
                            .py_2()
                            .border_t_1()
                            .border_color(rgb(colors.row_border))
                            .font_family(mono())
                            .text_size(px(crate::theme::mono_size()))
                            .line_height(relative(1.5))
                            .text_color(rgb(colors.muted))
                            .when(hidden > 0, |s| {
                                s.child(
                                    div()
                                        .text_color(rgb(colors.quiet))
                                        .child(format!("… {hidden} earlier lines")),
                                )
                            })
                            .children(
                                lines
                                    .into_iter()
                                    .map(|l| div().whitespace_nowrap().min_h(px(4.)).child(l)),
                            ),
                    )
                })
                .when(!pictures.is_empty(), |s| {
                    s.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .px_3()
                            .py_2()
                            .border_t_1()
                            .border_color(rgb(colors.row_border))
                            .children(pictures.into_iter().enumerate().map(|(n, path)| {
                                let open = path.clone();
                                div()
                                    .id(("tool-image", index * 100 + n))
                                    .w(px(TOOL_IMAGE.0))
                                    .h(px(TOOL_IMAGE.1))
                                    .rounded(px(colors.corner(4.)))
                                    .overflow_hidden()
                                    .border_1()
                                    .border_color(rgb(colors.border))
                                    .bg(rgb(colors.background))
                                    .cursor_pointer()
                                    .hover(|s| s.border_color(rgb(colors.quiet)))
                                    .tooltip({
                                        let tip = super::tilde(&path);
                                        move |w, cx| Tooltip::new(tip.clone()).build(w, cx)
                                    })
                                    .child(img(path).size_full().object_fit(ObjectFit::Contain))
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        s.open(TabKind::File(open.clone()), cx)
                                    }))
                            })),
                    )
                }),
        ))
    }

    /// Live expandable card for delegated subagent or companion worker calls.
    /// Auto-expands while running to show role, brief, live focus, nested tool
    /// calls/edits, and streamed output; collapses cleanly once finished.
    fn delegation_card(
        &self,
        colors: Palette,
        thread: usize,
        index: usize,
        tool: &ToolCall,
        badge: &'static str,
        target: String,
        children: &[&ToolCall],
        cx: &mut Context<Self>,
    ) -> Div {
        let key = (thread, index);
        let meta = tool.subagent.as_ref();
        let is_live = tool.status == Status::Running || meta.is_some_and(|m| m.live);
        let open = if is_live {
            !self.collapsed_live_tools.contains(&key)
        } else {
            self.open_tools.contains(&key)
        };
        let (output, pictures) = output_images(&tool.output);
        let output = output.trim();
        let hide_spawn_ack = is_live && output.contains("conversationId");
        let est_tokens = if output.is_empty() || hide_spawn_ack {
            0
        } else {
            crate::model::est_tokens_bytes(output.len() as u64)
        };
        let effective_status = if is_live {
            Status::Running
        } else {
            tool.status
        };
        let status_text = match effective_status {
            Status::Running => "running",
            Status::Pending => "pending",
            Status::Failed => "failed",
            Status::Done => "done",
        };
        let accent = match effective_status {
            Status::Running => colors.blue,
            Status::Failed => colors.red,
            Status::Pending => colors.amber,
            Status::Done => colors.muted,
        };
        let tailed_steps = meta.map(|m| m.steps.as_slice()).unwrap_or(&[]);
        let total_steps = children.len() + tailed_steps.len();
        let elapsed_label = meta.and_then(|m| Some((m.started_at?, m.finished_at))).and_then(|(start_ms, finished_at)| {
            let end_ms = if is_live {
                crate::model::now_ms()
            } else {
                finished_at.unwrap_or_else(crate::model::now_ms)
            };
            let ms = end_ms.saturating_sub(start_ms) as u64;
            (ms >= 1000).then(|| duration(ms))
        });

        let group = SharedString::from(format!("delegation-{thread}-{index}"));
        let header = row()
            .id(("delegation", index))
            .group(group.clone())
            .h(px(30.))
            .px(px(8.))
            .gap(px(7.))
            .items_center()
            .cursor_pointer()
            .hover(|s| s.bg(Hsla::from(rgb(colors.hover)).opacity(0.45)))
            .when(open, |s| s.bg(Hsla::from(rgb(colors.hover)).opacity(0.35)))
            .child(if is_live {
                pulsating_dot(("subagent-live-dot", index), colors.blue).into_any_element()
            } else {
                Self::tool_status_glyph(colors, effective_status)
            })
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(5.))
                    .py(px(1.))
                    .rounded(px(colors.corner(3.)))
                    .border_1()
                    .border_color(Hsla::from(rgb(accent)).opacity(0.35))
                    .bg(Hsla::from(rgb(accent)).opacity(0.10))
                    .font_family(mono())
                    .text_size(px(crate::theme::scaled_mono(10.)))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(accent))
                    .child(badge),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(crate::theme::scaled_ui(12.)))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(if effective_status == Status::Failed {
                        colors.red
                    } else {
                        colors.text
                    }))
                    .child(target),
            )
            .when(total_steps > 0, |s| {
                s.child(
                    div()
                        .flex_shrink_0()
                        .font_family(mono())
                        .text_size(px(crate::theme::scaled_mono(10.5)))
                        .text_color(rgb(colors.quiet))
                        .child(format!(
                            "{total_steps} step{}",
                            if total_steps == 1 { "" } else { "s" }
                        )),
                )
            })
            .when_some(elapsed_label, |s, elapsed| {
                s.child(
                    div()
                        .flex_shrink_0()
                        .font_family(mono())
                        .text_size(px(crate::theme::scaled_mono(10.5)))
                        .text_color(rgb(colors.quiet))
                        .child(elapsed),
                )
            })
            .when(est_tokens > 0, |s| {
                let label = if est_tokens >= 1000 {
                    format!("{:.1}k tok", est_tokens as f64 / 1000.0)
                } else {
                    format!("{est_tokens} tok")
                };
                s.child(
                    div()
                        .flex_shrink_0()
                        .font_family(mono())
                        .text_size(px(crate::theme::scaled_mono(10.5)))
                        .text_color(rgb(colors.quiet))
                        .child(label),
                )
            })
            .child(
                div()
                    .flex_shrink_0()
                    .font_family(mono())
                    .text_size(px(crate::theme::scaled_mono(10.5)))
                    .text_color(rgb(accent))
                    .child(status_text),
            )
            .child(
                icon(if open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .size(px(11.5))
                .text_color(rgb(colors.quiet)),
            )
            .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                if is_live {
                    if !s.collapsed_live_tools.remove(&key) {
                        s.collapsed_live_tools.insert(key);
                    }
                } else if !s.open_tools.remove(&key) {
                    s.open_tools.insert(key);
                    if !e.is_keyboard() {
                        let motion_id = s.next_motion_action();
                        s.tool_detail_motion.insert(key, motion_id);
                    }
                } else {
                    s.tool_detail_motion.remove(&key);
                }
                cx.notify();
            }));

        let mut shell = col()
            .my(px(3.))
            .rounded(px(colors.corner(7.)))
            .border_1()
            .border_color(if is_live {
                Hsla::from(rgb(colors.blue)).opacity(0.65)
            } else {
                rgb(colors.row_border).into()
            })
            .bg(rgb(colors.panel))
            .overflow_hidden()
            .child(header);

        if !open {
            return shell;
        }

        let mut body_lines = if hide_spawn_ack {
            Vec::new()
        } else {
            output
                .lines()
                .map(super::syntax::expand_tabs)
                .collect::<Vec<_>>()
        };
        let hidden = body_lines.len().saturating_sub(TOOL_OUTPUT_LINES);
        body_lines.drain(..hidden);
        let motion_id = self.tool_detail_motion.get(&key).copied();
        let surface =
            if motion_id.is_some_and(super::MotionAction::active) && !crate::motion::reduced() {
                crate::motion::Surface::Accordion
            } else {
                crate::motion::Surface::Instant
            };

        let brief_text = meta
            .and_then(|m| m.prompt.as_deref())
            .map(|p| {
                let compact = p.lines().take(4).collect::<Vec<_>>().join(" ");
                if compact.chars().count() > 260 {
                    compact.chars().take(259).collect::<String>() + "…"
                } else {
                    compact
                }
            })
            .unwrap_or_else(|| tool.title.clone());

        let live_focus = is_live
            .then(|| meta.and_then(|m| m.focus.as_deref()))
            .flatten();

        // Build unified nested step rows (from ACP child ToolCalls + tailed Antigravity steps).
        let mut step_rows: Vec<(Status, &'static str, String, Option<(usize, usize)>)> = Vec::new();
        for child in children {
            let verb = match child.kind {
                Kind::Read => "Read",
                Kind::Edit => "Edit",
                Kind::Search => "Search",
                Kind::Execute => "Run",
                Kind::Delete => "Delete",
                Kind::Move => "Move",
                Kind::Fetch => "Fetch",
                Kind::Think => "Think",
                Kind::Other => "Tool",
            };
            if !child.diffs.is_empty() {
                for diff in &child.diffs {
                    let (a, d) =
                        crate::model::count(diff.old.as_deref().unwrap_or(""), &diff.new);
                    let name = crate::model::folder_name(&diff.path);
                    step_rows.push((
                        child.status,
                        if diff.old.is_some() { "Edit" } else { "Create" },
                        name,
                        Some((a, d)),
                    ));
                }
            } else {
                let label = if child.title.trim().is_empty() {
                    verb.to_string()
                } else {
                    self.compact_title(&child.title, 76)
                };
                step_rows.push((child.status, verb, label, None));
            }
        }
        for step in tailed_steps {
            let verb = match step.kind {
                Kind::Read => "Read",
                Kind::Edit => "Edit",
                Kind::Search => "Search",
                Kind::Execute => "Run",
                Kind::Delete => "Delete",
                Kind::Move => "Move",
                Kind::Fetch => "Fetch",
                Kind::Think => "Think",
                Kind::Other => "Step",
            };
            step_rows.push((step.status, verb, step.label.clone(), None));
        }

        const MAX_SUBAGENT_STEPS: usize = 8;
        let hidden_steps = step_rows.len().saturating_sub(MAX_SUBAGENT_STEPS);
        if hidden_steps > 0 {
            step_rows.drain(..hidden_steps);
        }

        let detail = col()
            .border_t_1()
            .border_color(rgb(colors.row_border))
            .px_3()
            .py_2()
            .gap(px(8.))
            .when_some(live_focus, |s, focus| {
                s.child(
                    row()
                        .gap(px(6.))
                        .items_center()
                        .px(px(8.))
                        .py(px(4.))
                        .rounded(px(colors.corner(5.)))
                        .bg(Hsla::from(rgb(colors.blue_tint)).opacity(0.4))
                        .text_size(px(crate::theme::scaled_ui(11.5)))
                        .text_color(rgb(colors.blue))
                        .child(icon(Glyph::Sparkle).size(px(11.)))
                        .child(div().min_w_0().truncate().child(focus.to_string())),
                )
            })
            .child(
                col()
                    .gap(px(2.))
                    .child(
                        div()
                            .font_family(mono())
                            .text_size(px(crate::theme::scaled_mono(9.5)))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(colors.quiet))
                            .child("TASK"),
                    )
                    .child(
                        div()
                            .text_size(px(crate::theme::scaled_ui(12.)))
                            .line_height(relative(1.45))
                            .text_color(rgb(colors.text))
                            .child(brief_text),
                    ),
            )
            .when(!step_rows.is_empty(), |s| {
                let mut steps_col = col()
                    .gap(px(3.))
                    .pl(px(8.))
                    .border_l_1()
                    .border_color(Hsla::from(rgb(colors.border)).opacity(0.65));
                if hidden_steps > 0 {
                    steps_col = steps_col.child(
                        div()
                            .font_family(mono())
                            .text_size(px(crate::theme::scaled_mono(10.)))
                            .text_color(rgb(colors.quiet))
                            .child(format!(
                                "+{hidden_steps} earlier step{}",
                                if hidden_steps == 1 { "" } else { "s" }
                            )),
                    );
                }
                for (st, verb, label, diff_stat) in step_rows {
                    steps_col = steps_col.child(
                        row()
                            .gap(px(6.))
                            .items_center()
                            .h(px(20.))
                            .child(Self::tool_status_glyph(colors, st))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .font_family(mono())
                                    .text_size(px(crate::theme::scaled_mono(10.5)))
                                    .text_color(rgb(colors.quiet))
                                    .child(verb),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(crate::theme::scaled_ui(11.5)))
                                    .text_color(rgb(if st == Status::Failed {
                                        colors.red
                                    } else {
                                        colors.text
                                    }))
                                    .child(label),
                            )
                            .when_some(diff_stat, |r, (a, d)| {
                                r.when(a > 0 || d > 0, |r| {
                                    r.child(stat(colors, a as u32, d as u32))
                                })
                            }),
                    );
                }
                s.child(
                    col()
                        .gap(px(3.))
                        .child(
                            div()
                                .font_family(mono())
                                .text_size(px(crate::theme::scaled_mono(9.5)))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(colors.quiet))
                                .child("ACTIVITY"),
                        )
                        .child(steps_col),
                )
            })
            .when(!body_lines.is_empty(), |s| {
                s.child(
                    col()
                        .gap(px(2.))
                        .child(
                            div()
                                .font_family(mono())
                                .text_size(px(crate::theme::scaled_mono(9.5)))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(colors.quiet))
                                .child(if hidden > 0 {
                                    format!("SUMMARY (showing last {} lines)", body_lines.len())
                                } else {
                                    "SUMMARY".to_string()
                                }),
                        )
                        .child(
                            div()
                                .font_family(mono())
                                .text_size(px(crate::theme::mono_size()))
                                .line_height(relative(1.45))
                                .text_color(rgb(colors.muted))
                                .child(body_lines.join("\n")),
                        ),
                )
            })
            .when(
                body_lines.is_empty() && pictures.is_empty() && total_steps == 0 && live_focus.is_none(),
                |s| {
                    s.child(
                        div()
                            .text_size(px(crate::theme::scaled_ui(11.5)))
                            .text_color(rgb(colors.quiet))
                            .child(match effective_status {
                                Status::Running => "Sub-agent is working…",
                                Status::Pending => "Queued to run…",
                                _ => "No summary returned.",
                            }),
                    )
                },
            );

        shell = shell.child(crate::motion::entrance(
            SharedString::from(format!(
                "delegation-detail-{thread}-{index}-{}",
                motion_id.map_or(0, super::MotionAction::id)
            )),
            true,
            surface,
            detail,
        ));
        shell
    }

    /// What a finished turn left behind, with the way into reviewing it.
    pub(super) fn changes_card(&self, colors: Palette, files: usize, adds: usize, dels: usize, cx: &mut Context<Self>) -> Div {
        card(colors).rounded(px(colors.corner(10.))).mt_2().child(
            row()
                .h(px(36.))
                .pl_3()
                .pr_2()
                .gap_2()
                .child(icon(Glyph::FileDiff).text_color(rgb(colors.amber)))
                .child(div().font_weight(FontWeight::MEDIUM).child(format!("{files} file{} changed", if files == 1 { "" } else { "s" })))
                .child(stat(colors, adds as u32, dels as u32))
                .child(div().flex_1())
                .child(
                    row()
                        .id("review-changes")
                        .h(px(24.))
                        .px(px(8.))
                        .rounded(px(colors.corner(6.)))
                        .border_1()
                        .border_color(rgb(colors.border))
                        .text_size(px(crate::theme::scaled_ui(12.)))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(colors.hover)))
                        .active(|s| s.opacity(0.8))
                        .child("Review changes")
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.side = Side::Changes;
                            s.set_side_open(true, true, cx);
                        })),
                ),
        )
    }
}

/// Detect delegated subagent or companion worker calls from a `ToolCall`.
/// Returns `(badge_label, concise_target)`.
fn subagent_delegation(tool: &ToolCall) -> Option<(&'static str, String)> {
    let raw = tool.title.trim();
    let lower = raw.to_ascii_lowercase();

    let (badge, prefix_end) = if let Some(pos) = lower.find("delegate_companion_edit") {
        ("Companion", pos + "delegate_companion_edit".len())
    } else if let Some(pos) = lower.find("invoke_subagent") {
        ("Subagent", pos + "invoke_subagent".len())
    } else if let Some(pos) = lower.find("spawn_subagent") {
        ("Subagent", pos + "spawn_subagent".len())
    } else if let Some(pos) = lower.find("call_subagent") {
        ("Subagent", pos + "call_subagent".len())
    } else if let Some(pos) = lower.find("spawn_agent") {
        ("Subagent", pos + "spawn_agent".len())
    } else if let Some(pos) = lower.find("wait_agent") {
        ("Subagent", pos + "wait_agent".len())
    } else if lower.starts_with("subagent:")
        || lower.starts_with("subagent ")
        || lower.starts_with("sub-agent:")
        || lower.starts_with("sub-agent ")
    {
        let sep = raw.find([':', ' ']).unwrap_or(raw.len());
        ("Subagent", sep + 1)
    } else if lower.starts_with("agent(") || lower.starts_with("agent:") {
        ("Subagent", 6)
    } else if lower.starts_with("task(") || lower.starts_with("task:") {
        ("Subagent", 5)
    } else if tool.subagent.as_ref().is_some_and(|m| {
        m.role.is_some() || m.agent_id.is_some() || !m.steps.is_empty()
    }) {
        ("Subagent", 0)
    } else {
        return None;
    };

    if let Some(role) = tool
        .subagent
        .as_ref()
        .and_then(|m| m.role.as_deref())
        .map(str::trim)
        .filter(|r| !r.is_empty())
    {
        let mut s = role.lines().next().unwrap_or(role).trim().to_string();
        if s.chars().count() > 72 {
            s = s.chars().take(71).collect::<String>() + "…";
        }
        return Some((badge, s));
    }

    let rest = raw
        .get(prefix_end..)
        .unwrap_or("")
        .trim_start_matches([':', '-', ' ', '(', '·'])
        .trim_end_matches(')')
        .trim();
    let target = if rest.is_empty() {
        if badge == "Companion" {
            "Companion repo edit".to_string()
        } else {
            "Delegated task".to_string()
        }
    } else {
        let first_line = rest.lines().next().unwrap_or(rest).trim();
        let mut s = first_line.to_string();
        if s.chars().count() > 72 {
            s = s.chars().take(71).collect::<String>() + "…";
        }
        s
    };
    Some((badge, target))
}

#[cfg(test)]
mod delegation_tests {
    use super::subagent_delegation;
    use crate::agent::{Kind, Status};
    use crate::model::ToolCall;

    fn tool(title: &str) -> ToolCall {
        ToolCall {
            id: "t1".into(),
            title: title.into(),
            kind: Kind::Other,
            status: Status::Done,
            diffs: vec![],
            output: String::new(),
            locations: vec![],
            subagent: None,
        }
    }

    #[test]
    fn detects_companion_and_subagent_calls() {
        assert_eq!(
            subagent_delegation(&tool("delegate_companion_edit: fix icon cache in mobile")),
            Some(("Companion", "fix icon cache in mobile".to_string()))
        );
        assert_eq!(
            subagent_delegation(&tool("invoke_subagent(Codebase Researcher)")),
            Some(("Subagent", "Codebase Researcher".to_string()))
        );
        assert_eq!(
            subagent_delegation(&tool("Task: audit sidebar scroll behavior")),
            Some(("Subagent", "audit sidebar scroll behavior".to_string()))
        );
        assert_eq!(
            subagent_delegation(&tool("Agent: build Phase 2 migrations")),
            Some(("Subagent", "build Phase 2 migrations".to_string()))
        );
        assert_eq!(
            subagent_delegation(&tool("spawn_agent(Phase 2 Worker)")),
            Some(("Subagent", "Phase 2 Worker".to_string()))
        );
        let mut with_role = tool("invoke_subagent");
        with_role.subagent = Some(crate::model::SubagentMeta {
            role: Some("D1 Migration Builder".to_string()),
            ..Default::default()
        });
        assert_eq!(
            subagent_delegation(&with_role),
            Some(("Subagent", "D1 Migration Builder".to_string()))
        );
        assert_eq!(subagent_delegation(&tool("read src/main.rs")), None);
        assert_eq!(subagent_delegation(&tool("cargo test --lib")), None);
    }
}
