# ADR：内嵌浏览器（Chrome 进程池）与 Preview Tunnel 安全边界

状态：已冻结（Sprint 0，2026-12-27）。来源：《miao + mtty 体验跃升总体优化规划》Sprint 2。
实现基线：`crates/miao-engine/src/browser.rs`（现状：每次调用起一个 headless Chrome + CDP websocket，动作 Open/Screenshot/Eval/Snapshot/Click/Type，`enabled_by_env` 门控）。

## 1. 决策

把按调用启停的 headless Chrome 升级为**常驻受控进程池**，并提供远程 Preview Tunnel；两者都受以下硬边界约束。

## 2. Chrome 进程池资源上限

1. **并发上限**：池内浏览器实例数默认 ≤ 2，每实例并发页 ≤ 4；超限请求排队并回报位置，不静默扩容。
2. **内存上限**：每实例 RSS 软上限（默认 512 MiB，可配置）；超限先回收空闲页，仍超限则回收实例，正在执行的页按 CDP 错误显式失败。
3. **空闲回收**：实例空闲超过阈值（默认 5 分钟）自动关闭；空闲态 CPU 必须 ≈ 0（无 poll 轮询、无心跳流量）。
4. **生命周期归属**：池属于引擎进程，引擎退出即全树终止（沿用现有进程组 SIGKILL 路径）；绝不安装守护进程。
5. **工具面**：`browser_open/navigate/snapshot/click/type/scroll/eval/screenshot` 为 Session 作用域工具；`browser_eval` 默认关闭，显式 opt-in 且受 workspace 白名单约束。

## 3. 网络边界

1. **默认禁止私网访问**：CDP 层拦截对 RFC1918/loopback/link-local 的请求，按 workspace 声明或用户白名单放行本地 dev server 预览。
2. **配置驱动放行**：白名单是显式配置项（workspace 级 + 用户级），UI 展示当前生效白名单；无"临时全放行"开关。
3. **凭据隔离**：浏览器 profile 目录按 workspace 隔离，不与引擎凭据库共享任何存储。

## 4. Preview Tunnel（Session 在远端时）

1. 桌面预览远端 `localhost` 端口必须经**单连接鉴权隧道**（每次预览会话一个连接、一个一次性凭据）转发，不开放端口监听面。
2. 隧道建立失败（网络不可达、鉴权拒绝、远端端口未监听）**显式报错并停在错误态**；绝不静默回退到本机 loopback 渲染——回退会让"看到的不是远端真实状态"变成无声的错误源。
3. 隧道带宽与连接数有上限；Session 结束即关闭全部隧道连接。

## 5. 桌面 WebView 内嵌（Tauri 侧）

桌面面板嵌入系统 WebView（WKWebView/WebView2）加载 tunnel/本地预览 URL；WebView 只做渲染与元素拾取脚本注入，**不承载任何业务状态**（单一业务协议红线）。元素拾取输出 selector + 精简 HTML + 关键 computed styles + 截图，走受管 Blob 引用，不塞事件帧。

## 6. 验收门禁

- 空闲 CPU ≈ 0 的测量脚本与 CI 门槛。
- 私网拦截矩阵测试（白名单内/外 × 各私网段）。
- Tunnel 失败显式报错、不回退 loopback 的端到端测试。
- 池上限测试：第 N+1 个请求排队且可取消；实例空闲回收后资源归零。

## 7. 落地状态（2026-12-27，随 #3836/#3838 修正）

切片 1（`crates/miao-engine/src/browser_pool.rs` + `browser.rs` 拆分）已落地，与本 ADR 的三处偏差按现实记录：

1. **loopback 默认放行**：本 ADR §3.1 的严格读法是 loopback 一并默认拦截；落地默认放行 127.0.0.1/localhost（本地 dev server 预览是该工具的核心场景），`MIAO_BROWSER_PRIVATE_STRICT=1` 恢复严格语义，`MIAO_BROWSER_ALLOW_PRIVATE_HOSTS` 显式放行任意主机。
2. **RSS 上限为 acquire 时采样**：macOS 无 /proc，RSS 检查在 macOS 上不生效（返回 None 即跳过）；上限判定放在 acquire 路径而非后台轮询，以保证空闲池 CPU ≈ 0。
3. **页并发语义**：现版每实例一次驱动一个 action（同 profile 的并发调用在槽位上排队），"每实例并发页 ≤ 4" 的多页语义留给后续切片。

`browser_eval` 门控（§5 工具面：默认关闭、`MIAO_BROWSER_EVAL=1` 显式 opt-in）已随切片 2 落地；空闲 CPU 测量脚本为 `script/browser-idle-cpu.sh`，CI 门禁待基线稳定后接入。
