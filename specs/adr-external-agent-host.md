# ADR：External Agent Host 边界与能力诚实契约

状态：已冻结（Sprint 0，2026-12-27）。来源：《miao + mtty 体验跃升总体优化规划》Sprint 0/3。
实现基线：`crates/miao-engine/src/acp_client.rs`（stdio JSON-RPC 2.0，一次性委派 turn，`miao.json` 的 `"acp"` 段注册）。

## 1. 决策

miao 作为 **外部 Agent 宿主**（External Agent Host）：外部 ACP agent（Claude Code、Codex、Gemini、agy 等）以 miao 的子进程运行，miao 提供会话编排、审批 UI、用量聚合与委派入口，但**绝不把外部 agent 伪装成 miao 自有 Session**。

## 2. 边界（不可妥协）

1. **进程边界**：外部 agent 是独立子进程，退出随 stdio EOF / 宿主信号清理（沿用 `acp_client::run` 现有生命周期）；miao 不做外部 agent 的常驻看护，不做静默重启。
2. **权限天花板**：外部 agent 的有效权限 = `min(发起 Session 权限, ACP 握手声明能力, 用户策略)`。子进程不得继承超出发起方的文件、网络或凭据访问；宿主侧凭据（API key、token）不注入外部 agent 环境除非该 agent 配置显式声明。
3. **身份区分**：外部会话在存储、UI、事件流中显式标注来源 agent；与 miao 自有 Session 不共用 transcript 格式，不参与 miao 的 checkpoint/回滚承诺。
4. **凭据零泄漏**：外部 agent 的 stderr、事件帧、前端缓存与模型上下文中不得出现凭据；日志在宿主侧统一脱敏。

## 3. 能力诚实契约

UI 只渲染 ACP 握手真实声明的能力：

- 未声明 `session/load` → 不提供历史恢复入口（灰显并说明原因），不从 miao 存储伪造历史；
- 未声明权限模式 → 每次工具调用走宿主审批流，不提供"自动批准"以外的快捷态；
- 未声明回滚 → 回滚入口只作用于 miao 侧文件/工作区，明确告知不影响外部会话内部状态；
- 探测到的能力与实际行为不符（例如声明只读却尝试写入）→ 宿主拦截并记录，不静默放行。

## 4. 与 ACP Registry 的关系（Sprint 3 落地）

Registry 解析、流式下载、sha256 校验、原子安装到 `~/.miao/tools/<agent>/<version>` 全部在 Rust 宿主层完成；安装来源与信任信息透传给 UI。`miao acp add/list/remove` 是唯一的安装管理入口。

## 5. 验收门禁

- 权限矩阵测试：外部 agent 无法越级访问发起方没有的资源。
- 能力矩阵测试：四种未声明能力（load/权限/回滚/审批）各自灰显且有文案。
- 凭据脱敏单测：外部 agent 全部输出通道不出现凭据字面量。
- 生命周期测试：宿主退出后 N 秒内子进程树终止。
