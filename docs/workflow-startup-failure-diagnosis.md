# pr-standards/pr-management startup_failure 诊断记录

排除项（全部验证过）：
1. YAML 语法：PyYAML 解析通过，无重复键，无坏 needs 引用
2. actionlint 1.7.12：两文件零错误（对照 compliance-close 同样零错误）
3. action pin：SHA 上游存在（api 验证）
4. runner label：ubuntu-latest（#3834 对齐后）与 ubuntu-24.04 均复现
5. 权限层级：workflow 级与 job 级均复现
6. workflow 状态：active
7. API settings：allowed_actions=all, enabled=true
8. 对照组：同 pin 的 schedule 触发 compliance-close 100/100 成功

未排除（需管理员权限）：
- Settings→Actions 的 fork PR 策略、runner group 映射、billing
- GitHub 平台侧 pull_request_target 调度问题（外部依赖）

结论：非文件问题，为 GitHub 平台/仓库设置层问题，需 Settings→Actions 管理界面取证。
