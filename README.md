<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/mark-dark.png?v=20261203">
    <img src="docs/images/mark.png?v=20261203" alt="miao" width="72">
  </picture>
</p>
<p align="center">
  <strong>miao</strong>
</p>
<p align="center">Your models. Your workflow. Less wasted context.</p>
<p align="center">
  <a href="README.md">English</a> | <a href="README.zh.md">简体中文</a> | <a href="README.tr.md">Türkçe</a>
</p>
<p align="center">
  <a href="https://mtty.dev/miao">Website</a> · <a href="#the-miao-ecosystem">Ecosystem</a> · <a href="#quick-start">Quick start</a> · <a href="#why-miao">Why miao</a> · <a href="docs/guide.en.md">Guide</a> · <a href="https://github.com/mttydev/miao/releases">Releases</a> · <a href="#related-projects">Related projects</a>
</p>

---

**miao is an open-source Rust AI agent and full-stack workspace ecosystem** spanning the terminal (**miao**), an AI-native GPU terminal & lightweight ADE (**mtty**), a native three-pane coding studio (**MiaoDesktop**), and a native iOS/Android client for end-to-end encrypted computer control and mobile AI workflows (**Miao Remote**).

Every piece shares the same engineering focus: **your choice of models, context efficiency, durable sessions, visible cost, and seamless continuity across computers and phones.**

miao is derived from [opencode](https://github.com/anomalyco/opencode), but it has replaced the inherited runtime with a V2 core of its own, rewritten the engine, terminal UI and CLI in Rust, and built dedicated desktop and mobile clients. [More than a fork](#more-than-a-fork) lists what was rebuilt.

## The miao Ecosystem

Use any component on its own, or combine them into a single multi-device AI workflow:

| Product | What it is | Stack & Platforms | Best for | Links |
| --- | --- | --- | --- | --- |
| **miao** | Open-source AI agent (CLI & TUI) | Rust (macOS, Linux, Windows) — zero Node/Bun runtime | Fast terminal coding, multi-model workflows, scripts & long-running tasks | [mtty.dev/miao](https://mtty.dev/miao) · [Releases](https://github.com/mttydev/miao/releases) |
| **mtty** | AI-native GPU terminal, lightweight ADE & remote bridge | Rust, `wgpu` + `glyphon` (macOS, Linux, Windows) | Running multiple CLI agents (`miao`, `agy`, `claude`, `codex`, `gemini`) side by side with status, search & SSH | [mtty.dev/mtty](https://mtty.dev/mtty) · [mttydev/mtty](https://github.com/mttydev/mtty) |
| **MiaoDesktop** | Native three-pane AI coding studio | Tauri 2 + bundled Rust `miao` sidecar (macOS `.dmg`, Windows `.exe` / `.zip`) | Visual studio workflow: multi-workspace tasks, inline approvals, Git diffs/PRs/worktrees & embedded shell | [mtty.dev/desktop](https://mtty.dev/desktop) · [Downloads](https://github.com/mttydev/miao/releases/latest) |
| **Miao Remote** | Native mobile remote control + standalone mobile AI toolbox | Swift/SwiftUI (iOS TestFlight) · Kotlin/Compose (Android APK) | Controlling your computers' terminals & AI CLIs from anywhere, plus offline-capable mobile AI with cloud sync | [mtty.dev/remote](https://mtty.dev/remote) · [Downloads](https://mtty.dev/downloads) |

### 1. `miao` — Native Rust AI Agent (CLI & TUI)

- **Native Rust speed, zero runtime bloat**: Engine, TUI, and CLI compile to a standalone native binary—no Node.js or Bun required to run a release.
- **Model freedom without vendor lock-in**: Connect OpenAI, Anthropic, DeepSeek, Command Code, or custom OpenAI-compatible/Anthropic providers; switch models and reasoning effort mid-session, or assign specialist models per agent.
- **Steer & queue long tasks**: Durable V2 prompt admission lets you add requirements while the agent is working (delivered at the next safe provider-turn boundary) or explicitly queue follow-ups for when the current run settles.
- **Multi-agent collaboration & durable sessions**: Delegate scoped work to specialist subagents, message sibling project sessions (`list_sessions` / `send_message`), and resume, fork, or export sessions anytime (`/resume`, `miao -c`, `miao export`).
- **Context & cost control**: Context Epochs preserve reusable prompt-cache prefixes; per-turn token, TTFT, cache, and cost telemetry stay visible; opt-in autonomous loops enforce cost, token, turn, and wall-clock budgets alongside MCP, LSP, and an opt-in OS bash sandbox.

### 2. `mtty` — AI-Native Terminal, Lightweight ADE & Remote Terminal

- **GPU-rendered terminal with serious SSH support**: Built in Rust (`wgpu` + `glyphon`) with tabs, recursive split panes, Kitty keyboard protocol, CJK layout, SSH `ControlMaster` session reuse, and automatic remote `terminfo` bootstrap.
- **Multi-agent pane awareness**: Automatically tracks agent state per pane (`working`, `waiting for you`, `done`, `error`) across `miao`, `agy` (Antigravity), `claude` (Claude Code), `codex`, and `gemini`, notifying you when input is needed and dispatching queued prompts when a pane goes idle.
- **Lightweight ADE without heavy IDE overhead**: Includes a line-numbered source viewer with jump highlights, Markdown preview with clickable links, command-palette file & content search, recent-file jump, and a right-hand details panel for working directory, agent state, and command history.
- **Native bridge to mobile**: Exposes a scriptable MTP control plane (`mtty-cli`) and built-in Remote Control entry so every terminal pane can be seamlessly taken over from your phone.

### 3. `MiaoDesktop` — Native Three-Pane AI Coding Studio

- **All-in-one desktop install**: Ships as a standalone Tauri 2 app (macOS Apple Silicon / Intel `.dmg`, Windows NSIS `.exe` and portable `.zip`) with the Rust `miao` engine bundled as a sidecar—download and start coding immediately.
- **Three-pane visual workflow**:
  - **Left**: Workspace switcher with isolated per-folder SQLite session ledgers, Git branch pills, pinned/grouped tasks, Goal Resume, and subagent panels.
  - **Center**: Streaming reasoning and collapsible tool calls, interactive **Approval cards** (`Allow Once` / `Allow Always` / `Deny`) and **Question cards**, drag-and-drop/paste screenshots, `@` file mentions, `/` commands, plus instant **Build / Plan** and **Ask / Auto** toggles.
  - **Right (Inspector)**: Live step timeline, document preview modal, embedded workspace shell, and live API balance / 24h spend tracking.
- **First-class Git workflow & hot-mounted Creator Widgets**: Review syntax-colored unified diffs beside the chat, Commit / Push / Create PR in one click, open files in VS Code, switch isolated Git worktrees, and hot-mount AI-generated HTML/CSS/JS mini-tools straight into the right-hand toolbox.

### 4. `Miao Remote` — Mobile Remote Control & Standalone AI Toolbox (iOS & Android)

- **Zero-config, end-to-end encrypted computer control**: Sign in with the same GitHub account on desktop and mobile via `mhub` (or run your own self-hosted relay) to auto-discover multiple Windows / macOS / Linux machines with no public IP or manual tunneling required.
- **Full terminal & multi-CLI takeover on the go**: Control live `mtty` panes and active `miao` / `agy` / `claude` / `codex` / `gemini` sessions from your phone—including real-time runtime switching (`miao` ↔ shell `exit`), permission & multi-select question cards, `/usage` & slash commands, and high-speed LAN direct transfer or E2EE relay file upload/download with native preview (images, PDF, SVG, and virtualized long Markdown).
- **Powerful standalone mobile AI workbench (even without a computer)**:
  - Works out of the box with account models or BYOK (OpenAI / ChatGPT OAuth, DeepSeek, Anthropic, Volcano Engine, custom APIs).
  - Native mobile utilities built right into chat: **photo-to-PDF, PDF merge/split, OCR**, **native LaTeX math rendering**, **inline card/chart image rendering (`render_image`)**, **native SVG preview (render/source toggle)**, **voice dictation**, and **concurrent background sessions with auto-resume**.
  - **Cross-device iOS ↔ Android cloud sync**: Automatically syncs local conversations, custom groups, and chat files/images up to **25 MB** across your devices.

## Open-Source Positioning & Sustainability

**miao is an open-source engineering workbench — not a token reseller.**

- **100% Free & Open-Source Local Core**: The Rust `miao` engine, CLI/TUI, `MiaoDesktop`, and `mtty` are free and open source under the MIT licence. Bring your own API keys (OpenAI, Anthropic, DeepSeek, Volcano Engine, or custom endpoints) or existing external subscriptions at **zero markup**.
- **Optional Zero-Config Models**: Built-in discounted DeepSeek via `miao.biz` is simply a convenience option for users who prefer not to manage API keys themselves.
- **What Paid Cloud Features Fund (Obsidian Sync Model)**: Running real servers costs real money. Managed cloud features that require bandwidth and encrypted storage — **E2EE cross-device session sync, large artifact/file cloud storage, multi-host low-latency relay, and live session handoff** — are free during beta and will transition to an optional **miao Cloud / Pro** tier (or free with self-hosted `mhub` anytime).

## See it in action

![Current miao terminal UI: an inline edit diff, response and context telemetry](docs/images/miao.png?v=20261203)

The terminal and browser captures below are synced from [mtty.dev](https://mtty.dev/miao#screens) (refreshed 2026-12-03) and use an **illustrative session** imported into the real application without a model request.

| Choose your provider                                                                             | Review in the browser                                                                                             |
| ------------------------------------------------------------------------------------------------ | ----------------------------------------------------------------------------------------------------------------- |
| ![Browsing available services in the provider picker](docs/images/miao-providers.gif?v=20261203) | ![Browser workspace with an expanded code diff and a draft follow-up prompt](docs/images/miao-web.png?v=20261203) |

| Compact interactive mode · development preview                                                                  | Review before allowing an edit · development preview                                                                                        |
| --------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------- |
| ![Mini demo with task progress, an edit diff and a multi-select question](docs/images/miao-mini.gif?v=20261203) | ![Mini edit-permission prompt showing the diff and Allow once, Allow always and Reject choices](docs/images/miao-permission.png?v=20261203) |

More short, controllable demos: **[miao on mtty.dev](https://mtty.dev/miao#screens)**.

## Why miao

### Choose the model that fits the work

Use multiple providers in one interface, switch models within a session, and configure specialist agents with their own models and permissions. The provider catalog and custom provider configuration let you choose for reasoning quality, speed, or price rather than rebuilding your workflow around one vendor.

### Keep long tasks moving—and steer as you go

Add a requirement while the agent is working. V2 saves the input before scheduling execution and brings it into the conversation at a safe provider-turn boundary. Explicit queued inputs wait until the current work would otherwise become idle. You can refine the task without starting another conversation or interrupting every tool call.

### Give collaboration its own context

Delegate a scoped task to a specialist subagent and continue that subagent session later. V2 also provides `list_sessions` and `send_message`: agents can discover and message other sessions in the same project, subject to permissions. Research and focused investigations can live in their own conversations while the main session keeps the overall objective.

### See where your tokens and money go

Per-turn usage, estimated cost, time to first token, and prompt-cache telemetry make performance visible. Context Epochs preserve an immutable system-context baseline and admit changes chronologically, helping keep cache prefixes reusable. Optional output pruning, compaction tuning, cache TTL, and session budgets give you controls for longer tasks.

Cost estimates use configured model rates and provider currency metadata. They are useful for understanding a session; your provider's billing remains authoritative.

### Keep a record you can continue and inspect

V2 uses durable prompt admission and an event-backed session history. List, reopen, fork, and export sessions instead of treating each terminal window as a disposable chat. Large tool results are bounded in model context, with full output retained in temporary files when available.

Durable history does **not** imply automatic execution recovery after a crash: unfinished provider work requires an explicit resume, and arbitrary commands are not guaranteed to run exactly once.

## Built for everyday engineering

| What you need                         | What miao provides                                                                                          |
| ------------------------------------- | ----------------------------------------------------------------------------------------------------------- |
| Understand an unfamiliar repository   | File reading, search, project instructions, skills, and specialist subagents                                |
| Implement and verify a change         | File edits and patches, shell commands, optional LSP diagnostics and formatting                             |
| Compare models without changing tools | In-session model selection, provider configuration, per-agent models and reasoning variants where supported |
| Work through a larger task            | Todos, mid-task input, durable sessions, and an opt-in autonomous continuation loop                         |
| Connect your own tools                | Local and remote MCP servers, custom commands, skills, and plugins                                          |
| Review and reuse work                 | Diffs, session forks, history export, and permission prompts                                                |
| Integrate with another application    | HTTP server, browser UI, CLI automation, and generated Promise / Effect clients in the workspace            |

**Try a concrete task:** “Find the cause of this failing test, fix it, run the relevant checks, and explain the diff.” Then add a constraint while it works: “Preserve the public API and avoid new runtime dependencies.”

## Quick start

Install on macOS or Linux with the bash script, or on Windows from PowerShell:

```powershell
irm https://mtty.dev/miao/install.ps1 | iex   # Windows: PowerShell 5.1 or 7
```

Windows terminal rendering is still being verified; see the [Windows verification notes](docs/windows-vt-verification.en.md).

Windows binaries are currently unsigned.

```bash
curl -fsSL https://mtty.dev/miao/install | bash   # redirects to this repo's install script

miao providers login          # choose a provider and connect your account / API key
cd /path/to/project
miao                          # start the terminal UI
```

Inside the TUI, use `ctrl+p` for the command palette or `ctrl+x m` for model selection. Run `miao models` to inspect available models.

```bash
miao run "Explain this repository's architecture and identify its main entry points"
miao web                      # open the browser interface
miao upgrade                  # update the release binary
```

The installer places the release command at `~/.miao/bin/miao`. Start with the [guide](docs/guide.en.md) for configuration, permissions, MCP, LSP, and troubleshooting.

## Longer tasks, with limits

The V2 autonomous loop is opt-in. It continues while todos remain open, with iteration and stall guards. A budget bounds cost, tokens, provider turns, or wall-clock time: state it for the Session in configuration, or state one for a Goal with the `goal` tool. At four fifths spent the run is warned with what is left, and at the limit it stops at the next provider-turn boundary — the message you already sent stays queued for the next run, and the model is never switched. Money counts only what a provider reported, so a note that makes a money claim says when a turn carried no charge and the remaining amount is a lower bound. An agent's own `budget` is a different bound: it caps the provider-billed tokens accumulated over one prompt, so a long orchestration prompt can reach it while its context window is nearly empty. Every reminder names the quantity that fired, and a spent allowance prints the window's occupancy and the compaction threshold beside the tally. It is not a hard cap on a provider bill or on a turn already in flight.

```jsonc
{
  "loop": { "enabled": true, "max_iterations": 25 },
  "budget": { "cost_usd": 5, "turns": 40, "wallclock_ms": 3600000 },
  "compaction": { "prune": true },
}
```

`cost.budget_usd` remains supported as the money axis of the same budget.

Place this in `.miao/miao.jsonc` for a project or `~/.config/miao/miao.jsonc` globally. These settings are optional; see the [configuration guide](docs/guide.en.md#4-configuration) before tuning them.

## Remote Control

Open Remote Control on the computer — the current entry is mtty's top-right control — and sign in with the same GitHub account as the phone. The phone then discovers online computers through mhub; pairing invitations remain for older clients and independently approved devices. The legacy WeChat/QQ connectors and local IM session Router have been removed. See [Remote Control](docs/remote-control.en.md), [Runtime behavior](docs/runtime.md) and [relay setup](packages/engine-ts/remote-control/README.md).

## Performance work you can inspect

These benchmarks date from the stage when Rust only accelerated individual operations inside the TypeScript product; the engine, TUI and CLI were rewritten in Rust afterwards (see [More than a fork](#more-than-a-fork)). Selected recorded measurements, on the same machine using release builds and medians:

| Isolated operation                     | TypeScript baseline | Rust native | Speedup |
| -------------------------------------- | ------------------- | ----------- | ------- |
| Edit fuzzy match, 12k lines            | 0.76 ms             | 0.39 ms     | 1.9×    |
| Patch Unicode normalization, 20k lines | 13.06 ms            | 5.21 ms     | 2.5×    |
| Git status, 10 files                   | 12.3 ms             | 1.0 ms      | 11.9×   |

These are **component benchmarks, not end-to-end task speedups or comparisons with today's upstream release**. The primitives behind them did not leave with the V1 tools: V2's `edit` and `apply_patch` call the same native matching and derivation whenever the addon is loaded, which it is by default, and `MIAO_NATIVE=0` falls back to the TypeScript implementations. The addon also backs the opt-in OS sandbox runner, and in-process Git status is wired behind the same flag. See the [recorded component benchmarks](docs/native-benchmarks.en.md).

### Public baseline: startup, memory, idle cost, crash recovery

Measured 2026-10-02 on an Apple M2 with 16 GB RAM, macOS 26.5. Each run launches the compiled TUI in a
160×45 tmux pane in an empty git repository and waits until the prompt renders. The two builds ran
alternately, 6 starts and 2 two-minute idle runs each. Other agents were running on the machine (1-minute load
average 3.5–12.4), so treat the absolute numbers as an upper bound; the comparison is like for like.

| Metric                             | 0.0.31 release | `main` @ `a230e1302` | Phase 0 target |
| ---------------------------------- | -------------- | -------------------- | -------------- |
| Launch to prompt (median of 6)     | 2.27 s         | 1.82 s               | < 2.5 s        |
| CPU time spent reaching the prompt | 3.3 s          | 2.4 s                | —              |
| RSS when the prompt appears        | ~1,080 MB      | ~700 MB              | —              |
| RSS after 2 minutes idle           | 1,240–1,380 MB | 853 MB               | < 600 MB       |
| CPU while idle (minutes 1–2)       | 2.0–2.6 %      | 2.2–2.3 %            | < 1 %          |

Crash recovery (0.0.31): killing the process with `SIGKILL` while a `bash` tool call was running lost no
messages; `miao -c` reopened the session and the next prompt continued it. Three gaps remain: the interrupted
tool call still shows as running until the next turn starts, the child process it started keeps running, and
nothing resumes automatically.

Idle RSS and idle CPU still miss the Phase 0 targets; see [specs/architecture.md](specs/architecture.md).

## More than a fork

miao started from opencode's code. Since then it has replaced what decides how the agent runs, and where:

- **A new session core (V2).** The inherited V1 runtime, its tools and its routes were removed. V2 replaced them with durable prompt admission, event-backed history, Context Epochs, steer and queue delivery, and Location-scoped tools.
- **A Rust product.** The session engine (`crates/miao-engine`), the terminal UI (`crates/miao-tui`) and the CLI (`crates/miao-cli`) are written in Rust. Since v0.3.44 a release is one native binary that links the engine and runs the TUI in the same process; the TypeScript CLI and TUI were retired in that release and the rest of the TypeScript product stack was removed in v0.3.60. Separate Rust crates provide the OS sandbox, credential refresh and a tree-sitter code graph.
- **Clients beyond the terminal.** miao added a desktop app and native iOS, Android and HarmonyOS apps. The desktop app runs the same binary as a local sidecar; the mobile apps reach a computer's sessions through Remote Control and also run an assistant on the device.

| Surface                                                          | Where                                                                    | Written in                                            | Status                                       |
| ---------------------------------------------------------------- | ------------------------------------------------------------------------ | ----------------------------------------------------- | -------------------------------------------- |
| Session engine: sessions, tools, permissions, providers, context | `crates/miao-engine`                                                     | Rust                                                  | Ships in the `miao` release                  |
| Terminal UI and CLI                                              | `crates/miao-tui`, `crates/miao-cli`                                     | Rust                                                  | Ships in the `miao` release                  |
| OS sandbox, credential daemon, code graph                        | `crates/miao-sandbox`, `crates/miao-credential`, `crates/miao-codegraph` | Rust                                                  | Linked into the engine                       |
| Desktop app (`MiaoDesktop`)                                      | `apps/desktop`                                                           | Tauri 2 shell in Rust + bundled Rust `miao` sidecar   | macOS `.dmg` & Windows `.exe`/`.zip` in releases |
| iOS (`Miao Remote`)                                              | `apps/ios`                                                               | Swift, SwiftUI                                        | TestFlight builds from `main`                    |
| Android (`Miao Remote`)                                          | `apps/android`                                                           | Kotlin, Jetpack Compose                               | `miao-android.apk` attached to each release      |
| HarmonyOS                                                        | `apps/harmonyos`                                                         | ArkTS                                                 | In development; core tests run in CI         |

TypeScript is still used for the browser and desktop renderer and for the shared protocol, schema and client packages. It no longer forms the terminal product: the engine and TUI in a release need no Node or Bun runtime.

## Status and architecture

miao is pre-1.0. The V1 session runtime and its legacy `/session/*` routes have been removed, so every shipped client runs the single V2 core. V2 uses Location-scoped tools, durable inboxes, event-backed history, and Context Epochs; the release binary runs it on the Rust engine (see [More than a fork](#more-than-a-fork)). Local execution coordination is process-local; clustered execution and automatic crash continuation are not implemented.

| Capability                                                                     | Availability                                                          |
| ------------------------------------------------------------------------------ | --------------------------------------------------------------------- |
| V2 sessions, prompt admission, context epochs, project-local session messaging | Implemented                                                           |
| Autonomous continuation, cost budgets, pruning and compaction tuning           | Opt-in; behavior varies by setting                                    |
| Code Mode (`MIAO_EXPERIMENTAL_CODE_MODE=1`)                                    | Experimental                                                          |
| OS sandbox for bash                                                            | V2; opt-in through `sandbox` config or `MIAO_SANDBOX=1` (macOS/Linux) |
| Legacy database migration (`miao db backfill` / `compact` / `restore`)         | Retained for databases written before V2                              |
| Generated clients and embedded Effect host                                     | Private workspace packages; API still evolving                        |

### From V1 to V2

V1 was the session runtime miao inherited from opencode; V2 is miao's rewritten core. The V1 session runtime, its legacy tools, and the `/session/*`, `/permission/*`, `/question/*`, and `/sync/*` routes have been removed, so all shipped clients run V2. Two compatibility surfaces remain: the database migration layer that reads history written before V2, and the non-session legacy routes still being migrated to `/api/*`.

| Concern                                                      | Status                                                   |
| ------------------------------------------------------------ | -------------------------------------------------------- |
| Session execution, tools, permissions                        | V2 only                                                  |
| `/session/*` routes and legacy session methods in the JS SDK | No longer served by the server                           |
| Old `message` / `part` tables                                | Read by `miao db backfill`; dropped by `miao db compact` |
| Portable export and import (`miao export` / `import`)        | Retained                                                 |
| Configuration written in the old shape                       | Still read by the V2 config loader                       |
| Non-session legacy routes (`/config`, `/mcp`, `/lsp`, …)     | Still served; `/api/*` migration in progress             |

See [specs/v2/v1-retirement.md](specs/v2/v1-retirement.md) and [specs/architecture.md](specs/architecture.md).

Use `miao` for releases, `miao-dev` for source iteration, and `miao-preview` for compiled checkout validation. New source features may not yet be in the installed release.

## Related projects

### Local defaults and optional services

miao runs locally without a miao or OpenCode account. Connect your chosen model provider directly with its API key or supported OAuth method.

- Model metadata comes only from miao's catalog at mtty.dev. The website builds it from public [models.dev](https://models.dev) data and miao-maintained providers (currently Command Code); the runtime does not fall back to models.dev. Builds bundle a snapshot for offline startup. Pin a source with `MIAO_MODELS_URL`, or select an exact catalog with `MIAO_MODELS_PATH`.
- [Command Code](https://commandcode.ai) is available as a subscription provider: connect it with `miao auth login commandcode` (browser-assisted) or `CMD_API_KEY`, and its models are discovered from the account at runtime.
- Release notes and updates come from [mttydev/miao releases](https://github.com/mttydev/miao/releases).
- Session sharing and share-URL imports have been removed. Use `miao export` / `miao import` for portable session files; legacy `enterprise.url` configuration does not enable sharing.
- MIAO has no Console account or organization support. `MIAO_CONSOLE_URL` only exposes Console OAuth for the OpenCode provider integration; a custom server can specify `MIAO_CONSOLE_CLIENT_ID`.
- OpenCode Zen / Go remain optional third-party model providers, with their actual OpenCode service names and endpoints.

| Project | What it is | Links |
| --- | --- | --- |
| **miao** (this repository) | Native Rust AI agent (CLI & TUI), plus `MiaoDesktop` and `Miao Remote` clients | [mtty.dev/miao](https://mtty.dev/miao) · [docs](https://mtty.dev/docs/miao) · [mttydev/miao](https://github.com/mttydev/miao) |
| **mtty** | GPU-rendered Rust terminal, lightweight ADE, and remote terminal bridge (macOS, Linux, Windows) | [mtty.dev/mtty](https://mtty.dev/mtty) · [mttydev/mtty](https://github.com/mttydev/mtty) |
| **MiaoDesktop** | Native Tauri 2 three-pane coding studio with bundled Rust `miao` engine | [mtty.dev/desktop](https://mtty.dev/desktop) · [Releases](https://github.com/mttydev/miao/releases/latest) |
| **Miao Remote** | Native iOS & Android remote control and standalone mobile AI toolbox | [mtty.dev/remote](https://mtty.dev/remote) · [Downloads](https://mtty.dev/downloads) |
| **mtty.dev / miao.biz** | Official websites, guides, downloads, and cloud relay / wallet services | [mtty.dev](https://mtty.dev) · [miao.biz](https://miao.biz) |

miao and mtty are separate projects, and each works without the other. Run miao inside an mtty pane and it reports its state (working, waiting for you, done, error) to mtty, which badges the pane, notifies you when the agent needs you, and sends your queued prompt when it goes idle. Outside mtty the report does nothing. `miaotty` was a personal macOS prototype of that terminal and has been replaced by mtty.

## Documentation and development

- [Usage guide](docs/guide.en.md) · [使用指南](docs/guide.zh.md)
- [Providers and models](docs/providers.en.md) · [Remote Control](docs/remote-control.en.md)
- [Why choose miao?](docs/why-miao.en.md) — use cases, current state, and direction
- [Open-source agent comparison](docs/agent-comparison.en.md) — eight workflows, source evidence, and boundaries
- [Release workflow](docs/release.en.md) — versions, builds, and publishing
- [Runtime design](CONTEXT.md) · [V2 specifications](specs/v2) — session, context, and client contracts

Building `miao` needs a Rust toolchain; the web and desktop renderer needs [Bun](https://bun.sh):

```bash
bun install
bun run dev
# Run checks in the package you changed, for example:
cd packages/app
bun typecheck
```

## Acknowledgements and license

miao is derived from [opencode](https://github.com/anomalyco/opencode), whose MIT-licensed code provides a substantial part of this project. We thank the opencode authors and contributors for that foundation. miao is maintained as a separate project, with its own development direction and releases. Since then miao has rebuilt the session core, rewritten the engine, terminal UI and CLI in Rust, and added its own desktop and mobile clients; [More than a fork](#more-than-a-fork) has the details.

miao is released under the MIT License. [LICENSE](LICENSE) preserves both the miao authors’ and opencode’s copyright notices and the MIT permission notice. Keep these notices with copies or substantial portions of the software. Third-party components retain their respective licenses and notices.

See [project origins and licensing](docs/attribution.en.md) for source attribution and the relationship to optional services.
