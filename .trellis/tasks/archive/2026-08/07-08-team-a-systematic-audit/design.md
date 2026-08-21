# 设计：TEAM A 系统性审计方法论

## 审计定位

TEAM A 是独立审计方。审计的本质是"宣称 ↔ 实现"的对照与"实现 ↔ 第一性原理"的检验。TEAM B 的叙事性文档（README/SPECS）只作为**宣称集合**进入审计，不作为结论依据。结论的唯一来源是 fact（源码/配置/测试/CI/Docker/依赖锁）。

## 数据源分层（可信度从高到低）

| 层级 | 来源 | 用途 |
|------|------|------|
| L0 fact | `src/*.rs`、`Cargo.toml`/`Cargo.lock`、`tests/*`、`providers/*.yaml`、`schemas/*`、`Dockerfile`、`.github/workflows/*`、`rust-toolchain.toml` | 结论唯一依据 |
| L1 宣称 | `README.md`、`SPECS.md` | 作为"宣称集合"与 L0 对照，gap 记为发现 |
| L2 叙事 | `.trellis/workspace/*`、TEAM B 过程文档 | 仅了解 TEAM B 思路，不作结论依据 |

本任务已读取 L0 全量（见 prd.md 背景表），L1 已对照，L2 默认不读。

## 审计维度模型

四类维度，每类含若干检查项。每个发现记录为 `(维度, 检查项, fact 引证, 宣称对照, 严重度, 建议)`。

### 维度 A：工程（Engineering）
- A1 构建可重复性：Cargo.lock 存在、toolchain 固定（1.96）、cargo-chef 分层。
- A2 依赖健康：版本、特性集是否冗余（tokio "full" 是否必要）、有无未用依赖。
- A3 Lint 策略：`unsafe=forbid`、clippy warn/deny 配置与 CI `-D warnings` 的一致性。
- A4 测试覆盖：路由 4 个 + mapper 2 个内联；错误路径/契约/集成/超时/正则匹配 0 覆盖。
- A5 CI 完整性：fmt/clippy/test/docker build；无安全审计（cargo-audit）、无覆盖率、无 MSRV。
- A6 配置与可观察性：日志（tracing info）、无 metrics、无健康检查、无优雅关停（graceful shutdown）。

### 维度 B：结构（Structure）
- B1 模块边界：config/provider/mapper/routes/formatter/model 是否单向依赖、有无循环。
- B2 抽象点：`Formatter` trait（rss 实现 1 个，M3U/WebDAV 无实现）；`ProviderRegistry` 是否真"注册表"。
- B3 扩展性：新增 provider / 新增输出格式的真实改动面（应只加文件 vs 需改核心）。
- B4 配置驱动真实性：manifest 加载→正则匹配→插值→映射→格式化链路是否真的"0 改核心"。

### 维度 C：设计（Design）
- C1 核心抽象成立性：声明式 manifest + JSONPath 映射是否比硬编码更优；JSONPath 在动态 JSON 上的鲁棒性。
- C2 耦合度：核心宣称"对平台 0 知"，但 unpack/stdout/yt-dlp JSON 结构假设是否隐式耦合 `ytdlp-http-wrapper`。
- C3 投递模型：302 redirect vs proxy（SPECS 5.2）——代码中 `delivery` 字段被反序列化但**运行时未消费**，proxy 模式未实现。
- C4 契约三方一致性：`config.rs` ↔ `provider.schema.json` ↔ `providers/*.yaml` 字段是否一致（如 `DeliveryConfig.headers`/`delivery.headers`）。
- C5 演进路径：版本字段 `version` 仅记录不校验；manifest 无向后兼容机制。

### 维度 D：扩展维度（TEAM A 自定，按 fact 触发）
- D1 正确性/健壮性：`unwrap_or_default`/`unwrap` 隐患；`Method::from_str` 失败路径；`res.json()` 失败；超时（reqwest 无 timeout 配置 → 请求可永久挂起）；并发（共享 `reqwest::Client`、无连接池调优）。
- D2 安全性：
  - SSRF：`target_url` 经正则匹配后直送 provider endpoint，但 `endpoint` 可指向任意内网；resolver 返回的 stream_url 直接 302 → 开放重定向。
  - 注入：`{{target_url}}` 字符串插值到 JSON payload，非结构性注入但可控 args；JSONPath 表达式来自 manifest（可信度取决于谁可写 providers 目录）。
  - 凭证：`/data/yt.txt` cookies 文件路径硬编码进 payload；provider endpoint 明文 `http://localhost`。
  - 输入校验：`url` 参数仅 trim 非空，无 schema/长度限制。
- D3 性能/无状态宣称边界：宣称 stateless，但 `fetch_feed` 每次实时调用慢 provider（yt-dlp flat-playlist 可达数十秒）→ 无缓存 → 每次播放器刷新重算；单实例可用性边界。
- D4 契约真实性：schema 声明 `delivery.mode` enum，代码不校验；`DeliveryConfig` 标 `#[allow(dead_code)]` → 死代码或未完成。
- D5 文档真实性：README 的 M3U/WebDAV 端点、`/feed/m3u`、`/webdav/` 在源码不存在；端口 3000 vs 8080 不一致；Docker 镜像 tag "Placeholder tag"。
- D6 可维护性：`provider.rs` fetch_feed/resolve_stream 大段重复（仅 action 名不同）；mapper 错误用 `String` 非 typed error。

## 第一性原理评估框架

回答三个根本问题：
1. **问题本体**：StreamPrism 到底解决什么不可省的问题？（把"任意流媒体源 → 标准协议消费端"的转换从一次性脚本提升为可声明复用的网关）
2. **最简正确解**：声明式 manifest + 运行时映射 是否是解决该问题的最简方式？对照替代方案：硬编码 provider 模块、yt-dlp 直出 RSS、现成项目（RSSHub / PodFetch）。
3. **过设计 / 欠设计判定**：JSONPath 抽象对 1 个 provider 实现是否过度？同时 WebDAV/M3U/proxy 在 README 宣称却未实现是否欠设计？

## 对抗式 chatroom 设计

- 平台：trellis channel（CLI 0.6.5）。模式：Pattern C 并行多角色（或顺序压力测试）。
- 视色（speaker handle）：
  - `architect`：架构师，辩护核心抽象成立性。
  - `skeptic`：怀疑论/安全视角，攻击 SSRF/开放重定向/契约 gap。
  - `ops`：运维视角，关注可观察性/超时/缓存/单点。
  - `enduser`：终端用户视角（Jellyfin/播客 App 用户），关注"宣称功能能不能用"。
- 议题（每议题 1 压力测试轮）：①核心抽象是否成立 ②宣称功能未实现的严重度 ③安全风险定级 ④无缓存无状态的可用性边界。
- 每议题产出：分歧点、被推翻的假设、定级共识、未决项。
- 记录到 channel 事件日志，报告引用 channel 线索。

## 评分与定级约定

- 维度评分：每维度 0–5 分，附依据。总分非加权平均，而是"最弱维度决定可用性"。
- 发现定级：P0（阻断/安全漏洞）、P1（功能宣称与实现严重 gap）、P2（健壮性/可维护性）、P3（润色）。
- 改进建议按 投入产出比（ROI）排序：quick win / 中等 / 大改。

## 报告结构

1. 执行摘要（1 页）：总体结论 + 最弱维度 + Top 3 风险 + 第一性原理一句话结论。
2. 宣称 vs 实现 gap 表。
3. 维度评分表。
4. 逐维度发现（A/B/C/D，每发现：fact/宣称/严重度/建议）。
5. 第一性原理评估（三问 + 判定）。
6. 风险清单（按 P0→P3）。
7. 改进建议（按 ROI）。
8. 审计方法与证据索引（可复现性）。

## 边界

- 本审计不修复代码；P0/P1 写入"后续任务建议"。
- chatroom 结论须落到报告，但报告最终判断权在 TEAM A（fact 优先于 chatroom 共识）。
