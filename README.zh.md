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
  <a href="https://mtty.dev/zh/miao">官网</a> · <a href="#快速开始">快速开始</a> · <a href="#为什么选择-miao">为什么选择 miao</a> · <a href="docs/guide.zh.md">使用指南</a> · <a href="https://github.com/mttydev/miao/releases">下载版本</a> · <a href="#相关项目">相关项目</a>
</p>

---

**miao 是一个在终端中与你协作的开源 AI 智能体。** 使用你选择的模型，编写代码、开展调研、管理文件和自动化任务，并随时查看执行进展、上下文用量与费用。

搭配 [mtty](https://github.com/mttydev/mtty)（AI 原生终端与编辑器）使用，可在每个窗格查看智能体状态、在需要输入时收到通知，并在任务运行时排队准备下一条提示。

miao 把重点放在模型周围的工程能力上：**上下文效率、持久化会话、代理协作，以及长任务的执行控制。** 目标是用更少的等待、更少浪费的 token，得到同样有用的结果。

miao 衍生自 [opencode](https://github.com/anomalyco/opencode)，但继承来的运行时已被自研内核取代：引擎、终端界面和 CLI 用 Rust 重写，并新增了桌面端和移动端客户端。具体重写了哪些部分，见[不只是一个 fork](#不只是一个-fork)。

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
| 桌面端                                     | `apps/desktop`                                                           | Tauri 2 外壳（Rust），内含共享的网页渲染层 | 开发中，尚未随版本打包发布     |
| iOS                                        | `apps/ios`                                                               | Swift、SwiftUI                             | 由 `main` 发布 TestFlight 构建 |
| Android                                    | `apps/android`                                                           | Kotlin、Jetpack Compose                    | 每个版本附带 debug APK         |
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

| 项目             | 是什么                                                                                                | 链接                                                                                                                                  |
| ---------------- | ----------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------- |
| **miao**(本仓库) | 在终端中与你协作的 AI 智能体                                                                            | [mtty.dev/miao](https://mtty.dev/zh/miao) · [文档](https://mtty.dev/zh/docs/miao) · [mttydev/miao](https://github.com/mttydev/miao) |
| **mtty**         | 用 Rust 编写、GPU 渲染的终端(macOS、Linux、Windows),能看出每个窗格里的代理正在工作、在等你,还是已完成 | [mtty.dev/mtty](https://mtty.dev/zh/mtty) · [mttydev/mtty](https://github.com/mttydev/mtty)                                         |
| **mtty.dev**     | 两者的官网与文档站                                                                                    | [mtty.dev](https://mtty.dev/zh/)                                                                                                      |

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
