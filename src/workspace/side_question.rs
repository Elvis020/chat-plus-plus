//! Ephemeral Split-Chat Side-Questions (`/btw`): ask quick read-only questions
//! alongside an active thread without polluting its context window or interrupting
//! a running turn. Enforces a 3-turn cap, read-only guard, and ~1.5k-token seed.

use super::ui::*;
use super::*;
use crate::agent::{Command, Event, Kind};
use crate::icons::Glyph;
use crate::model::{Block, Message, Session};
use gpui_component::{IconName, input::{Input, InputEvent, InputState}, tooltip::Tooltip};

/// Hard cap on turns per ephemeral side-question (1 initial + 2 follow-ups).
pub const MAX_SIDE_QUESTION_TURNS: usize = 3;
/// Hard cap on the context seed passed from the parent thread (~1.1k tokens).
const MAX_SIDE_SEED_CHARS: usize = 4_500;
/// Default split-pane width in logical pixels.
const SIDE_QUESTION_WIDTH: f32 = 380.;

#[derive(Clone, Debug)]
pub(super) struct SideQuestionTurn {
    pub question: String,
    pub answer: String,
    pub tool_notes: Vec<String>,
    pub error: Option<String>,
}

pub(super) struct SideQuestionState {
    /// Parent thread ID this side-question was opened from.
    pub parent_thread_id: usize,
    pub parent_title: String,
    pub project_idx: usize,
    pub turns: Vec<SideQuestionTurn>,
    pub running: bool,
    pub ready: bool,
    /// Queued first prompt waiting for `Event::Ready` on a freshly spawned session.
    pub pending_prompt: Option<String>,
    pub session: Option<Session>,
    pub input: Entity<InputState>,
    pub scroll: ScrollHandle,
    pub generation: u64,
    _input_sub: Subscription,
}

impl SideQuestionState {
    pub(super) fn turns_used(&self) -> usize {
        self.turns.len()
    }

    pub(super) fn at_limit(&self) -> bool {
        self.turns.len() >= MAX_SIDE_QUESTION_TURNS
    }
}

/// Build a compact, budget-capped context seed from the active thread so the
/// side-question agent understands what you're working on without replaying the
/// full transcript.
pub(super) fn build_side_question_seed(thread: &Thread, agent_name: &str) -> String {
    let mut parts = Vec::new();
    parts.push(format!("Active thread: {}", thread.title));

    // Include the latest assistant message (if any) so references like "what you just said" work.
    if let Some(last_reply) = thread.blocks.iter().rev().find_map(|b| match b {
        Block::Text(text) if !text.trim().is_empty() => Some(text.trim()),
        _ => None,
    }) {
        let clipped = clip_chars(last_reply, 2_200);
        parts.push(format!("Latest assistant message:\n{clipped}"));
    }

    // Include a compact digest of earlier turns if the thread has history.
    if !thread.blocks.is_empty() {
        let digest = thread.compact_digest(agent_name);
        if !digest.trim().is_empty() {
            parts.push(format!(
                "Compact thread summary:\n{}",
                clip_chars(digest.trim(), 1_600)
            ));
        }
    }

    clip_chars(&parts.join("\n\n"), MAX_SIDE_SEED_CHARS)
}

fn clip_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn wrap_first_side_prompt(seed: &str, question: &str) -> String {
    format!(
        "[Side-Question Mode — Read-Only]\n\
         You are answering a quick side-question in a split pane alongside the user's main chat.\n\
         Rules:\n\
         - Be direct and concise.\n\
         - READ-ONLY: Do NOT edit files, create files, or run mutating shell/git commands.\n\
         - You may read files, search the codebase, or run read-only inspection commands (e.g. git log, git status, git diff, ls, rg) if needed to answer accurately.\n\
         - Always finish with a concise plain-text answer (even if a tool call is blocked).\n\n\
         <parent_context>\n{seed}\n</parent_context>\n\n\
         User question:\n{question}"
    )
}

/// Only allow read-only tool permissions inside a side-question session.
fn is_read_only_permission(title: &str, kind: Option<Kind>) -> bool {
    if kind.is_some_and(Kind::is_read_only) {
        return true;
    }
    if matches!(kind, Some(Kind::Edit | Kind::Delete | Kind::Move)) {
        return false;
    }
    if is_read_only_shell_command(title) {
        return true;
    }
    let lower = title.to_ascii_lowercase();
    let looks_read = lower.starts_with("read")
        || lower.starts_with("search")
        || lower.starts_with("grep")
        || lower.starts_with("glob")
        || lower.starts_with("list")
        || lower.starts_with("find")
        || lower.contains("query_codebase")
        || lower.contains("get_machine_ir")
        || lower.contains("ast_slice")
        || lower.contains("slice_bytes");
    let looks_mutating = lower.contains("edit")
        || lower.contains("write")
        || lower.contains("delete")
        || lower.contains("remove")
        || lower.contains("run_command")
        || lower.contains("bash")
        || lower.contains("shell")
        || lower.contains("exec");
    looks_read && !looks_mutating
}

/// Recognize strictly read-only shell/git inspection commands (e.g. `git log -1 --stat`,
/// `git status`, `git diff`, `ls`, `rg`, `cat`) while blocking redirections, chaining,
/// subshells, and mutating subcommands.
fn is_read_only_shell_command(title: &str) -> bool {
    let mut cmd = title.trim();
    for prefix in [
        "run_command:",
        "run_command ",
        "execute:",
        "execute ",
        "bash:",
        "bash ",
        "shell:",
        "shell ",
        "run:",
        "run ",
    ] {
        if let Some(rest) = cmd
            .get(..prefix.len())
            .filter(|h| h.eq_ignore_ascii_case(prefix))
            .map(|_| &cmd[prefix.len()..])
        {
            cmd = rest.trim();
            break;
        }
    }
    cmd = cmd.trim_matches('`').trim();
    if cmd.is_empty()
        || cmd.contains('\n')
        || cmd.contains('>')
        || cmd.contains(';')
        || cmd.contains("&&")
        || cmd.contains("||")
        || cmd.contains("$(")
        || cmd.contains('`')
    {
        return false;
    }

    cmd.split('|').all(|segment| is_read_only_single_command(segment.trim()))
}

fn is_read_only_single_command(segment: &str) -> bool {
    let tokens: Vec<&str> = segment.split_whitespace().collect();
    let Some((&first, rest)) = tokens.split_first() else {
        return false;
    };
    let bin = first.rsplit('/').next().unwrap_or(first);
    match bin {
        "git" => is_read_only_git(rest),
        "ls" | "pwd" | "cat" | "head" | "tail" | "wc" | "stat" | "file" | "which" | "type"
        | "rg" | "grep" | "egrep" | "fgrep" | "ag" | "fd" | "tree" | "du" | "df" | "uname"
        | "date" | "whoami" | "sort" | "uniq" | "cut" | "tr" | "dirname" | "basename" => true,
        "find" => !rest.iter().any(|a| {
            matches!(*a, "-delete" | "-exec" | "-execdir" | "-ok" | "-okdir")
        }),
        "sed" => !rest.iter().any(|a| *a == "-i" || a.starts_with("-i")),
        _ => false,
    }
}

fn is_read_only_git(args: &[&str]) -> bool {
    let mut i = 0;
    while i < args.len() {
        let a = args[i];
        if matches!(a, "-C" | "-c" | "--git-dir" | "--work-tree") {
            i += 2;
            continue;
        }
        if a.starts_with('-') {
            i += 1;
            continue;
        }
        let sub = a;
        let sub_args = &args[i + 1..];
        return match sub {
            "log" | "status" | "diff" | "show" | "rev-parse" | "describe" | "shortlog"
            | "blame" | "ls-files" | "ls-tree" | "grep" | "rev-list" | "merge-base" => true,
            "branch" => !sub_args.iter().any(|f| {
                matches!(*f, "-d" | "-D" | "-m" | "-M" | "-c" | "-C" | "--delete" | "--move")
            }),
            "tag" => !sub_args.iter().any(|f| {
                matches!(*f, "-d" | "-a" | "-s" | "-f" | "--delete" | "--force")
            }),
            "remote" => sub_args.is_empty() || sub_args == ["-v"] || sub_args == ["--verbose"],
            "reflog" => sub_args.is_empty() || sub_args.first() == Some(&"show"),
            "stash" => sub_args.first() == Some(&"list"),
            _ => false,
        };
    }
    false
}

impl Workspace {
    /// Open (or focus) the Split-Chat Side-Question pane alongside the current thread,
    /// optionally sending an initial question immediately (e.g. from `/btw <question>`).
    pub(super) fn open_side_question(
        &mut self,
        initial_question: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(thread) = self.current_thread() else {
            return;
        };
        let parent_thread_id = thread.id;
        let parent_title = thread.title.to_string();
        let project_idx = self.project;

        // Reuse open pane if it already belongs to this thread; otherwise create a fresh one.
        let need_new = self
            .side_question
            .as_ref()
            .is_none_or(|sq| sq.parent_thread_id != parent_thread_id);

        if need_new {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .auto_grow(1, 5)
                    .placeholder("Ask a read-only side question… (Enter to send, Esc to close)")
            });
            let sub = cx.subscribe_in(&input, window, |s, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { secondary } = event
                    && !secondary
                {
                    s.submit_side_question_input(window, cx);
                }
            });
            self.side_question_gen = self.side_question_gen.wrapping_add(1);
            let generation = self.side_question_gen;
            self.side_question = Some(SideQuestionState {
                parent_thread_id,
                parent_title,
                project_idx,
                turns: Vec::new(),
                running: false,
                ready: false,
                pending_prompt: None,
                session: None,
                input: input.clone(),
                scroll: ScrollHandle::new(),
                generation,
                _input_sub: sub,
            });
            self.connect_side_question(generation, cx);
        }

        if let Some(q) = initial_question.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            self.send_side_question(q, window, cx);
        } else if let Some(sq) = &self.side_question {
            sq.input.update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    pub(super) fn close_side_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut sq) = self.side_question.take() {
            if sq.running
                && let Some(session) = &sq.session
            {
                let _ = session.commands.unbounded_send(Command::Cancel);
            }
            sq.session = None;
            self.composer.update(cx, |c, cx| c.focus(window, cx));
            cx.notify();
        }
    }

    fn submit_side_question_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sq) = &self.side_question else {
            return;
        };
        let text = sq.input.read(cx).value().trim().to_string();
        if text.is_empty() || sq.running || sq.at_limit() {
            return;
        }
        sq.input.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });
        self.send_side_question(text, window, cx);
    }

    fn send_side_question(
        &mut self,
        question: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let seed = self.current_thread().map(|t| {
            let agent_name = self.agent_name(t);
            build_side_question_seed(t, agent_name)
        });
        let Some(sq) = self.side_question.as_mut() else {
            return;
        };
        if sq.running || sq.at_limit() {
            return;
        }
        let is_first = sq.turns.is_empty();
        let prompt = if is_first {
            wrap_first_side_prompt(seed.as_deref().unwrap_or(""), &question)
        } else {
            question.clone()
        };
        sq.turns.push(SideQuestionTurn {
            question,
            answer: String::new(),
            tool_notes: Vec::new(),
            error: None,
        });
        sq.running = true;
        sq.scroll.scroll_to_bottom();

        if sq.ready
            && let Some(session) = &sq.session
        {
            let _ = session.commands.unbounded_send(Command::Prompt(prompt));
        } else {
            sq.pending_prompt = Some(prompt);
        }
        sq.input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn cancel_side_question_turn(&mut self, cx: &mut Context<Self>) {
        let Some(sq) = self.side_question.as_mut() else {
            return;
        };
        if sq.running {
            if let Some(session) = &sq.session {
                let _ = session.commands.unbounded_send(Command::Cancel);
            }
            sq.running = false;
            sq.pending_prompt = None;
            if let Some(last) = sq.turns.last_mut()
                && last.answer.trim().is_empty()
            {
                last.error = Some("Stopped.".into());
            }
            cx.notify();
        }
    }

    /// Promote the ephemeral side-question Q&A into a real new thread in the
    /// current project and close the split pane.
    fn promote_side_question_to_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sq) = self.side_question.take() else {
            return;
        };
        if sq.turns.is_empty() {
            self.composer.update(cx, |c, cx| c.focus(window, cx));
            cx.notify();
            return;
        }
        let proj_idx = sq.project_idx.min(self.projects.len().saturating_sub(1));
        if self.project != proj_idx {
            self.select_project(proj_idx, cx);
        }
        let agent = self
            .current_thread()
            .map(|t| t.agent)
            .unwrap_or(self.settings.agent);
        let disabled_skills = self.projects[proj_idx]
            .path
            .as_deref()
            .map(|path| self.settings.disabled_skills_for(path))
            .unwrap_or_default();
        let idx = self.prepare_fresh_thread(proj_idx, agent, disabled_skills, None, true, cx);

        let first_q = sq.turns[0].question.clone();
        let title = clip_chars(&first_q, 60);
        let mut handoff = format!(
            "<handoff>\nPromoted from a Side-Question split chat (originally alongside `{}`).\n\n",
            sq.parent_title
        );
        if let Some(t) = self.projects[proj_idx].threads.get_mut(idx) {
            t.title = title.into();
            t.created_at = Some(crate::model::now_ms());
            for turn in &sq.turns {
                t.blocks.push(Block::User(Message::now(turn.question.clone())));
                if !turn.answer.trim().is_empty() {
                    t.blocks.push(Block::Text(turn.answer.clone()));
                }
                handoff.push_str(&format!(
                    "User: {}\nAssistant: {}\n\n",
                    clip_chars(&turn.question, 600),
                    clip_chars(&turn.answer, 1200)
                ));
            }
            handoff.push_str("</handoff>");
            t.pending_fork_context = Some(handoff);
            t.notice("Promoted from Side-Question. Continue here with full editing access.");
            t.invalidate_transcript();
        }
        self.select_thread(idx, cx);
        self.save_soon(cx);
        self.composer.update(cx, |c, cx| c.focus(window, cx));
        cx.notify();
    }

    fn connect_side_question(&mut self, generation: u64, cx: &mut Context<Self>) {
        let project = self.project;
        let base_cwd = self.projects[project]
            .path
            .clone()
            .unwrap_or_else(Settings::scratch);
        let extra = self.projects[project].folders.clone();
        let roots = self.projects[project].roots();
        let agent_idx = self
            .current_thread()
            .map(|t| t.agent)
            .unwrap_or(self.settings.agent);
        let Some(spec) = self.settings.agents.get(agent_idx).cloned() else {
            return;
        };
        let tool = crate::worktree_tool::socket().map(|s| {
            crate::worktree_tool::args_with_options(
                s,
                0,
                &roots,
                self.settings.codebase_indexer_enabled(),
            )
        });
        let (commands, mut events, run) = agent::connect(
            spec,
            base_cwd,
            extra,
            None,
            Vec::new(),
            tool,
            agent::LaunchOptions {
                ztk_compression: self.settings.ztk_compression,
                revisit_ui: false,
                allow_git_push_pr: false,
                codebase_indexer: self.settings.codebase_indexer_enabled(),
                mcp_proxy: self.settings.mcp_proxy,
                disable_spill_firewall: !self.settings.spill_firewall,
                ..Default::default()
            },
        );
        let driver = cx.background_executor().spawn(run);
        let listener = cx.spawn(async move |this, cx| {
            while let Some(event) = events.next().await {
                let keep_going = this
                    .update(cx, |s, cx| s.apply_side_question_event(generation, event, cx))
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        });
        if let Some(sq) = self.side_question.as_mut()
            && sq.generation == generation
        {
            sq.session = Some(Session {
                generation,
                commands,
                _driver: driver,
                _listener: listener,
            });
        }
    }

    fn apply_side_question_event(
        &mut self,
        generation: u64,
        event: Event,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(sq) = self.side_question.as_mut() else {
            return false;
        };
        if sq.generation != generation {
            return false;
        }
        match event {
            Event::Ready { .. } => {
                sq.ready = true;
                if let Some(prompt) = sq.pending_prompt.take()
                    && let Some(session) = &sq.session
                {
                    let _ = session.commands.unbounded_send(Command::Prompt(prompt));
                }
                cx.notify();
            }
            Event::Text(chunk) => {
                if let Some(turn) = sq.turns.last_mut() {
                    turn.answer.push_str(&chunk);
                }
                sq.scroll.scroll_to_bottom();
                cx.notify();
            }
            Event::Tool { patch, .. } => {
                if let Some(title) = patch.title
                    && !title.trim().is_empty()
                    && let Some(turn) = sq.turns.last_mut()
                {
                    let label = match patch.kind {
                        Some(Kind::Read) => format!("Read {}", title.trim()),
                        Some(Kind::Search) => format!("Search {}", title.trim()),
                        _ => title.trim().to_string(),
                    };
                    if turn.tool_notes.last().map(String::as_str) != Some(label.as_str()) {
                        turn.tool_notes.push(clip_chars(&label, 64));
                        if turn.tool_notes.len() > 6 {
                            turn.tool_notes.remove(0);
                        }
                    }
                    cx.notify();
                }
            }
            Event::Permission { id, title, kind, answers, .. } => {
                // Enforce read-only guard: auto-allow read-only tools & safe inspection
                // commands, auto-deny writes/mutations and surface a clear breadcrumb.
                let allow = is_read_only_permission(&title, kind);
                if !allow
                    && let Some(turn) = sq.turns.last_mut()
                {
                    let note = format!("Blocked (read-only): {}", title.trim());
                    turn.tool_notes.push(clip_chars(&note, 64));
                    if turn.tool_notes.len() > 6 {
                        turn.tool_notes.remove(0);
                    }
                    cx.notify();
                }
                let chosen = answers
                    .iter()
                    .find(|a| a.allow == allow)
                    .or_else(|| answers.first())
                    .map(|a| a.id.clone());
                if let (Some(answer), Some(session)) = (chosen, &sq.session) {
                    let _ = session
                        .commands
                        .unbounded_send(Command::Answer { id, answer: Some(answer) });
                }
            }
            Event::Ask { id, .. } => {
                // Side-questions are non-interactive; dismiss elicitations so turns never hang.
                if let Some(session) = &sq.session {
                    let _ = session
                        .commands
                        .unbounded_send(Command::Reply { id, replies: None });
                }
            }
            Event::TurnEnded(result) => {
                sq.running = false;
                if let Some(turn) = sq.turns.last_mut() {
                    match result {
                        Err(err) => {
                            turn.error = Some(match err {
                                crate::agent::Failure::SignedOut { agent, .. } => {
                                    format!("{agent} is signed out.")
                                }
                                crate::agent::Failure::Other(msg) => msg,
                            });
                        }
                        Ok(stop) if turn.answer.trim().is_empty() && turn.error.is_none() => {
                            let blocked = turn
                                .tool_notes
                                .iter()
                                .any(|n| n.starts_with("Blocked (read-only):"));
                            turn.error = Some(if blocked {
                                "Tool call was blocked in read-only mode. Click Promote to run it in a full thread.".into()
                            } else {
                                match stop {
                                    crate::agent::Stop::Refused => {
                                        "Request was refused by the agent.".into()
                                    }
                                    crate::agent::Stop::Limit => {
                                        "Turn limit reached before an answer was returned.".into()
                                    }
                                    crate::agent::Stop::Cancelled => {
                                        "Turn ended before an answer was returned.".into()
                                    }
                                    crate::agent::Stop::Finished => {
                                        "No text answer was returned. Try rephrasing or click Promote.".into()
                                    }
                                }
                            });
                        }
                        Ok(_) => {}
                    }
                }
                sq.scroll.scroll_to_bottom();
                cx.notify();
            }
            Event::Closed(err) => {
                sq.running = false;
                if let Some(err) = err
                    && let Some(turn) = sq.turns.last_mut()
                    && turn.answer.trim().is_empty()
                {
                    turn.error = Some(match err {
                        crate::agent::Failure::SignedOut { agent, .. } => {
                            format!("{agent} is signed out.")
                        }
                        crate::agent::Failure::Other(msg) => msg,
                    });
                }
                cx.notify();
                return false;
            }
            _ => {}
        }
        true
    }

    /// Split-Chat Side-Question pane rendered beside the main chat view.
    pub(super) fn side_question_view(
        &self,
        _window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let sq = self.side_question.as_ref()?;
        let colors = palette(cx);
        let turns_used = sq.turns_used();
        let at_limit = sq.at_limit();
        let running = sq.running;
        let has_turns = !sq.turns.is_empty();
        let composer_font = self
            .settings
            .composer_font_size
            .unwrap_or_else(|| crate::theme::scaled_ui(13.5));

        let header = row()
            .flex_shrink_0()
            .h(px(38.))
            .px(px(12.))
            .gap(px(8.))
            .items_center()
            .border_b_1()
            .border_color(rgb(colors.border))
            .bg(colors.shell_bg())
            .child(icon(Glyph::Sparkle).size(px(13.)).text_color(rgb(colors.blue)))
            .child(
                div()
                    .text_size(px(crate::theme::scaled_ui(12.5)))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(colors.text))
                    .child("Side question"),
            )
            .child(
                div()
                    .px(px(6.))
                    .py(px(1.))
                    .rounded_full()
                    .bg(Hsla::from(rgb(colors.blue_tint)).opacity(0.5))
                    .font_family(mono())
                    .text_size(px(crate::theme::scaled_mono(10.)))
                    .text_color(rgb(colors.blue))
                    .child("Read-only"),
            )
            .child(
                div()
                    .font_family(mono())
                    .text_size(px(crate::theme::scaled_mono(10.5)))
                    .text_color(rgb(if at_limit { colors.amber } else { colors.quiet }))
                    .child(format!("{turns_used}/{MAX_SIDE_QUESTION_TURNS}")),
            )
            .child(div().flex_1())
            .when(has_turns, |s| {
                s.child(
                    row()
                        .id("side-question-promote")
                        .h(px(22.))
                        .px(px(7.))
                        .gap(px(4.))
                        .items_center()
                        .rounded(px(colors.corner(5.)))
                        .border_1()
                        .border_color(rgb(colors.row_border))
                        .text_size(px(crate::theme::scaled_ui(11.)))
                        .text_color(rgb(colors.muted))
                        .cursor_pointer()
                        .hover(|h| h.bg(rgb(colors.hover)).text_color(rgb(colors.text)))
                        .tooltip(|w, cx| {
                            Tooltip::new("Promote into a full editable thread in this project")
                                .build(w, cx)
                        })
                        .child(icon(Glyph::Compose).size(px(11.)))
                        .child("Promote")
                        .on_click(cx.listener(|s, _, window, cx| {
                            s.promote_side_question_to_thread(window, cx);
                        })),
                )
            })
            .child(
                compact_icon_button(
                    colors,
                    "side-question-close",
                    IconName::Close,
                    "Close side question · Esc",
                )
                .on_click(cx.listener(|s, _, window, cx| {
                    s.close_side_question(window, cx);
                })),
            );

        let mut transcript = col().w_full().p(px(12.)).gap(px(12.));
        if sq.turns.is_empty() {
            transcript = transcript.child(
                col()
                    .p(px(12.))
                    .gap(px(6.))
                    .rounded(px(colors.corner(8.)))
                    .border_1()
                    .border_color(rgb(colors.row_border))
                    .bg(rgb(colors.panel))
                    .child(
                        div()
                            .text_size(px(crate::theme::scaled_ui(12.5)))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(colors.text))
                            .child("Ask without polluting the main thread"),
                    )
                    .child(
                        div()
                            .text_size(px(crate::theme::scaled_ui(12.)))
                            .line_height(relative(1.45))
                            .text_color(rgb(colors.muted))
                            .child("Reads your current thread summary + repo files, stays strictly read-only, and caps at 3 turns."),
                    ),
            );
        } else {
            for (i, turn) in sq.turns.iter().enumerate() {
                let is_last = i + 1 == sq.turns.len();
                let mut block = col().w_full().gap(px(6.));
                // User question bubble
                block = block.child(
                    div()
                        .w_full()
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(colors.corner(8.)))
                        .bg(rgb(colors.panel))
                        .border_1()
                        .border_color(rgb(colors.row_border))
                        .text_size(px(crate::theme::scaled_ui(12.5)))
                        .line_height(relative(1.45))
                        .text_color(rgb(colors.text))
                        .child(turn.question.clone()),
                );
                // Optional read-only tool breadcrumbs
                if !turn.tool_notes.is_empty() {
                    let mut notes = col().gap(px(2.)).pl(px(6.));
                    for note in &turn.tool_notes {
                        notes = notes.child(
                            div()
                                .font_family(mono())
                                .text_size(px(crate::theme::scaled_mono(10.5)))
                                .text_color(rgb(colors.quiet))
                                .truncate()
                                .child(format!("· {note}")),
                        );
                    }
                    block = block.child(notes);
                }
                // Answer / streaming / error
                if !turn.answer.trim().is_empty() {
                    let answer_copy = turn.answer.clone();
                    block = block.child(
                        col()
                            .w_full()
                            .gap(px(4.))
                            .px(px(4.))
                            .child(
                                div()
                                    .text_size(px(crate::theme::scaled_ui(12.5)))
                                    .line_height(relative(1.5))
                                    .text_color(rgb(colors.text))
                                    .child(turn.answer.clone()),
                            )
                            .when(!running || !is_last, |s| {
                                s.child(
                                    row()
                                        .gap(px(6.))
                                        .child(
                                            row()
                                                .id(("sq-copy", i))
                                                .h(px(20.))
                                                .px(px(6.))
                                                .gap(px(4.))
                                                .items_center()
                                                .rounded(px(colors.corner(4.)))
                                                .text_size(px(crate::theme::scaled_ui(10.5)))
                                                .text_color(rgb(colors.quiet))
                                                .cursor_pointer()
                                                .hover(|h| {
                                                    h.bg(rgb(colors.hover))
                                                        .text_color(rgb(colors.text))
                                                })
                                                .child(icon(IconName::Copy).size(px(10.5)))
                                                .child("Copy")
                                                .on_click(move |_, _, cx| {
                                                    cx.write_to_clipboard(
                                                        ClipboardItem::new_string(
                                                            answer_copy.clone(),
                                                        ),
                                                    );
                                                }),
                                        ),
                                )
                            }),
                    );
                } else if running && is_last {
                    block = block.child(
                        row()
                            .px(px(4.))
                            .gap(px(6.))
                            .items_center()
                            .text_size(px(crate::theme::scaled_ui(12.)))
                            .text_color(rgb(colors.muted))
                            .child(spinner(colors))
                            .child(if sq.ready { "Thinking…" } else { "Connecting…" }),
                    );
                }
                if let Some(err) = &turn.error {
                    block = block.child(
                        div()
                            .px(px(8.))
                            .py(px(6.))
                            .rounded(px(colors.corner(6.)))
                            .bg(rgb(colors.red_tint))
                            .text_size(px(crate::theme::scaled_ui(11.5)))
                            .text_color(rgb(colors.red))
                            .child(err.clone()),
                    );
                }
                transcript = transcript.child(block);
            }
        }

        let footer = if at_limit && !running {
            row()
                .flex_shrink_0()
                .px(px(12.))
                .py(px(10.))
                .gap(px(8.))
                .items_center()
                .justify_between()
                .border_t_1()
                .border_color(rgb(colors.border))
                .child(
                    div()
                        .text_size(px(crate::theme::scaled_ui(11.5)))
                        .text_color(rgb(colors.muted))
                        .child("3-turn limit reached"),
                )
                .child(
                    row()
                        .id("side-question-promote-footer")
                        .h(px(26.))
                        .px(px(10.))
                        .gap(px(5.))
                        .items_center()
                        .rounded(px(colors.corner(6.)))
                        .bg(rgb(colors.blue_tint))
                        .border_1()
                        .border_color(Hsla::from(rgb(colors.blue)).opacity(0.35))
                        .text_size(px(crate::theme::scaled_ui(11.5)))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(colors.blue))
                        .cursor_pointer()
                        .hover(|h| h.opacity(0.9))
                        .child(icon(Glyph::Compose).size(px(11.5)))
                        .child("Promote to thread")
                        .on_click(cx.listener(|s, _, window, cx| {
                            s.promote_side_question_to_thread(window, cx);
                        })),
                )
        } else {
            row()
                .flex_shrink_0()
                .p(px(10.))
                .gap(px(6.))
                .items_end()
                .border_t_1()
                .border_color(rgb(colors.border))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px(px(10.))
                        .py(px(7.))
                        .rounded(px(colors.corner(8.)))
                        .bg(rgb(colors.panel))
                        .border_1()
                        .border_color(rgb(colors.border))
                        .text_size(px(composer_font))
                        .child(
                            Input::new(&sq.input)
                                .appearance(false)
                                .p_0()
                                .text_size(px(composer_font)),
                        ),
                )
                .child(if running {
                    compact_icon_button(colors, "side-question-stop", Glyph::Stop, "Stop answer")
                        .on_click(cx.listener(|s, _, _, cx| s.cancel_side_question_turn(cx)))
                } else {
                    compact_icon_button(
                        colors,
                        "side-question-send",
                        IconName::ArrowUp,
                        "Send side question · Enter",
                    )
                    .on_click(cx.listener(|s, _, window, cx| {
                        s.submit_side_question_input(window, cx);
                    }))
                })
        };

        Some(
            col()
                .id("side-question-pane")
                .debug_selector(|| "side-question-pane".into())
                .w(px(SIDE_QUESTION_WIDTH))
                .flex_shrink_0()
                .h_full()
                .border_l_1()
                .border_color(rgb(colors.border))
                .bg(rgb(colors.background))
                .on_key_down(cx.listener(|s, e: &KeyDownEvent, window, cx| {
                    if e.keystroke.key == "escape" {
                        cx.stop_propagation();
                        s.close_side_question(window, cx);
                    }
                }))
                .child(header)
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .child(
                            div()
                                .id("side-question-scroll")
                                .size_full()
                                .overflow_y_scroll()
                                .track_scroll(&sq.scroll)
                                .child(transcript),
                        )
                        .slim_vertical_scrollbar(&sq.scroll),
                )
                .child(footer)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_SIDE_SEED_CHARS, build_side_question_seed, is_read_only_permission};
    use crate::model::{Block, Message, Thread};

    #[test]
    fn side_question_seed_stays_within_budget_and_includes_latest_reply() {
        let mut t = Thread::new(1, 0);
        t.title = "Telegram Bot CMS".into();
        t.blocks.push(Block::User(Message::now("How should we structure D1?")));
        t.blocks.push(Block::Text("Use normalized categories and product_media tables.".into()));

        let seed = build_side_question_seed(&t, "Gemini");
        assert!(seed.chars().count() <= MAX_SIDE_SEED_CHARS);
        assert!(seed.contains("Telegram Bot CMS"));
        assert!(seed.contains("product_media"));
    }

    #[test]
    fn side_question_permission_guard_allows_reads_and_blocks_writes() {
        use crate::agent::Kind;

        assert!(is_read_only_permission("Read src/workspace.rs", Some(Kind::Read)));
        assert!(is_read_only_permission("Search codebase for btw", Some(Kind::Search)));
        assert!(is_read_only_permission("query_codebase", None));
        assert!(is_read_only_permission("git log -1 --stat", Some(Kind::Execute)));
        assert!(is_read_only_permission("Execute: git status -sb", Some(Kind::Execute)));
        assert!(is_read_only_permission("git diff HEAD~1 | head -n 20", Some(Kind::Execute)));
        assert!(is_read_only_permission("rg side_question src/", Some(Kind::Execute)));

        assert!(!is_read_only_permission("Edit src/workspace.rs", Some(Kind::Edit)));
        assert!(!is_read_only_permission("Write /tmp/foo.txt", Some(Kind::Edit)));
        assert!(!is_read_only_permission("run_command: rm -rf build", Some(Kind::Execute)));
        assert!(!is_read_only_permission("git commit -m test", Some(Kind::Execute)));
        assert!(!is_read_only_permission("git push origin main", Some(Kind::Execute)));
        assert!(!is_read_only_permission("git log -1 && rm -rf /tmp/x", Some(Kind::Execute)));
        assert!(!is_read_only_permission("echo hi > out.txt", Some(Kind::Execute)));
        assert!(!is_read_only_permission("sed -i '' 's/a/b/' foo.rs", Some(Kind::Execute)));
    }
}
