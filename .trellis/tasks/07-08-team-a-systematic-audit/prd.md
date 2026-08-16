# TEAM A 系统性审计：StreamPrism 工程/结构/设计与第一性原理评估

## Goal

TEAM A 作为独立审计方，对 TEAM B 已落地的 StreamPrism 项目完成一次系统性审计，再从第一性原理评估工程 / 结构 / 设计维度。审计须基于**实际 fact（源码、配置、测试、依赖、CI/Docker）**，最小化受 TEAM B 叙事性文档（README/SPECS 中的宣称与隐喻）的影响，避免先入为主。审计维度除用户指定的工程/结构/设计外，由 TEAM A 根据 fact 自行扩展。讨论通过 trellis channel 多角色 chatroom 进行对抗式验证，最终产出一份可落盘的 markdown 审计报告。

## 背景（项目 fact 地基，审计出发锚点）

- 语言/形态：Rust 2021 edition，~720 LOC，9 个 `.rs` 模块（main/lib/config/model/provider/mapper/routes/formatter/{mod,rss}）。
- 依赖（Cargo.toml）：tokio full、axum 0.7.5、reqwest 0.12、serde_json_path 0.7、serde_yaml 0.9、rss 2.0、regex 1.10、tracing、tower-http trace、chrono。dev: tower、http-body-util。
- Lints：`unsafe_code = forbid`；clippy `unwrap_used/expect_used = warn`，`enum_glob_use = deny`。
- 宣称意图（来自 README/SPECS，仅作"宣称"，待审计验证）：stateless / zero disk、100% 核心-平台解耦、动态 Provider Manifest 驱动、JSONPath 响应映射、三输出（RSS/M3U/WebDAV-VFS）、302 redirect 或 proxy 投递。
- 实际代码路径：仅实现 `/feed/rss`、`/resolve` 两个路由（routes.rs）；M3U、WebDAV-VFS、proxy 投递在源码中**未见实现**。
- 测试：`tests/routing_tests.rs`（3 个无 provider 的路由校验 + 1 个 payload 插值）；`src/mapper.rs` 内 2 个内联单元测试。无集成/契约/错误路径测试。
- Provider 样本：youtube.yaml / bilibili.yaml，均走 `ytdlp-http-wrapper` 的 `/run`，endpoint 写死 `localhost:8080`。
- schema：`schemas/provider.schema.json`（draft-07，描述 delivery.mode enum redirect/proxy，但 config.rs 仅反序列化、运行时不读取 schema）。
- CI/Docker：ci.yml（fmt/clippy/test + docker build）、docker.yml（多架构推送 GHCR/DockerHub）、release.yml（5 目标二进制）、Dockerfile（cargo-chef 分层，默认端口 8080）。
- 端口不一致：main.rs 默认 `WEB_PORT=8080`，README 示例用 3000（见 routes.rs host 兜底 `localhost:3000`）。

## Requirements

### R1 审计须基于 fact，区分"宣称"与"实现"
- 审计报告每一项结论必须有可追溯的 fact 引证（`file:line` 或具体文件）。
- README/SPECS 的宣称须与实际代码对照；差异（gap）须单列为发现项。

### R2 系统性审计维度
覆盖用户指定维度，并按 fact 扩展：
1. **工程维度**：构建/依赖/CI/Docker/工具链/lint/测试覆盖/可重复构建。
2. **结构维度**：模块划分、依赖方向、抽象边界、可扩展点（Formatter trait / Provider registry）。
3. **设计维度**：动态 Provider Manifest + JSONPath 映射的核心抽象是否成立、耦合度、可演进性。
4. **扩展维度（TEAM A 自行判定）**：例如正确性/健壮性（错误处理、unwrap、超时、并发）、安全性（SSRF / 注入 / 开放重定向 / 凭证泄露）、性能（无状态宣称的边界、同步阻塞、连接复用）、契约一致性（manifest ↔ schema ↔ 代码 ↔ provider 样本）、运维可观测性、可维护性、README/SPEC ↔ code 的真实性。

### R3 第一性原理评估
- 回到根本问题：这个系统要解决什么？"prism 折射"隐喻下的抽象是否是解决该问题的最简正确方式？
- 评估核心技术选型（声明式 manifest + JSONPath 映射 + 无状态网关）从第一性原理是否成立、是否过度设计或欠设计、是否存在更简等价方案。

### R4 对抗式 chatroom 验证
- 使用 trellis channel 发起多角色讨论（至少覆盖：架构师视角、怀疑论/安全视角、运维视角、终端用户视角）。
- chatroom 须对**关键争议点**形成压力测试，而非仅做单次确认。

### R5 交付物
- 产出 `audit-report.md`（落盘到任务目录），结构：执行摘要 → 维度评分表 → 逐维度 fact/发现/严重度/建议 → 第一性原理结论 → 风险清单（按严重度排序）→ 改进建议（按投入产出比）。
- 报告须含"宣称 vs 实现 gap 表"。

## 约束（Constraints）

- 审计期间**不修改源码**（本任务是审计/评估，非修复）。
- 不读 TEAM B 的 `workspace/journal`、`research/` 等叙事性过程文档作为结论依据；可作为"了解 TEAM B 思路"的背景，但结论须以 fact 为准。
- fact 采集以本任务已读取的全量源码 + 配置 + CI + Docker + 测试为基准（见背景）。
- chatroom 讨论用 trellis channel（CLI v0.6.5 可用），不可凭空编造多角色对话。

## Acceptance Criteria

- [ ] AC1 `audit-report.md` 落盘，含执行摘要、维度评分、逐维度发现（带 fact 引证）、第一性原理结论、风险清单、改进建议。
- [ ] AC2 含"宣称 vs 实现 gap 表"，逐行带证据。
- [ ] AC3 至少 4 个对抗视角通过 trellis channel 实际跑过（有 channel 事件可查），且至少 2 个关键争议点经过压力测试轮次。
- [ ] AC4 第一性原理结论明确回答："该系统抽象是否成立 / 是否过设计或欠设计 / 更简等价方案"。
- [ ] AC5 每个关键发现标注严重度（P0/P1/P2/P3）并附可执行改进建议。
- [ ] AC6 报告不夹带 TEAM B 叙事作为结论依据；结论可独立复现自 fact。

## Notes

- 本任务是只读审计 + 报告撰写，不属于代码实施任务；`design.md` 描述审计方法论，`implement.md` 描述执行顺序与验证命令。
- 若审计中发现需修复的 P0/P1，作为"后续任务建议"写入报告，不在本任务内修复。
