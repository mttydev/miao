# Worktree 编排 delegate_task：per-session Location 语义设计

状态：设计注记，待定夺（2026-12-27）。来源：《双旗舰规划》Sprint 2 闭环 B（P0）。
前置事实：`delegate_task` 引擎侧尚不存在；`worktree.rs` 已具备 `.miao-worktrees/` 下创建/回收 worktree 的全部机制；`children.rs` 只维护子会话谱系表；V2 架构把 Location 锁在进程级（`SessionRunner`/工具注册表/权限/文件系统均 Location-scoped）。

## 1. 问题

`delegate_task` 的核心价值是**隔离 worktree 里的并行子任务**：多个 worker 在各自的 worktree 里改代码，互不踩踏，完成后聚合。但 V2 的 Location 语义是进程级的——一个引擎进程服务一个工作区，会话没有自己的"工作目录"概念。子会话要落在隔离 worktree 里，就必须回答"工具的 workspace 根从哪来"。

## 2. 三个选项

### A. 同工作区非隔离降级

子会话共享父 Location，仅靠 prompt 约束各自负责的文件集合。

- 改动：零架构改动，纯编排（创建子会话 + admit）。
- 失去隔离本意：两个 worker 改同一文件依然互相覆盖；`git` 状态共享导致回滚/聚合混乱。
- 判定：只能作为**过渡切片**（先打通编排链路），不能作为交付形态。

### B. 受限 per-session Location（推荐）

Session 增加一个可选的 **location 覆盖**，仅允许指向 `.miao-worktrees/<name>/`（worktree.rs 管辖的目录），仅由 delegate 机制创建与回收——不作为通用多工作区机制开放。

- 改动面（明确列出，便于评审）：
  1. `Store` 的 location 读取点：子会话解析出的根 = 覆盖值（已存在的 location 机制是现成的挂点，见 `anchored_sessions`/`repoint_sessions`——worktree.rs 已经在维护"会话锚定在哪个 worktree"的映射）；
  2. 工具的 workspace 根解析：从会话 location 取，而非进程 Location（这是唯一的行为变化点）；
  3. checkpoint/undo 边界：沿用 worktree 内的 git（每个 worktree 是独立 checkout，天然隔离）；
  4. 权限域：继承父会话的权限（天花板 = min(父, 请求, 策略)），不因 worktree 而放宽。
- 隔离真实性：真实（独立 checkout、独立分支、独立 git 状态）。
- 架构约束的兼容性：V2 说"Location-scoped"是防多工作区滥用；B 把覆盖**收窄**为"仅 .miao-worktrees/ 内、仅 delegate 创建、生命周期随子会话"，是受限扩展而非开放。worktree.rs 的 `anchored_sessions`/`repoint_sessions` 表明"会话锚定 worktree"已是引擎既成事实。
- 回收：子会话结束（完成/失败/取消）→ worktree 保留供聚合，Orchestrator 显式回收；孤儿回收走现有 worktree 清理机制（`anchored_sessions` 已能识别无锚定会话）。

### C. 每 worktree 独立引擎进程

每个子会话起独立的 `miao-engine` 进程服务其 worktree，父进程经 IPC 编排。

- 隔离最彻底，但：生命周期管理（谁拉起、谁回收、崩溃归属）、结果聚合、审批流转发全部要跨进程设计；与 V2 "local Session drains process-local" 的规则冲突，需要显式豁免注记。
- 判定：编排收益不成比例，留给"remote worktree/多机"的未来场景。

## 3. 推荐：B，分三期落地

1. **切片 1（编排打通，选项 A 过渡形态）**：协议命令 `SessionDelegate { session_id, prompt, turns }`——创建子会话（子会话谱系记入 children）、admit prompt、权限天花板、turn 预算；同工作区运行。此时已可用：预算与失败隔离是真实价值。
2. **切片 2（隔离）**：按选项 B 加受限 per-session Location，delegate 创建子会话时先 `worktree::create` 再挂覆盖；`delegate_task` 模型工具同批落地（模型可自助委派）。
3. **切片 3（桌面 Orchestrator）**：Worker 进度树、逐 worker 审批、聚合 Diff 一键 PR。

## 4. 安全与资源边界（所有切片共用）

- 权限天花板：`min(父会话权限, delegate 请求, 用户策略)`，子会话不可越级。
- 预算：`turns` 上限必填（无默认无限）；超限即失败并回报进度，父会话决定续派。
- 级联取消：停止/删除父会话级联取消全部子 worker（children 谱系表驱动）。
- 失败隔离：单 worker 失败只失败自己，不拖垮兄弟 worker。
- 审计：子会话在 children 谱系与各自 transcript 中完整留痕，父会话聚合时只引用不复制。

## 5. 决策记录（2026-12-28 owner 授权按设计建议执行）

1. 选项 B **放行**：受限 per-session Location 仅允许 `.miao-worktrees/<name>/`，仅 delegate 创建与回收。
2. 切片 1 **先以选项 A 落地**：#3857 已合并（SessionDelegate 同工作区编排），切片 2 加隔离。
3. 子会话模型/账户**继承父**，delegate 请求可显式覆盖。

## 7. 切片 2 实施要点（下一会话第一项）

核心改动：把工具分发从 `ToolCtx.root`（进程级固定）改为按会话 `engine_location` 解析。

- `SessionDelegate` 处理链：`worktree::create(root, name)` → `INSERT INTO engine_location` (child → worktree_path) → 子会话 admit。
- 工具分发：`self.store.location(session_id)` 替代 `self.root`，已有会话（location = 引擎根）行为不变。
- 回收：子会话 Remove → `worktree::remove` + lineage 清理；孤儿 worktree 走现有 worktree 清理机制。
- 非 git 目录显式降级：`SessionDelegate` 在无 git 仓库时回答 `worktree_isolation_unavailable`，子会话退回同工作区。
- 验收：两个 delegate worker 并行改同一文件互不覆盖；取消父会话后全部子 worker 进程树终止；孤儿 worktree 被清理机制识别。

## 6. 验收门禁（落地时必须带）

- 隔离测试：两个 delegate worker 并行改同一文件，互不覆盖，聚合时冲突显式可见。
- 天花板测试：子会话请求越级权限被拒。
- 预算测试：turn 预算耗尽后 worker 停止且父会话收到进度回报。
- 级联测试：取消父会话后所有子 worker 进程树终止。
- 回收测试：孤儿 worktree 被现有清理机制识别。
