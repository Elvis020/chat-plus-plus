<p align="center">
  <img src="assets/icon/AppIcon.png" width="136" alt="Chat++ icon">
</p>

<h1 align="center">Chat++</h1>

<p align="center">
  <strong>A native macOS agent IDE built in Rust &amp; GPUI — an extended fork of <a href="https://github.com/blackmann/chat">Chat</a>.</strong><br>
  Multi-provider coding agents, orchestration workflows, live context intelligence, Git, Kanban, voice dictation, and terminal in one fast native window.
</p>

<p align="center">
  <a href="#workspace--multi-agent-chat">Product Tour</a> ·
  <a href="#multi-agent-pipelines--slash-workflows">Workflows</a> ·
  <a href="#context-memory--token-intelligence">Context Intelligence</a> ·
  <a href="#keyboard-shortcuts">Shortcuts</a> ·
  <a href="https://github.com/Elvis020/chat/releases">Releases</a> ·
  <a href="#quick-start">Quick Start</a> ·
  <a href="mobile/README.md">iPhone Companion</a>
</p>

---

## Why Chat++

Chat++ is an extended fork of [Chat](https://github.com/blackmann/chat) built for steering serious software engineering across repositories without browser tab sprawl or blind token burn. It pairs a GPU-accelerated native macOS workspace with **Claude Code**, **Codex**, **Antigravity (Gemini)**, **Grok**, or any [Agent Client Protocol (ACP)](https://agentclientprotocol.com) CLI—backed by a local codebase indexer, closed-loop self-tuning, bitemporal project memory, fast verification guardrails, and an encrypted iPhone companion.

## Workspace & Multi-Agent Chat

<table>
  <tr>
    <td width="240" valign="top">
      <img src="assets/screenshots/workspace-sidebar.png" alt="Project and thread sidebar with activity heatmap">
    </td>
    <td valign="top">
      <ul>
        <li><strong>Multi-Provider ACP Agents &amp; Quota Tracking</strong>: Run Claude Code, Codex, Antigravity (Gemini), Grok, or any custom ACP CLI side by side, with built-in usage and quota monitoring (including Codex, Antigravity, and an authenticated Grok weekly quota observer tab).</li>
        <li><strong>Projects &amp; Pathless Conversations</strong>: Organize repositories with auto-discovered icons or custom emojis, pinned threads, <strong>All / Archived / Recent</strong> views, an activity heatmap, automatic expiry cleanup, and a collapsible icon rail. Start quick repo-free chats in the dedicated <strong>Conversations</strong> section (each with an isolated scratch folder) and promote them anytime with <strong>Move to project…</strong>.</li>
        <li><strong>Seamless Agent Handoff</strong>: Switch agents mid-thread with an undoable divider. Carry over a compact brief—or let the active agent author one via <strong>Hand off with a note</strong>—and resume earlier sessions with only the new delta when you switch back.</li>
        <li><strong>Power Composer</strong>: Queue follow-ups while an agent works, edit or drag-reorder queued items in place, or press <strong>⌘↵</strong> to <strong>Steer</strong> an active turn. Prefix prompts with <code>!</code> for inline shell commands, press <strong>Tab</strong> to toggle <strong>Build ↔ Plan</strong> mode, mention files/symbols/custom <code>@agent</code> definitions, attach images (with lightbox &amp; clipboard copy/cut), render offline Mermaid diagrams, and act on post-turn <strong>Next-Step</strong> suggestion pills.</li>
        <li><strong>Spotlight-Style Quick Composer</strong>: Press <strong>⌘⇧K</strong> (or <strong>⌘⇧Space</strong>) from anywhere in the app to draft a prompt, pick a project and agent, and launch it in the foreground or background (<strong>⌘↵</strong>) while preserving drafts across dismissals.</li>
        <li><strong>Subagent Activity Cards &amp; Ephemeral <code>/btw</code> Side-Questions</strong>: Inspect delegated subagent tool steps in collapsible inline cards, or open a read-only <code>/btw</code> split-pane side-question (3-turn cap) to clarify something mid-turn without polluting the main context window.</li>
      </ul>
    </td>
  </tr>
</table>

## Multi-Agent Pipelines & Slash Workflows

Type `/` in the composer to invoke built-in orchestration pipelines alongside each agent's native slash commands and skills:

| Command | What it does |
|---|---|
| `/btw` | Open an ephemeral, read-only split-pane side-question seeded from the active thread (3-turn cap) |
| `/scout` | Run a read-only Scout exploration pass, then hand off a distilled plan to a Surgeon turn |
| `/review` | Run an adversarial review of current working-tree changes and fix found defects |
| `/review-parallel` | Fan out 3 parallel fast-model reviewers across distinct axes and synthesize fixes |
| `/race` | Race two candidate implementations in isolated Git worktrees and pick the winner |
| `/purge` | Run dead-context garbage collection and continue in a clean session brief |
| `/ft` · `/feature-this` | Stage, commit, branch from `main`, push, and open a pull request |
| `/prototype` | Create or open a multi-screen interactive HTML/CSS prototype canvas inside the workspace |

Chat++ also supports **P-Stack** workflow phases (**Plan → Patch → Prove → Repair → Polish**) from the **⌘K** launcher.

## Context, Memory & Token Intelligence

Inspect, measure, and actively compress everything entering your agent's context window from the right-hand **Monitor** (`⌘1`) and **Budget** (`⌘5`) panels:

<table>
  <tr>
    <td align="center" valign="top">
      <img src="assets/screenshots/context-intelligence.png" alt="Context panel with token budget, cache hit, timeline, and top spikes">
      <br>
      <sub>Live token budget, cache hit rate, turn timeline, and top spikes</sub>
    </td>
    <td align="center" valign="top">
      <img src="assets/screenshots/context-depletion.jpg" alt="Token depletion breakdown, biggest drains, and workflow signals">
      <br>
      <sub>Token depletion breakdown, biggest drains, and workflow signals</sub>
    </td>
  </tr>
</table>

- **Live Context, Telemetry &amp; System Monitor**: Track instructions, skills, tools, chat history, cache hit rate, output volume, per-turn token spikes, and biggest context drains alongside native macOS CPU, memory, and child-process subtree sparklines and SPANS trace analysis.
- **Native Codebase Indexer &amp; Surgical MCP Tools**: Local incremental SQLite FTS5 + BM25 + PageRank index (`index.db`) exposing `query_codebase`, `get_machine_ir` (`#IR1` compact file/edge/symbol map), `slice_bytes`, `ast_slice`, `review_context`, and `query_index_sql` over MCP so agents read exact symbols and byte ranges instead of whole files. Compatible with [codebase-indexer-extended](https://github.com/Elvis020/codebase-indexer-extended).
- **Single-Meta-Tool MCP Proxy &amp; Spill Firewall**: Route external stdio MCP servers through `chat --mcp-proxy` (`discover_tools` / `call_tool`) to avoid upfront tool-schema bloat, while the disk-backed spill firewall caps oversized tool responses (default 8 KiB, policy-tuned 4–24 KiB) behind `read_spill` range and grep queries.
- **Closed-Loop Self-Tuning &amp; Bitemporal ACE Memory**: Per-project Empirical-Bayes Thompson Sampling policy tuning with token-cost pacing and automatic canary/circuit-breaker rollback. Bitemporal ACE project memory automatically redacts secrets, supersedes contradicted rules, freezes prompt-cache-safe Turn-1 Repo Snapshots, attaches path-triggered Tier-3 rules during reviews, and pairs with optional [`ztk`](https://github.com/codejunkie99/ztk) output compression and opt-in heavy-turn auto-handoff.
- **Shadow Verifier &amp; Tiered UI Lint Guardrails**: Fast synchronous post-edit type/compile checks distilled into compact repair prompts, plus deterministic UI lint guardrails (**Off / Base / Recommended / All**) covering web (`oxlint`/Outtrue), GPUI workspace code, and prototype canvases.
- **Companion Repositories (`⌘7`)**: Link external or sibling repositories with headless indexing and isolated `companion_repo_overview`, `query_companion_repo`, and `delegate_companion_edit` tools—plus per-project MCP gating and sticky skill profiles (`⌘6`).

## Code, Git, Kanban & Local Dev

<p align="center">
  <img src="assets/screenshots/git-workflow.jpg" alt="Commit graph and Changes panel with double-row summary bar">
</p>

- **Changes Panel (`⌘3`) &amp; Commit Graph**: Review staged, unstaged, and conflicted files with line stats, inline blame, and side-by-side or stacked image diffs. Switch branches from the summary bar, stash changes, stream `git push` progress, and browse history in the virtualized Gitflow **Commit Graph**.
- **Files (`⌘4`) &amp; Read-Only LSP**: Fuzzy-find files (`⌘⇧O`), inspect files in split or pinned tabs, and navigate symbols via local language servers (`F12` go to definition, `⇧F12` find references, hover, and inline diagnostics).
- **Per-Project Kanban Board**: Track tasks across **To Do**, **In Progress**, **In Review**, and **Done** with drag-and-drop cards, worktree/review filters, and direct agent task launches—stored in Application Support (`boards.json`) so your repo's `git status` stays clean.
- **Dev Server Runner &amp; Embedded Terminal**: Auto-detects frontend/backend run scripts (plus custom commands), probes listening TCP ports (including servers started outside Chat++), streams logs into dedicated tabs, and pairs with persistent multi-session Alacritty terminals (`⌘J` / `⌃\``).
- **Prototype Canvas &amp; Build Cache Cleaner**: Author and preview multi-screen HTML/CSS flows with `/prototype` (see [Prototype Canvas Guide](src/canvas/prototype.md)), and reclaim disk space from `debug`, `local`, and `release` Cargo target caches directly in **Settings**.

## On-Device Voice Dictation

Press **⌃Space** (or click the mic button) in the composer to dictate prompts completely locally—no cloud transcription required:

- **Apple SpeechAnalyzer (`chat-voice`)**: Bundled native Swift helper using on-device macOS speech recognition with live volatile previews.
- **Handy Local Metal STT**: Streams 16 kHz PCM into `handy --transcribe-worker` with optional two-stage streaming preview (TinyASR / Parakeet) followed by a Qwen3-ASR refine pass, spoken filler-word stripping, theme-synced live recording dock, and audio chimes.

## Themes, Frosted Glass & Ambient Effects

Press **⌘K** to jump to any tab, thread, file, or command, or **⌘K ⌘T** to open the **Color Theme** picker with live hover and keyboard preview across segregated Light and Dark palettes.

<table>
  <tr>
    <td align="center">
      <img src="assets/screenshots/theme-dark.png" alt="Dark theme workspace">
      <br>
      <sub>Dark theme workspace</sub>
    </td>
    <td align="center">
      <img src="assets/screenshots/theme-light.png" alt="Light theme workspace with segregated Color Theme picker">
      <br>
      <sub>Light theme workspace with segregated Color Theme picker</sub>
    </td>
  </tr>
</table>

- **51 Built-In Themes**: 20 light themes and 31 dark themes—including atmospheric gradient palettes (`Cosmos`, `Aurora`, `Dusk`, `Ember`, `Tide`, `Void Eclipse`, `Velvet Sunset`, `Bioluminescent`, `Solar Flare`, `Ultraviolet`, `Morning Mist`, `Apricot`, `Matcha`).
- **Metal Frosted Glass &amp; Motion**: Custom patched GPUI Metal `MPSImageGaussianBlur` window vibrancy on macOS, fluid cushion/spring motion (respecting `CHAT_REDUCE_MOTION`), notification sound themes, and toggleable **Snow** (with composer rim drift and typing bounce) or **Shooting Stars** overlays.

## iPhone Companion

Read threads, inspect context, and reply from your phone while Chat++ is open on your Mac over end-to-end encrypted peer-to-peer `iroh` QUIC connections—no relay account or port forwarding required. See [iPhone Companion Setup &amp; Pairing](mobile/README.md).

## Keyboard Shortcuts

<details>
<summary>View core shortcuts</summary>

| Shortcut | Action |
|---|---|
| `⌘K` | Open Command Launcher (tabs, threads, files, commands) |
| `⌘K` then `⌘T` | Open Color Theme picker with live preview |
| `⌘⇧K` · `⌘⇧Space` | Open Spotlight-style Quick Composer (`⌘↵` to run in background) |
| `⌘N` / `⌘O` / `⌘W` | New thread / Add project / Close tab |
| `⌘B` / `⌘L` | Toggle left sidebar / Toggle right side panel |
| `⌘1`–`⌘7` | Jump to Monitor (`⌘1`/`⌘2`), Changes (`⌘3`), Files (`⌘4`), Budget (`⌘5`), Skills (`⌘6`), Repos (`⌘7`) |
| `⌘J` · `⌃\`` | Toggle embedded terminal |
| `⌃Space` | Start / stop on-device voice dictation (`Esc` cancels) |
| `⌘↵` | Steer an active turn immediately (from composer) |
| `Tab` | Accept `/` command or `@` mention, or toggle Build ↔ Plan mode |
| `⌘F` / `⌘⇧O` | Find in thread / Fuzzy-find file in project |
| `F12` / `⇧F12` | LSP Go to Definition / Find References (`⌃-` / `⌃⇧-` back/forward) |
| `⌘,` | Open Settings |

</details>

## Quick Start

Download the latest signed &amp; Apple-notarized macOS `.dmg` or `.zip` from [GitHub Releases](https://github.com/Elvis020/chat/releases), or build from source (requires macOS and Rust 1.88+):

```sh
cargo run
```

To build with the fast optimized `local` profile, code-sign, and install `Chat++.app` into `/Applications`:

```sh
./scripts/install-app.sh
```

Once installed, click the self-update arrow in the bottom-right status bar to rebuild, install, and restart Chat++ cleanly after active turns finish.

## Technical Documentation

- [Technical Architecture](docs/architecture.md) — GPUI workspace, ACP agent bridge, SQLite/FTS5 store, Gitflow graph, read-only LSP, voice helper, and `iroh` P2P transport
- [Development &amp; Build Guide](docs/development.md) — code signing, `local` build profile, test suites, migrations, and environment variables
- [iPhone Companion](mobile/README.md) — iOS SwiftUI app and Rust C-ABI bridge (`chat-bridge`)
- [Prototype Canvas Spec](src/canvas/prototype.md) — `.chat/canvases/` layout, tokens, and screen authoring
