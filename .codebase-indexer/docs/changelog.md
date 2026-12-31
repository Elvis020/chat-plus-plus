# Changelog

## 2026-12-30 — Grok ACP + WebView quota, `/btw` side-questions, static UI lint guardrails, ACE hardening, motion/clipboard polish, and Chat++ notarized release
- Added Grok (`@xai-official/grok`) as a default ACP agent with tailored effort stops, idle turn watchdog, provider icon, and a persistent `WKWebView` quota observer (`src/agent.rs`, `src/icons.rs`, `assets/icons/ai_grok.svg`, `src/workspace/grok_usage.rs`, `src/workspace/usage.rs`), plus subagent step metadata (`SubagentMeta`/`SubagentStep`) and inferred context-window tracking (`src/model.rs`, `src/workspace/activity_cards.rs`).
- Added ephemeral `/btw` read-only split-pane side-questions (`src/workspace/side_question.rs`, `src/workspace.rs`, `src/workspace/preferences.rs`), tiered static UI lint guardrails (`src/ui_lint.rs`, `src/shadow_verifier.rs`, `src/settings.rs`), and TinyASR streaming discovery in Handy voice dictation (`src/voice/handy.rs`).
- Hardened ACE project memory with secret redaction, conservative contradiction superseding, standing-rule extraction, and fail→edit→pass fix distillation (`src/ace_memory.rs`), gated local `revisit-ui` behind `--features local-revisit` (`Cargo.toml`, `src/revisit.rs`, `scripts/build-app.sh`), and added 300s headless indexing timeout + flicker-free cached companion UI status (`src/companion.rs`).
- Expanded theme presets (31 dark / 20 light in `src/theme.rs`, `src/settings.rs`), motion primitives (`ease_cushion`, `stagger_in`, `cascade_text`, `dissolve_out`, `launch_recoil`, `prompt_flight` in `src/motion.rs`, `src/workspace/chat.rs`, `src/workspace/md.rs`, `src/workspace/ui.rs`), heuristic next-step fallbacks (`src/workspace/next_steps.rs`), clipboard/dragged-image support (`src/pasteboard.rs`, `vendor/gpui/src/platform/mac/window.rs`), and rebranded release packaging to notarized `Chat++.app` (`.github/workflows/release.yml`, `scripts/build-app.sh`, `scripts/install-app.sh`).

## 2026-12-27 — Closed-loop self-tuning, bitemporal ACE memory, Conversations move-to-project, and custom agent mentions
- Added per-project adaptive control plane (`src/self_tuning.rs`: Empirical-Bayes Thompson Sampling, primal–dual token-cost pacer, Pareto/circuit-breaker rollback gate) and bitemporal ACE project memory (`src/ace_memory.rs`: prompt-cache-safe Turn-1 Tier-1 Repo Snapshots and lazy Tier-3 path-scoped rules), backed by 3 new SQLite migrations (`20261226080000_turn_outcome_attribution.sql`, `20261226081500_project_policies.sql`, `20261226083000_ace_project_memory.sql`).
- Wired grounded turn outcome scoring (`src/model.rs`), shadow-verifier feedback and Context panel Self-Tuning Policy & ACE Playbook controls (`src/store.rs`, `src/workspace.rs`, `src/workspace/side.rs`), frozen Turn-1 snapshot injection and policy-driven `CHAT_SPILL_THRESHOLD_BYTES` (`src/agent.rs`, `src/mcp_proxy.rs`, `src/spill_firewall.rs`), and policy-aware heavy-turn triggers / `oversized-edit-diff` lessons / `[x]` checkmark sync (`src/trace_learning.rs`).
- Renamed pathless `Chats` to `Conversations` with a dedicated collapsible sidebar section, isolated per-conversation scratch folders (`Settings::conversation_scratch*`), and `Move to project…` workflow preserving blocks, FTS entries, turns, and scratch files (`src/model.rs`, `src/settings.rs`, `src/store.rs`, `src/workspace.rs`, `src/workspace/sidebar.rs`, `src/workspace/title_tabs.rs`, `src/workspace/prototype.rs`, `src/workspace/voice.rs`, `src/workspace/e2e.rs`).
- Added custom agent/role markdown discovery (`Kind::Agent` in `src/workspace/mentions.rs`), chat bar/lightbox theme polish (`src/workspace/chat.rs`), and unique SHA-1 certificate identity resolution in `scripts/build-app.sh`.

## 2026-12-26 — Native SQLite/IR1 indexer & MCP slicing, voice dictation, frosted-glass GPUI, dev servers, board, monitor, and token-efficiency pipeline
- Upgraded `src/codebase_index.rs` and `src/worktree_tool.rs` with incremental SQLite `index.db` (`sync_index_db`), `#IR1` `get_machine_ir`, batched `ast_slice` / `slice_bytes`, `review_context`, `query_index_sql`, `prune_code_for_query`, `distill_log_output`, pooled `access_log` telemetry, and effectiveness summary readouts (`src/store.rs`, `src/model.rs`, `src/workspace/side.rs`).
- Added token-efficiency and multi-agent infrastructure: `--mcp-proxy` (`src/mcp_proxy.rs`), >8 KiB disk-backed `src/spill_firewall.rs` (`read_spill`), `src/context_gc.rs`, `src/shadow_verifier.rs`, and `src/pipeline.rs` (Scout-to-Surgeon, parallel multi-axis code review, and worktree A/B races).
- Added on-device voice dictation (`helpers/voice/main.swift`, `src/voice.rs`, `src/voice/dictation.rs`, `src/voice/handy.rs`, `src/workspace/voice.rs`, `src/workspace/voice_view.rs`, `scripts/build-voice.sh`, `scripts/mock-voice.py`) supporting Apple `SpeechAnalyzer` and Handy local Metal STT (two-stage Parakeet preview + Qwen3-ASR refine).
- Added vendored GPUI `0.2.2` (`vendor/gpui/`) with macOS Metal frosted-glass backdrop blur, offline `resvg` Mermaid rendering (`src/workspace/mermaid.rs`), Monocode UI motions, dev-server manager (`src/dev_server.rs`, `src/workspace/dev_servers.rs`), per-project Kanban board (`src/board.rs`, `src/workspace/board.rs`), native macOS process/system monitor (`src/monitor.rs`, `src/workspace/monitor_view.rs`), SPANS trace-learning analyzer & opt-in auto-handoff (`src/trace_learning.rs`), Cargo build-cache cleaner (`src/build_cache.rs`), and SQLite migrations `20261212002946_opencode_turns_and_mode.sql` and `20261215095600_archive_threads.sql`.

## 2026-12-10 — Right-sidebar Companion Repos broker, cached L0 index, headless doc indexing, and per-repo Git refresh
- Added `src/companion.rs` and wired MCP tools (`companion_repo_overview`, `query_companion_repo`, `delegate_companion_edit`) in `src/worktree_tool.rs` when companion folders are attached, plus lean ~45-token-per-repo session priming in `src/agent.rs`.
- Added mtime-keyed `L0_FILE_CACHE`, `warm_l0_index`, and external `~/.codebase-indexer/repos/<slug>/docs` support in `src/codebase_index.rs`, plus headless non-polluting background doc generation (`run_headless_doc_index`).
- Upgraded `folders_section` in `src/workspace/side.rs` into a `Workspace` + `Companion Repos` section with a quick-pick popover (registered projects + auto-discovered sibling Git repos), live readiness pills (`Warming`, `L0`, `Docs`, `Indexing…`, `Stale`), and hot session root reconnection in `src/workspace.rs`.
- Scoped `src/git_watch.rs` and `refresh_git_for_roots` in `src/workspace/git_panel.rs` to only re-poll and invalidate changed repository roots.

## 2026-12-09 — Thread pinning, project emojis, theme presets, effort slider, and composer list controls
- Returned index docs to `main` (`b862d674c3e9`) after skipping the `merge/upstream-refactor` structural merge.
- Added SQLite migration `migrations/20261209094800_pin_threads.sql` (`pinned_at` on `threads`) and sidebar pinned-thread/project-emoji support (`src/model.rs`, `src/store.rs`, `src/settings.rs`, `src/workspace/chrome.rs`).
- Added `AppearanceMode`, 9 dark `ThemePreset`s, 8 light `LightThemePreset`s, and live launcher/preferences theme switching (`src/theme.rs`, `src/settings.rs`, `src/workspace/launcher.rs`, `src/workspace/preferences.rs`).
- Updated spring-animated effort slider, snow typing-bounce particles, and composer list continuation/indent controls (`src/workspace/effort.rs`, `src/workspace/snow.rs`, `src/workspace/points.rs`, `src/workspace/composer_keys.rs`, `src/workspace/e2e/borrowed_launcher.rs`).

## 2026-12-08 — Bind Cmd+L to toggle right side panel
- Bound `cmd-l` to `ToggleSide` alongside `cmd-b` for `ToggleThreads`, updated the top-right toggle tooltip to `⌘ L`, and shifted `AddToChat` to `cmd-shift-l` (`src/main.rs`, `src/workspace/chrome.rs`, `src/workspace/chat.rs`, `src/workspace/panes.rs`, `src/workspace/e2e.rs`).

## 2026-12-08 — Anytime fresh-thread handoff and handoff with note from context shelf
- Added anytime fresh-thread handoff (instant compact digest or agent-authored handoff note, idle or mid-turn) to the composer context shelf, agent picker, Budget side panel, and Command Launcher (`src/model.rs`, `src/workspace.rs`, `src/workspace/chat.rs`, `src/workspace/side.rs`, `src/workspace/launcher.rs`, `src/workspace/e2e/agent_handoff.rs`).

## 2026-12-08 — Browser options in Open with menu for HTML files
- Added installed browser discovery led by the macOS default browser (`NSWorkspace` + `KNOWN_BROWSERS`) and grouped `Browsers` / `Editors` sections in Open with menus for `.html`, `.htm`, and `.xhtml` files (`src/editors.rs`, `src/workspace/chrome.rs`, `src/workspace/e2e.rs`).

## 2026-12-08 — Smart-focus notification system, distinct sounds, and in-app toast stack
- Added OpenCode-style notification categories (`Done`, `Attention`, `Error`), 12 macOS `NSSound` presets plus mute, per-category toggles/pickers/preview controls, smart-focus banner suppression on the active visible thread, and stacked clickable in-app toast cards (`src/settings.rs`, `src/notify.rs`, `src/workspace/notifications.rs`, `src/workspace/preferences.rs`, `src/workspace.rs`, `src/workspace/remote.rs`, `src/workspace/chrome.rs`, `src/workspace/e2e.rs`).

## 2026-12-07 — Initial index
- First scan of codebase at HEAD `c2d538f4254e` (101 source files, 3,186,453 bytes, max depth 4)
- Generated `architecture.md`, `implementation.md`, `patterns.md`, `decisions.md`
