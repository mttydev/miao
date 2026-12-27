<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/mark-dark.png?v=20261203">
    <img src="docs/images/mark.png?v=20261203" alt="miao" width="72">
  </picture>
</p>
<p align="center">
  <strong>miao</strong>
</p>
<p align="center">模型由你选，工作持续推进，少浪费上下文。</p>
<p align="center">
  <a href="README.md">English</a> | <a href="README.zh.md">简体中文</a> | <a href="README.tr.md">Türkçe</a>
</p>
<p align="center">
  <a href="https://mtty.dev/zh/miao">官网</a> · <a href="#miao-生态全家桶">生态全家桶</a> · <a href="#快速开始">快速开始</a> · <a href="#为什么选择-miao">为什么选择 miao</a> · <a href="docs/guide.zh.md">使用指南</a> · <a href="https://github.com/mttydev/miao/releases">下载版本</a> · <a href="#相关项目">相关项目</a>
</p>

---

**miao 是一套围绕开源 Rust AI 智能体构建的全栈工作台生态**，覆盖终端智能体（**miao**）、AI 原生 GPU 终端与轻量 ADE（**mtty**）、三栏原生图形化开发工作室（**MiaoDesktop**），以及端到端加密的 iOS / Android 远程控制与随身 AI 工具箱（**Miao Remote**）。

整个生态坚持同一条工程主线：**模型由你选、上下文高效复用、会话持久可续、费用透明可控，并把多台电脑与手机连成一套无缝协同的工作台。**

miao 衍生自 [opencode](https://github.com/anomalyco/opencode)，但继承来的运行时已被自研 V2 内核取代：引擎、终端界面和 CLI 均以 Rust 重写，并新增了原生桌面端和移动端客户端。具体重写了哪些部分，见[不只是一个 fork](#不只是一个-fork)。

## miao 生态全家桶

四个核心产品既可以**各自独立使用**，也能组合成「**电脑多 Agent 并发干活 + 桌面可视审阅 + 手机随时远程接管与随身 AI**」的完整闭环：

| 产品 | 定位 | 技术栈与平台 | 最适合的场景 | 链接 |
| --- | --- | --- | --- | --- |
| **miao** | 开源 Rust AI 智能体（CLI / TUI） | Rust（macOS、Linux、Windows），零 Node/Bun 依赖 | 轻量高速终端编程、多模型切换、自动化脚本与长任务 | [mtty.dev/zh/miao](https://mtty.dev/zh/miao) · [下载版本](https://github.com/mttydev/miao/releases) |
| **mtty** | AI 原生 GPU 终端 + 轻量 ADE + 远程终端桥接 | Rust、`wgpu` + `glyphon`（macOS、Linux、Windows） | 多窗格并发运行 `miao` / `agy` / `claude` / `codex` / `gemini`，并随时接管 | [mtty.dev/zh/mtty](https://mtty.dev/zh/mtty) · [mttydev/mtty](https://github.com/mttydev/mtty) |
| **MiaoDesktop** | 原生三栏图形化 AI 开发工作室 | Tauri 2 + 内置 Rust `miao` Sidecar（macOS `.dmg`、Windows `.exe`/`.zip`） | 偏好可视化工作流：多工作区任务、行内审批、Git Diff/PR/Worktree 与内嵌终端 | [mtty.dev/zh/desktop](https://mtty.dev/zh/desktop) · [下载最新版](https://github.com/mttydev/miao/releases/latest) |
| **Miao Remote** | 原生移动端远程控制 + 独立随身 AI 工具箱 | Swift/SwiftUI（iOS TestFlight）· Kotlin/Compose（Android APK） | 手机随时接管多台电脑终端与 AI，离线/不连电脑也是全能手机 AI 工作台 | [mtty.dev/zh/remote](https://mtty.dev/zh/remote) · [下载页](https://mtty.dev/zh/downloads) |

### 1. `miao` — 原生 Rust AI 终端智能体（CLI & TUI）

- **纯 Rust 独立运行，启动快、零外部运行时依赖**：引擎、TUI 和 CLI 编译为原生二进制，无需安装 Node.js 或 Bun 即可直接运行。
- **多模型自由组合，不锁死单一厂商**：统一接入 OpenAI、Anthropic、DeepSeek、Command Code 与自定义供应商；会话中途可随时换模型、调推理强度，也可为不同子代理分别指定模型与权限。
- **长任务中途可插话、可排队**：V2 持久化输入箱让你在代理干活期间直接补充新要求（在安全的模型轮次边界注入），或显式排队下一条提示词等待本轮结束自动续跑。
- **多代理协作与可恢复历史**：支持子代理委派、同项目跨会话通信（`list_sessions` / `send_message`），以及 `/resume` 恢复历史会话、`miao -c` 续接、分支（fork）和可移植导出导入。
- **上下文与成本工程**：Context Epoch 稳定缓存前缀提高提示缓存命中率；实时展示逐轮 token、首字延迟、缓存和估算费用；支持按需开启自治循环与费用/轮次/时长预算上限，兼容 MCP、LSP 及可选 OS Bash 沙箱。

### 2. `mtty` — AI 原生终端、轻量 ADE 与远程终端底座

- **高性能 GPU 终端 + 强化 SSH 远程终端**：基于 Rust（`wgpu` + `glyphon`）打造，支持多标签、递归分屏、Kitty 键盘协议、中日韩宽字符排版、SSH `ControlMaster` 会话复用与远程 `terminfo` 自动引导。
- **多 Agent 窗格状态编排**：原生感知每个窗格里运行的 `miao`、`agy`（Antigravity）、`claude`（Claude Code）、`codex`、`gemini` 等 AI 状态（工作中 / 等待你确认 / 已完成 / 出错），需要输入时主动提醒，并支持任务执行中预先排队下一条提示。
- **带一点轻量 ADE 能力，不臃肿**：内置带行号和跳转高亮的源码阅读器、Markdown 预览与链接跳转、命令面板里的文件/内容全文检索、最近文件快速跳转，以及右侧工作区/代理状态/命令历史面板。
- **原生打通手机远程控制**：通过可脚本化的 MTP 控制面（`mtty-cli`）与内置 Remote Control 入口，把电脑上的每一个终端窗格无缝暴露给手机端实时接管。

### 3. `MiaoDesktop` — 原生三栏 AI 开发工作室

- **下载即用，免配环境**：独立 Tauri 2 桌面应用（提供 macOS Apple Silicon / Intel `.dmg`、Windows 安装包 `.exe` 与免安装便携版 `.zip`），直接内置原生 Rust `miao` 引擎，无需手动装 CLI。
- **经典三栏协作界面**：
  - **左栏**：多项目文件夹切换（每个工作区独立 SQLite 会话账本与 Git 分支标识）、会话置顶与分组、Goal 长任务续跑与子代理面板。
  - **中栏**：流式思考过程与可折叠工具调用、行内**权限审批卡片**（单次允许 / 始终允许 / 拒绝）和**交互式提问卡片**、拖拽/粘贴截图、`@` 引用文件、`/` 快捷指令，以及 **Build / Plan** 模式与 **Ask / Auto** 权限一键切换。
  - **右栏（Inspector）**：实时执行步骤、文档预览弹窗、内嵌工作区终端，以及 API 余额与 24 小时消费统计。
- **完整 Git 工作流 & AI 热挂载工具箱（Creator Widgets）**：在对话旁直接审阅语法高亮 Unified Diff，一键 Commit / Push / 创建 PR、在 VS Code 中打开、切换隔离的 Git Worktree；还能让 AI 生成纯原生 HTML/CSS/JS 小工具并自动热挂载到右侧工具箱里直接使用。

### 4. `Miao Remote` — iOS / Android 远程控制与随身 AI 工具箱

- **免公网 IP、端到端加密的远程电脑控制**：电脑与手机登录同一个 GitHub 账号即可通过 `mhub` 自动发现并加密直连/中继多台 Windows / macOS / Linux 电脑（亦支持完全自建中继）。
- **随时接管电脑终端与各类 AI CLI**：手机端直接操控电脑上的 `mtty` 终端与 `miao` / `agy` / `claude` / `codex` / `gemini` 会话——支持 AI 模式与终端 `exit` 瞬时状态同步、权限审批与多选题交互、`/usage` 等快捷斜杠指令，以及局域网高速直传 / 加密中继双向文件传输与原生预览（图片、PDF、SVG、超长 Markdown 虚拟化渲染）。
- **不连电脑也是全能手机 AI 工作台**：
  - 支持国内版 `miao.biz` 钱包免配 Key 开箱即用（含谷时半价计费与消费明细），也支持自带 OpenAI（含 ChatGPT OAuth）、DeepSeek、Anthropic、火山引擎及自定义 API。
  - 对话内原生集成高频效率工具：**拍照/图片转 PDF、PDF 合并拆分、OCR 识字**、**原生 LaTeX 数学公式渲染**、**前端卡片/图表生图（`render_image`）**、**原生 SVG 渲染与源码切换预览**、**语音输入**，以及**多会话后台独立并发与断点续传**。
  - **iOS ↔ Android 跨设备云同步**：同账号自动同步本地对话、自定义分组以及最大 **25 MB** 的对话文件与图片。

## 开源定位与可持续商业模式

**miao 是开源工程工作台，不是卖 Token 的 API 中转站。**

- **本地全功能永久免费开源**：Rust `miao` 引擎、CLI/TUI、`MiaoDesktop` 与 `mtty` 全部按 MIT 协议开源，支持**零抽成自由接入你自己的 API Key**（OpenAI / Anthropic / DeepSeek / 火山引擎 / 自定义端点）或已有订阅。
- **可选的免配模型通道**：内置 `miao.biz` 折扣 DeepSeek 只是为不想折腾 API Key 的用户提供的贴成本便利入口，绝不绑定模型。
- **为真正好用的云端体验付费（Obsidian Sync 模式）**：跨端同步、大文件存储和低延迟中继本身有真实的服务器与带宽成本——**跨设备端到端加密 Session 同步、大文件云端托管、多主机高速中继与活体会话迁移**目前处于**内测限免期**，后续将以透明的 **miao Cloud / Pro** 分级覆盖云端基础设施成本；同时**始终保留开源自托管 Hub 免费使用**。

## 看看实际界面

![当前 miao 终端界面：行内编辑 diff、回复和上下文遥测](docs/images/miao.png?v=20261203)

下方终端与浏览器截图同步自 [mtty.dev](https://mtty.dev/zh/miao#screens)（2026-12-03 刷新），使用导入真实应用的**示例会话**展示，未为采集调用模型。

| 选择模型供应商                                                               | 在浏览器里审阅                                                                      |
| ---------------------------------------------------------------------------- | ----------------------------------------------------------------------------------- |
| ![打开供应商选择器，浏览可用服务](docs/images/miao-providers.gif?v=20261203) | ![浏览器工作区：展开代码 diff，并准备后续提示](docs/images/miao-web.png?v=20261203) |

| 紧凑交互模式 · 开发预览                                                            | 允许编辑前先看 diff · 开发预览                                                                           |
| ---------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------- |
| ![mini 演示：任务进度、编辑 diff 和多选问题](docs/images/miao-mini.gif?v=20261203) | ![mini 编辑权限确认：diff，以及单次允许、始终允许和拒绝选项](docs/images/miao-permission.png?v=20261203) |

更多可暂停的短演示：**[mtty.dev 上的 miao](https://mtty.dev/zh/miao#screens)**。

## 为什么选择 miao

### 按任务选择模型，保留熟悉的工作流

在同一个界面连接多个供应商，随时切换会话模型，也可以为专门的代理设置各自的模型和权限。模型目录与自定义供应商配置，让你按推理能力、响应速度或价格做选择，减少切换工具和重新建立上下文的成本。

### 长任务持续推进，中途也能补充要求

代理执行时，你仍然可以提交新要求。V2 会先持久化输入，再调度执行，在安全的模型轮次边界把补充要求带入会话；显式排队的输入则等当前工作即将空闲时再处理。无需另开对话，也不必为每一次工具调用停下来重新交代任务。

### 把专项工作交给拥有独立上下文的代理

通过子代理委派一个范围明确的任务，后续还可以继续同一个子会话。V2 提供 `list_sessions` 和 `send_message`，代理能在权限约束下发现并联系同项目的其他会话。把调研、排查等专项工作放进独立对话，主会话保持对整体目标的关注。

### 看清 token、缓存和费用花在哪里

逐轮用量、估算费用、首 token 延迟和提示缓存遥测，让性能有据可查。Context Epoch 保持一段会话内的系统上下文基线不变，把变化按时间顺序引入，帮助复用缓存前缀。工具输出裁剪、压缩调优、缓存 TTL 和会话预算均可按需配置，为长任务提供更多成本控制手段。

费用按配置的模型费率和供应商货币信息估算，方便理解会话开销；实际扣费以供应商账单为准。

### 工作记录可以继续，也可以检查和复用

V2 使用持久化输入与事件记录保存会话。你可以查看、重新打开、分叉和导出会话，让工作记录不局限于某一个终端窗口。过大的工具输出在模型上下文中受到限制，完整内容在可用时保留到临时文件。

保存历史不代表崩溃后自动续跑：未完成的模型执行需要显式恢复，也不保证任意命令严格只执行一次。

## 面向日常工程工作的能力

| 你要完成的事       | miao 提供的能力                                                           |
| ------------------ | ------------------------------------------------------------------------- |
| 理解陌生仓库       | 文件读取、搜索、项目指令、技能、专项子代理                                |
| 实现功能并验证     | 文件编辑与补丁、Shell 命令、可选 LSP 诊断和格式化                         |
| 比较模型而不换工具 | 会话内模型切换、自定义供应商、按代理配置模型、受支持模型的推理档位        |
| 推进较大的任务     | 待办、中途补充要求、持久化会话、可选自治续跑                              |
| 接入自己的工具     | 本地与远程 MCP、自定义命令、技能、插件                                    |
| 检查并复用工作成果 | 差异查看、会话分叉、历史导出、权限确认                                    |
| 接入其他应用       | HTTP 服务、浏览器界面、CLI 自动化、工作区内生成的 Promise / Effect 客户端 |

**可以从这样一个任务开始：**「找到这个测试失败的原因，修复它，运行相关检查，并解释代码差异。」执行中再补充：「保持公共 API 不变，不引入新的运行时依赖。」

## 快速开始

macOS / Linux 用下面的 bash 脚本安装；Windows 在 PowerShell 里运行：

```powershell
irm https://mtty.dev/miao/install.ps1 | iex   # Windows：PowerShell 5.1 或 7
```

Windows 终端里的显示仍在验证中，见 [Windows 验证说明](docs/windows-vt-verification.zh.md)。

目前 Windows 二进制尚未签名。

```bash
curl -fsSL https://mtty.dev/miao/install | bash   # 跳转到本仓库的 install 脚本

miao providers login          # 选择供应商，连接账户或 API Key
cd /path/to/project
miao                          # 启动终端界面
```

在 TUI 内用 `ctrl+p` 打开命令面板，或用 `ctrl+x m` 选择模型。`miao models` 可以列出可用模型。

```bash
miao run "解释这个仓库的架构，找出主要入口"
miao web                      # 打开浏览器界面
miao upgrade                  # 更新正式版
```

安装脚本把正式版放到 `~/.miao/bin/miao`。配置、权限、MCP、LSP 和排障说明见 [使用指南](docs/guide.zh.md)。

## 给长任务设置执行边界

V2 自治循环需要显式开启：待办仍未完成时继续推进，同时受迭代次数和停滞检测约束。预算可以针对费用、token、模型轮次或实际耗时：在配置里为会话声明一份，或用 `goal` 工具为某个 Goal 单独声明。花掉五分之四时会带剩余量告警一次，达到上限则在下一个模型轮次边界停止——你已经发送的消息仍留在队列里等下一轮，模型也不会被切换。金额只统计供应商自己上报的收费，所以涉及金额的提示会说明某一轮是否没有报价、剩余量只是下界。代理自己的 `budget` 是另一种边界：它限制的是同一次 prompt 内累计的供应商计费 token，因此长编排会话可能先用完它，而上下文窗口还很空。每条提醒都会写明触发的是哪一计量，计费额度用尽时还会在总额旁列出窗口占用与压缩阈值。它不是供应商账单的硬上限，也不会截断正在执行的请求。

```jsonc
{
  "loop": { "enabled": true, "max_iterations": 25 },
  "budget": { "cost_usd": 5, "turns": 40, "wallclock_ms": 3600000 },
  "compaction": { "prune": true },
}
```

`cost.budget_usd` 仍然可用，等同于同一份预算的金额轴。

项目配置放在 `.miao/miao.jsonc`，全局配置放在 `~/.config/miao/miao.jsonc`。这些设置都是可选的，调优前请查看 [配置参考](docs/guide.zh.md#4-配置参考)。

## 远程会话接入

在电脑端打开 Remote Control（当前入口是 mtty 右上角的远程控制），用与手机相同的 GitHub 账号登录；手机即可通过 mhub 发现在线电脑，旧客户端和独立设备仍可使用配对邀请。旧微信/QQ连接器和本机 IM 会话 Router 已移除。详见[远程控制](docs/remote-control.zh.md)、[Runtime 行为](docs/runtime.md) 和[中继配置](packages/engine-ts/remote-control/README.md)。

## 有数据，也有明确边界的性能优化

这些基准记录于 Rust 只在 TypeScript 产品里加速单个操作的阶段；此后引擎、终端界面和 CLI 也改用 Rust 重写（见[不只是一个 fork](#不只是一个-fork)）。以下摘自已有的同机实测记录，采用 release 构建与中位数：

| 独立操作                     | TypeScript 基线 | Rust 原生 | 提速  |
| ---------------------------- | --------------- | --------- | ----- |
| edit 模糊匹配，12k 行        | 0.76 ms         | 0.39 ms   | 1.9×  |
| patch Unicode 归一化，20k 行 | 13.06 ms        | 5.21 ms   | 2.5×  |
| git status，10 个文件        | 12.3 ms         | 1.0 ms    | 11.9× |

这些是**组件级基准，不代表整个任务的提速，也不是与当前上游版本的对比**。V2 的 edit／apply_patch 在 addon 已加载时调用原生匹配与派生，正常安装默认启用；`MIAO_NATIVE=0` 可改用 TypeScript 实现。addon 同时用于可选的 OS 沙箱；进程内 Git status 也在同一开关后面。完整数据和可用范围见[组件基准](docs/native-benchmarks.zh.md)。

## 不只是一个 fork

miao 起步于 opencode 的代码。此后，决定智能体如何运行、在哪里运行的部分都已重做：

- **全新的会话内核（V2）。** 继承的 V1 运行时、旧工具和旧路由已删除，V2 用持久化输入、事件记录、Context Epoch、steer／queue 两种投递方式，以及按 Location 限定的工具取而代之。
- **Rust 实现的产品。** 会话引擎（`crates/miao-engine`）、终端界面（`crates/miao-tui`）和 CLI（`crates/miao-cli`）都用 Rust 编写。自 v0.3.44 起，发布物是单个原生二进制：引擎链接其中，TUI 在同一进程内运行；TypeScript 的 CLI 和 TUI 在该版本退役，其余 TypeScript 产品栈于 v0.3.60 移除。OS 沙箱、凭据刷新和基于 tree-sitter 的代码图谱各自是独立的 Rust crate。
- **终端之外的客户端。** miao 新增了桌面端，以及 iOS、Android、鸿蒙原生应用。桌面端把同一个二进制作为本机 sidecar 运行；移动端通过 Remote Control 操作电脑上的会话，也能在设备上运行智能体。

| 界面                                       | 位置                                                                     | 实现语言                                   | 状态                           |
| ------------------------------------------ | ------------------------------------------------------------------------ | ------------------------------------------ | ------------------------------ |
| 会话引擎：会话、工具、权限、供应商、上下文 | `crates/miao-engine`                                                     | Rust                                       | 随 `miao` 发布                 |
| 终端界面与 CLI                             | `crates/miao-tui`、`crates/miao-cli`                                     | Rust                                       | 随 `miao` 发布                 |
| OS 沙箱、凭据守护进程、代码图谱            | `crates/miao-sandbox`、`crates/miao-credential`、`crates/miao-codegraph` | Rust                                       | 链接进引擎                     |
| 桌面端（`MiaoDesktop`）                    | `apps/desktop`                                                           | Tauri 2 外壳（Rust）+ 内置 Rust `miao` Sidecar | 每个版本附带 macOS `.dmg` 与 Windows `.exe`/`.zip` |
| iOS（`Miao Remote`）                       | `apps/ios`                                                               | Swift、SwiftUI                                 | 由 `main` 自动发布 TestFlight 构建                 |
| Android（`Miao Remote`）                   | `apps/android`                                                           | Kotlin、Jetpack Compose                        | 每个版本附带 `miao-android.apk`                    |
| 鸿蒙                                       | `apps/harmonyos`                                                         | ArkTS                                      | 开发中，CI 运行 core 测试      |

浏览器与桌面端的渲染层，以及共享的 protocol、schema、client 包仍然使用 TypeScript；终端产品已不再由它构成：发布版里的引擎和 TUI 不需要 Node 或 Bun 运行时。

## 当前状态与架构

miao 处于 pre-1.0。V1 会话运行时及其旧 `/session/*` 路由已删除，所有已发布客户端都运行单一 V2 内核。V2 采用按 Location 限定的工具、持久化输入箱、事件记录与 Context Epoch，发布二进制中由 Rust 引擎执行（见[不只是一个 fork](#不只是一个-fork)）。执行协调目前限于本进程，尚未实现集群执行和崩溃后自动续跑。

| 能力                                                       | 可用状态                                                       |
| ---------------------------------------------------------- | -------------------------------------------------------------- |
| V2 会话、持久化输入、Context Epoch、项目内会话消息         | 已实现                                                         |
| 自治续跑、费用预算、输出裁剪与压缩调优                     | 按需开启；各设置行为不同                                       |
| Code Mode（`MIAO_EXPERIMENTAL_CODE_MODE=1`）               | 实验功能                                                       |
| bash 的 OS 沙箱                                            | V2；通过 `sandbox` 配置或 `MIAO_SANDBOX=1` 开启（macOS/Linux） |
| 旧库数据迁移（`miao db backfill` / `compact` / `restore`） | 为 V2 之前的数据库保留                                         |
| 生成的客户端与内嵌 Effect host                             | 私有工作区包，API 仍在演进                                     |

### 从 V1 到 V2

V1 是 miao 从 opencode 继承的会话运行时，V2 是 miao 重写的新内核。V1 会话运行时、旧工具，以及 `/session/*`、`/permission/*`、`/question/*`、`/sync/*` 路由均已删除，所有已发布客户端都运行 V2。仍保留两处兼容面：读取 V2 之前历史的数据库迁移层，以及仍在迁移到 `/api/*` 的非会话旧路由。

| 关注点                                         | 状态                                            |
| ---------------------------------------------- | ----------------------------------------------- |
| 会话执行、工具、权限                           | 仅 V2                                           |
| `/session/*` 路由与 JS SDK 的旧会话方法        | 服务端不再提供                                  |
| 旧的 `message` / `part` 表                     | `miao db backfill` 读取；`miao db compact` 删除 |
| 可移植的导出与导入（`miao export` / `import`） | 保留                                            |
| 旧形状配置                                     | V2 配置加载器仍可读取                           |
| 非会话旧路由（`/config`、`/mcp`、`/lsp` 等）   | 仍在提供；正在迁移到 `/api/*`                   |

见 [specs/v2/v1-retirement.md](specs/v2/v1-retirement.md) 与 [specs/architecture.md](specs/architecture.md)。

日常用 `miao` 正式版，源码迭代用 `miao-dev`，编译验证用 `miao-preview`。源码中的新能力可能尚未包含在已安装的发行版里。

## 本地运行与可选服务

miao 无需项目账号即可本地运行；连接模型时使用你选择的供应商的 API Key 或受支持的 OAuth。

- 模型元数据只读取 mtty.dev 的目录，网站从公开 models.dev 数据和 miao 维护的供应商生成它；运行时不回退到 models.dev。构建带离线快照，可用 `MIAO_MODELS_URL` 或 `MIAO_MODELS_PATH` 指定来源。
- 会话分享与分享 URL 导入已移除。通过 `miao export` / `miao import` 传递会话文件；旧 `enterprise.url` 配置不会启用分享。
- Remote Control 使用你部署的 Hub，并为某个窗口显式启用；模型执行仍在本地。见[远程控制](docs/remote-control.zh.md)。

## 相关项目

| 项目 | 是什么 | 链接 |
| --- | --- | --- |
| **miao**（本仓库） | 原生 Rust AI 终端智能体（CLI / TUI），并包含 `MiaoDesktop` 与 `Miao Remote` 客户端源码 | [mtty.dev/zh/miao](https://mtty.dev/zh/miao) · [文档](https://mtty.dev/zh/docs/miao) · [mttydev/miao](https://github.com/mttydev/miao) |
| **mtty** | Rust GPU 渲染的 AI 原生终端、轻量 ADE 与远程终端桥接（macOS、Linux、Windows） | [mtty.dev/zh/mtty](https://mtty.dev/zh/mtty) · [mttydev/mtty](https://github.com/mttydev/mtty) |
| **MiaoDesktop** | 基于 Tauri 2 + 内置 Rust `miao` 引擎的原生三栏图形化开发工作室 | [mtty.dev/zh/desktop](https://mtty.dev/zh/desktop) · [下载最新版](https://github.com/mttydev/miao/releases/latest) |
| **Miao Remote** | 原生 iOS / Android 端到端加密远程控制与随身 AI 工具箱 | [mtty.dev/zh/remote](https://mtty.dev/zh/remote) · [下载页](https://mtty.dev/zh/downloads) |
| **mtty.dev / miao.biz** | 官网、新手手册、客户端下载与云端中继/算力平台 | [mtty.dev](https://mtty.dev/zh/) · [miao.biz](https://miao.biz) |

miao 与 mtty 是两个独立项目,任意一个都可以单独使用。在 mtty 的窗格里运行 miao 时,miao 会把自己的状态(工作中、等待你、已完成、出错)上报给 mtty;mtty 据此给窗格加徽章、在代理需要你时通知你,并在它空闲时发出你排队的提示。离开 mtty,上报不产生任何作用。`miaotty` 是这个终端的个人 macOS 原型,已由 mtty 取代。

## 文档与开发

- [使用指南](docs/guide.zh.md) · [Usage guide](docs/guide.en.md)
- [供应商与模型](docs/providers.zh.md) · [远程控制](docs/remote-control.zh.md)
- [为什么选择 miao](docs/why-miao.zh.md) —— 场景、当前状态与演进方向
- [开源代理对比](docs/agent-comparison.zh.md) —— 八种工作流、源码证据与边界
- [发布流程](docs/release.zh.md) —— 版本、构建与发布
- [运行时设计](CONTEXT.md) · [V2 规格](specs/v2) —— 会话、上下文与客户端契约

构建 `miao` 需要 Rust 工具链，网页与桌面端渲染层需要 [Bun](https://bun.sh)：

```bash
bun install
bun run dev
# 在修改的包目录内执行检查，例如：
cd packages/app
bun typecheck
```

## 致谢与许可

miao 衍生自 [opencode](https://github.com/anomalyco/opencode)，项目中相当一部分代码来自其 MIT 授权的实现。感谢 opencode 作者与贡献者提供的基础。miao 作为单独的项目维护，有自己的开发方向与发布版本。此后 miao 重建了会话内核，用 Rust 重写了引擎、终端界面和 CLI，并新增了自己的桌面端与移动端客户端，详见[不只是一个 fork](#不只是一个-fork)。

miao 采用 MIT 许可证。[LICENSE](LICENSE) 保留 miao 作者和 opencode 的版权声明，以及 MIT 授权声明。分发软件副本或其中的实质性部分时，请一并保留这些声明。第三方组件继续适用各自的许可证和声明。

项目来源及可选服务的关系见[项目来源与许可](docs/attribution.zh.md)。
