# Checkpoint 审计：现状与规划差距（Sprint 1）

状态：审计结论（2026-12-27）。来源：《miao + mtty 体验跃升总体优化规划》Sprint 1 第 2 项"checkpoint.rs 审计与加固"。
基线：`48822de300`（0.5.53 release commit）。

## 1. 结论（先说差异）

规划要求"turn 级快照采用隐藏 Git ref（`refs/miao/...`）+ 受管 Blob 寻址、文件与对话回滚原子协调、并发冲突检测、有界异步 GC"。**现状四项均未达成**，且当前文件快照模块是死代码：

| 规划要求 | 现状 | 判定 |
| --- | --- | --- |
| turn 级快照，隐藏 Git ref + Blob 寻址 | `crates/miao-engine/src/checkpoint.rs` 是**按文件**的 JSON 快照，落在工作区 `.miao/checkpoints/`，与 git 无任何关联；且**全仓库零调用方**（edit pipeline 未接通它） | 未实现 + 死代码 |
| 绝不污染用户分支/工作区 | 模块未被调用，所以今天没有实际污染；`.gitignore` 只忽略 `.miao-worktrees`，一旦接通，`.miao/checkpoints/` 会以 untracked 身份出现在每个用户仓库的 `git status` 里 | 接通前必须先修 |
| 文件回滚与对话历史回滚原子协调 | 对话级回滚是 SQLite ledger 的消息序列标记（`engine_message.checkpoint` 列 + store 查询），只回滚 provider 上下文，**不触碰文件**；两者没有任何协调点 | 未实现 |
| 并发冲突检测 | 无：`create`/`rewind_last` 都是裸 `std::fs` 读写，last-write-wins | 未实现 |
| 有界异步 GC | 淘汰逻辑存在但为同步 `std::fs`（每次 `create` 内联 evict）；若在 drain 线程调用即违反"协调线程禁同步 IO"硬约束 | 未实现（当前无调用方，暂无实际影响） |

另有一个小问题：`checkpoint.rs` 的 `md5_hash` 实为 FNV-1a（命名误导）。

## 2. 会话级"checkpoint"的真实机制（澄清）

协议中的 checkpoint（`Input.checkpoint`、`engine_message.checkpoint`、`SessionClear`）是**消息序列标记**：标记某条消息序号，回滚时截断 provider 上下文。它不做文件恢复，也不承诺外部 agent 状态。规划里"对 provider/外部会话不支持历史回滚的必须显式拒绝"这条，在 ACP 侧由能力诚实契约（`specs/adr-external-agent-host.md`）覆盖。

## 3. 建议的两步走

1. **止血（小 PR）**：删除或显式接通 `checkpoint.rs`。保留死代码会让"有回滚能力"成为假信心；若保留，接通点应在 `file_mutation.rs` 写前路径，且 `create` 必须移到 `spawn_blocking`。
2. **按规划重建（独立 PR，Sprint 1 内）**：git 仓库走隐藏 ref（`refs/miao/turn/<n>`）+ zlib blob 内容寻址，`git status`/分支零污染；非 git 目录显式降级为仅对话回滚并告知；文件回滚与消息序列回滚走同一事务边界（先写 ref 再截断 ledger，失败即回滚 ref）；淘汰用有界异步任务；并发以 content sha 比对做冲突检测。`.gitignore` 增加 `.miao/checkpoints/`（降级模式残留）。

## 4. 验收门禁（重建 PR 必须带）

- 零污染测试：快照/回滚后 `git status --porcelain` 与分支列表不变，`refs/miao/*` 存在且不进 `refs/heads`。
- 原子性测试：注入 ledger 写失败后 ref 被清除，文件与对话状态一致。
- 冲突测试：回滚目标 sha 与当前文件不符时显式拒绝并报告两侧内容。
- 异步测试：快照写入不在协调线程执行（spawn_blocking 路径）。
- 非 git 目录降级测试：显式回答 + 仅对话回滚生效。
