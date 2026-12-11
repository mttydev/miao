# Native HarmonyOS NEXT Client (`apps/harmonyos`)

HarmonyOS NEXT (API 12+ / Stage Model / ArkTS) client for `miao` & `mtty`, aligned with the iOS and Android feature set:

- **Shared Protocol Core (`apps/harmonyos/core`)**: Pure TypeScript/ArkTS canonical JSON, chunked RPC `ResponseAssembler`, `HostCapabilities`, `fs.list`, `session.command` (`/usage` quota window parser), `session.upload` (LAN bridge filtering + 128 KiB-safe relay chunk sizing), `SessionSelection` (active terminal AI CLI detection), `DictationText` (CJK spacing & spoken punctuation), `InteractiveQuestion` parser, and local assistant web search/HTML helpers. Tested directly via `bun test apps/harmonyos/core/src/core.test.ts`.
- **ArkUI Entry Module (`apps/harmonyos/entry`)**:
  - Official website top-hat cat icon (`app_icon.png`) and animated `MiaoCatMark`
  - ChatGPT-style `SideBarContainer` drawer with persisted host collapse state (`@ohos.data.preferences`)
  - Dedicated full-screen `SettingsPage` with GitHub OAuth callback (`miao://auth`), QR pairing (`miao://pair`), card-based OpenAI-compatible local model config with `#007AFF` Done button, appearance selector, MCP server, and in-app User Guide
  - Remote folder picker (`FolderPickerDialog`), native `/usage` progress popup (`UsageInspectionDialog`), unified multi-select `InteractiveQuestionSheet`, photo + video `PhotoViewPicker`, alphabetical `/` slash-command autocomplete bar, and double-tap inline text selection (`MarkdownMessage`)

## Testing & Building

```sh
# Run protocol & feature parity unit tests on Linux/macOS/Windows with Bun
bun test apps/harmonyos/core/src/core.test.ts
```

Open `apps/harmonyos` in **DevEco Studio 5.0+** (HarmonyOS NEXT SDK API 12+) to sign and build the `.hap` package.
