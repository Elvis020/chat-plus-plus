<p align="center">
  <img src="assets/icon/AppIcon.png" width="136" alt="Chat++ icon">
</p>

<h1 align="center">Chat++</h1>

<p align="center">
  <strong>A native macOS agent workspace built in Rust &amp; GPUI — a fork of <a href="https://github.com/blackmann/chat">Chat</a>.</strong><br>
  Projects, coding agents, diffs, terminal, and live context intelligence in one fast window.
</p>

<p align="center">
  <a href="#workspace--multi-agent-chat">Product Tour</a> ·
  <a href="https://github.com/Elvis020/chat/releases">Releases</a> ·
  <a href="#quick-start">Quick Start</a> ·
  <a href="docs/architecture.md">Architecture</a> ·
  <a href="docs/development.md">Development</a> ·
  <a href="mobile/README.md">iPhone Companion</a>
</p>

---

## Why Chat++

Chat++ is an extended fork of [Chat](https://github.com/blackmann/chat) that brings your repositories, coding agents (Claude Code, Codex, Antigravity, or any ACP CLI), diffs, terminal, and token budget into a single native macOS app—built for steering complex engineering work without tab sprawl or blind context burn.

## Workspace & Multi-Agent Chat

<table>
  <tr>
    <td width="240" valign="top">
      <img src="assets/screenshots/workspace-sidebar.png" alt="Project and thread sidebar with activity heatmap">
    </td>
    <td valign="top">
      <ul>
        <li><strong>Project &amp; Thread Sidebar</strong>: Organize repositories with pinned threads, project emojis, an activity heatmap, automatic expiry cleanup, and quick filters across All, Pinned, and Heavy sessions.</li>
        <li><strong>Seamless Agent Handoff</strong>: Switch agents mid-thread with an undoable divider. Carry over a compact brief (or let the current agent write one via <strong>Hand off with a note</strong>) and resume prior sessions with only the new delta when you switch back.</li>
        <li><strong>Ephemeral <code>/btw</code> Side-Questions</strong>: Ask quick read-only questions alongside an active thread without polluting its context window or interrupting a running turn.</li>
        <li><strong>Message Queue &amp; Steer</strong>: Queue follow-ups while an agent is working, edit or drag-reorder them in place, or click <strong>Steer</strong> to inject into the active turn.</li>
        <li><strong>Subagent Cards &amp; Custom Mentions</strong>: Track subagent tool steps in structured activity cards, discover custom <code>@agent</code> definitions automatically, and drop files or dictate prompts directly in the composer.</li>
      </ul>
    </td>
  </tr>
</table>

## Context, Memory & Token Intelligence

Inspect and control everything entering your agent's context window from the right-hand **Context** panel:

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

- **Live Budget &amp; Spike Telemetry**: Track instructions, skills, tools, chat history, cache hit rate, output volume, and per-turn token spikes in real time.
- **Native Codebase Indexer**: Zero-token eligibility gate and local AST/IR indexing for large repositories, compatible with the companion [codebase-indexer-extended](https://github.com/Elvis020/codebase-indexer-extended) docs workflow.
- **ACE Memory &amp; Self-Tuning**: Per-project memory with secret redaction, conservative contradiction superseding, outcome attribution, and optional [`ztk`](https://github.com/codejunkie99/ztk) shell output compression.

## Code, Diffs & Git Workflow

<p align="center">
  <img src="assets/screenshots/git-workflow.jpg" alt="Commit graph and Changes panel with double-row summary bar">
</p>

- **Changes Panel &amp; Commit Graph**: Review staged, unstaged, and conflicted files with line stats, switch branches from the summary bar, stash changes, or browse history in the interactive **Commit Graph**.
- **Inline Diffs &amp; LSP Navigation**: Inspect file and Git diffs in tabs—including side-by-side or stacked image diffs—with jump-to-definition and symbol navigation.
- **Embedded Terminal &amp; Prototypes**: Run commands in the built-in terminal or launch **Prototypes** (`/prototype`) to design and preview multi-screen HTML flows inside the app. See the [Prototype Canvas Guide](src/canvas/prototype.md).

## Themes & Ambient Effects

Press **⌘K** to jump to any tab, thread, file, or command, or **⌘K ⌘T** to open the **Color Theme** picker with live hover and keyboard preview across segregated Light and Dark themes.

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

- **51 Built-In Themes**: 20 light themes and 31 dark themes—including gradient palettes (`Cosmos`, `Aurora`, `Dusk`, `Ember`, `Void Eclipse`, `Velvet Sunset`, `Morning Mist`, `Apricot`, `Matcha`) and frosted-glass window blur on macOS.
- **Ambient Overlays**: Toggle **Snow** (with composer rim drift and typing bounce) or **Shooting Stars** from **Settings → Appearance** or the **⌘K** launcher.

## iPhone Companion

Read threads, inspect context, and reply from your phone while Chat++ is open on your Mac over peer-to-peer `iroh`. See [iPhone Companion Setup &amp; Pairing](mobile/README.md).

## Quick Start

Download the latest signed macOS `.dmg` or `.zip` from [GitHub Releases](https://github.com/Elvis020/chat/releases), or build from source:

```sh
cargo run
```

To build, code-sign, and install `Chat++.app` into `/Applications`:

```sh
./scripts/install-app.sh
```

Once installed, use the self-update arrow in the bottom-right status bar to rebuild, install, and restart Chat++ cleanly after active turns finish.

## Technical Documentation

- [Technical Architecture](docs/architecture.md) — GPUI workspace, ACP agent bridge, SQLite/FTS5 store, Gitflow graph, read-only LSP, and `iroh` P2P transport
- [Development &amp; Build Guide](docs/development.md) — code signing, `local` build profile, test suites, migrations, and environment variables
- [iPhone Companion](mobile/README.md) — iOS SwiftUI app and Rust C-ABI bridge (`chat-bridge`)
- [Prototype Canvas Spec](src/canvas/prototype.md) — `.chat/canvases/` layout, tokens, and screen authoring
