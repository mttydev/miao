# ADR：miao-forge 凭据优先级与多账号解析策略

状态：已冻结（Sprint 0，2026-12-27）。来源：《miao + mtty 体验跃升总体优化规划》Sprint 1。
实现落点：`crates/miao-forge`（新 crate）；凭据读取复用 `crates/miao-credential` 与 `crates/miao-engine/src/credential.rs` 既有存储。

## 1. 决策

`ForgeProvider` 的认证解析按以下**固定优先级链**执行，第一条可用即停止：

1. `GH_TOKEN` / `GITHUB_TOKEN` 环境变量（CI 与显式覆盖场景）；
2. 引擎凭据库（`miao-credential` store，OAuth 或 key，含过期检查与 broker 刷新）；
3. `gh auth token` 只读探测（spawn 一次 `gh`，仅在 `gh` 存在时；结果只在内存中使用，**不落盘、不写入凭据库**）；
4. 以上全部缺失 → 返回显式"未认证"错误并引导登录，**绝不匿名降级**（私有仓库请求注定失败，静默降级只会制造误导性错误）。

## 2. 多账号解析

同一 host 可配置多个账号，按**请求上下文**解析，优先级从高到低：

1. `repo`：Session 工作区的 origin remote 命中的账号；
2. `owner`：仓库 owner 名匹配的账号；
3. `host`：企业版实例（GHES）匹配该 host 的账号；
4. `active`：用户显式设置的活跃账号（协议命令 `RepoAccounts` 可查询与切换）。

解析结果（账号标识、来源层级）随 API 响应返回，便于 UI 展示"当前以哪个账号执行"；切换账号是显式动作，不做自动漂移。

## 3. 安全边界

- token 只在 Rust 宿主层读取与使用；不进日志、事件帧、前端缓存或模型上下文；所有错误与调试输出经统一脱敏（含 `Authorization` 头、`token`/`ghp_`/`github_pat_` 字面量）。
- `gh auth token` 探测的 stderr 与 stdout 同样脱敏；`gh` 不存在或探测失败直接落到第 4 步，不重试。
- 凭据库写入只发生在用户显式登录流程；探测值永不写入。

## 4. 缓存与预算

- REST 响应走常驻 `reqwest` 连接池（HTTP/2），叠加短 TTL + ETag 条件请求缓存（规划门禁：缓存命中 < 20 ms）。
- 分页列表命令有硬上限，防止大仓库拖垮 UI 线程；所有网络调用 `tokio` 异步，严禁阻塞协调线程。

## 5. 验收门禁

- 凭据优先级单测：四级链各自的命中与降级路径。
- 脱敏单测：错误消息、日志、缓存键不含 token 字面量。
- 多账号解析单测：repo > owner > host > active 四级命中。
- 无 `gh` 环境（PATH 探测失败）全功能可用。

## 6. 落地状态（2026-12-27，随 #3821/#3826 修正）

首版实现（`crates/miao-engine/src/forge.rs`）与本 ADR 的两处偏差，按落地现实记录：

1. **凭据库层（第 2 级）已落地**：解析链现为 env → 引擎凭据库（`github` 集成的 key 行，非过期）→ `gh` CLI 探测 → 显式失败；`RepoAccounts` 逐层列出各行的 label 与 login。仅 github.com 行被查询，GHES 仍走 `GH_ENTERPRISE_TOKEN`。
2. **只读公开仓库允许匿名**：读命令在无凭据时仍可请求公开仓库（应答带 `authenticated: false` 供 UI 标注）；**写命令（PrCreate/PrComment/PrMerge/PrClose）永远要求已解析凭据**，空链在引擎侧显式拒绝并给出修复指引，不发注定失败的请求。本 ADR 第 1 节"绝不匿名降级"据此收窄为"绝不匿名写"。
