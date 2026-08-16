# 执行计划：TEAM A 系统性审计

## 前置确认

- [x] L0 fact 全量已读取（src/tests/providers/schemas/CI/Docker/toolchain/Cargo）。见 prd.md 背景。
- [x] 任务已创建：`.trellis/tasks/07-08-team-a-systematic-audit`。
- [x] prd.md / design.md 已写。本 implement.md 为执行顺序。

## 执行阶段（顺序）

### 阶段 1：fact 复核与 gap 提取（只读）
- [ ] 1.1 把 L0 fact 中"宣称 ↔ 实现"差异逐条列成 gap 候选（已在 design.md D5 部分预录，需复核 `file:line` 精确化）。
- [ ] 1.2 对每个扩展维度 D1–D6 的关键断言，在源码定位精确行号佐证（如 `delivery` 未消费、reqwest 无 timeout、`/feed/m3u` 路由不存在）。
- **验证**：每条 gap/断言有 `path:line`；无证断言剔除。
- **回滚点**：若某断言无法佐证 → 移出报告或降级为"观察项"。

### 阶段 2：对抗式 chatroom（trellis channel）
- [ ] 2.1 `trellis channel create audit-stream-prism --by main --task .trellis/tasks/07-08-team-a-systematic-audit`。
- [ ] 2.2 生成 brief 文件（fact 摘要 + 议题），用 `--text-file` 注入（避免长中英混排走 positional）。
- [ ] 2.3 spawn 4 角色：architect / skeptic / ops / enduser（Pattern C 并行或顺序；先试并行，超时则降级顺序）。
- [ ] 2.4 议题压力测试（≥2 轮）：①核心抽象成立性 ②宣称未实现严重度 ③安全定级 ④无状态可用性边界。
- [ ] 2.5 `trellis channel messages audit-stream-prism --raw` 归档分歧与共识。
- **验证**：AC3——4 视角有事件，≥2 议题经压力测试轮。
- **回滚点**：角色 worker 超时/无输出 → 参考 progress-debugging.md，必要时改 `channel run` one-shot 兜底。

### 阶段 3：报告撰写
- [ ] 3.1 写 `audit-report.md` 到任务目录，按 design.md 报告结构 8 节。
- [ ] 3.2 填"宣称 vs 实现 gap 表"（AC2）。
- [ ] 3.3 维度评分表 + 逐维度发现（每条带 fact 引证、严重度、建议）。
- [ ] 3.4 第一性原理三问 + 判定（AC4）。
- [ ] 3.5 风险清单 P0→P3 + 改进建议按 ROI（AC5）。
- **验证**：AC1/AC2/AC4/AC5 自检；AC6 抽查报告是否引用叙事作结论。

### 阶段 4：收尾
- [ ] 4.1 在任务 notes 记录报告路径与 channel 名。
- [ ] 4.2 按 Phase 3：spec 更新（本任务为审计，spec 无需改；跳过或仅记 audit-report 引用）、提交（审计产物是否 commit 由用户定）。
- [ ] 4.3 向用户汇报：报告路径 + 总体结论 + Top 风险 + 第一性原理结论。

## 验证命令

```bash
# 只读复核（不改动源码）
grep -n "delivery" src/config.rs src/provider.rs src/routes.rs      # delivery 是否被消费
grep -n "/feed/m3u\|/webdav" src/routes.rs                           # 宣称路由是否存在
grep -n "timeout\|Timeout" src/provider.rs Cargo.toml               # 超时配置
grep -rn "unwrap\|expect" src/                                       # unwrap 隐患
grep -rn "WEB_PORT\|8080\|3000" src/ README.md                       # 端口一致性

# chatroom 可用性
trellis channel list --all
trellis channel create audit-stream-prism --by main --task .trellis/tasks/07-08-team-a-systematic-audit   # 执行时实际运行

# 报告自检
test -f .trellis/tasks/07-08-team-a-systematic-audit/audit-report.md && echo OK
```

## 不做的事

- 不修改 `src/`、`providers/`、`schemas/`、CI、Dockerfile。
- 不在本任务修复 P0/P1（写入报告"后续任务建议"）。
- 不读 L2 叙事作为结论依据。
