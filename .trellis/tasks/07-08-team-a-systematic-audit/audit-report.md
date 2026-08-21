# StreamPrism 系统性审计报告

> **当前性提示（2026-08-21）**：本报告主体是 2026-07-08 的历史审计，部分源码事实已经失效；第 7 节及全篇架构/实施建议仅保留为历史记录，不是当前路线。当前最高层架构裁决见 [core-capability-architecture-audit.md](./core-capability-architecture-audit.md)；YouTube composite 的当前源码事实见 [youtube-composite-field-audit.md](./youtube-composite-field-audit.md)，但该 addendum 的所有 schema v2 目标、字段裁决和实施验收也已被最高层裁决取代。任何冲突均以后者为准。

- **审计方**：TEAM A（独立审计，最小化受 TEAM B 叙事影响）
- **审计对象**：StreamPrism `stream-prism` v0.1.0（Rust ~720 LOC，commit: 首提交/全量未跟踪）
- **审计日期**：2026-07-08
- **结论唯一依据**：L0 fact（`src/*.rs`、`Cargo.toml`/`Cargo.lock`、`tests/*`、`providers/*.yaml`、`schemas/*`、`Dockerfile`、`.github/workflows/*`、`rust-toolchain.toml`）。README/SPECS 仅作"宣称集合"对照。
- **对抗式验证**：trellis channel `audit-stream-prism`（4 视角：architect / skeptic / ops / enduser，2 轮压力测试，事件可查）。

---

## 1. 执行摘要

StreamPrism 是一个把"任意流媒体源 → 标准消费协议（RSS/M3U/WebDAV）"的转换，从一次性脚本提升为**可声明复用网关**的尝试。其核心抽象（声明式 manifest + JSONPath 映射 + 无状态路由）**方向正确、代码干净、lint 严格**，但当前制品处于一个尴尬的中间态：

- **宣称与实现存在系统性 gap**：README/SPECS 宣称三输出（RSS/M3U/WebDAV-VFS）+ `/play` 302 + proxy 反代，实际源码仅实现 `/feed/rss` + `/resolve` 两路由、仅 `RssFormatter` 一个格式化器。M3U/WebDAV/proxy/`/play` 在源码中 **0 实现、0 TODO 桩**，且 README 无任何 Roadmap 框定。
- **安全姿态靠"运维运气"撑着**：开放重定向（302 目标无校验）、reqwest 无超时（请求可永久挂起）、SSRF（provider endpoint 可指任意内网）、启动脆弱（单个坏 manifest 让进程退出）。任一前提条件变化即升 P0。
- **"stateless / high-performance"宣称在生产反例下破产**：无任何响应缓存使每次播放器刷新重跑 yt-dlp flat-playlist（数十秒）；`routes.rs:51-60` 用请求 Host 头拼 enclosure 自引用 URL，证明输出依赖运行时请求头（非纯函数），"zero state"在 enclosure 生成行为上不成立。

### 第一性原理一句话结论
**抽象成立且廉价，但当前实现是"骨架被当成品宣传"——核心路由+RSS 折射链路真实可用且设计合理，而 M3U/WebDAV/proxy 的缺失让"三棱镜"隐喻只剩一棱；安全与可用性边界尚未达到"可部署网关"门槛。**

### Top 3 风险
1. **P0 文档级虚假宣称**：README Quick Start 的 `/feed/m3u`、`/webdav/` 直接 404；镜像 tag 自标 "Placeholder"。getting-started 第一步即失败。
2. **P0 开放重定向 + 无超时 DoS**：`routes.rs:100` 302 无校验；`provider.rs:20` reqwest 无 timeout + 无 graceful shutdown → 慢请求耗尽连接。
3. **P1 stateless 宣称反例 + 启动脆弱**：enclosure URL 依赖 Host 头；单个坏 manifest 致进程退出。

### 最弱维度
**维度 C（设计）+ 维度 D2（安全）** 联合决定可用性下限——二者都说"代码能跑通 RSS 这一条路"，但也都说"宣称的其余能力和生产可用性尚未兑现"。

---

## 2. 宣称 vs 实现 Gap 表

| # | 宣称来源 | 宣称内容（逐字/近义） | 实现事实（file:line） | Gap 类型 | 严重度 |
|---|---|---|---|---|---|
| G1 | README Key Features / SPECS §4 | "Multi-Protocol Outputs：RSS / M3U / WebDAV-VFS 三输出" | 仅 `RssFormatter`（`src/formatter/rss.rs`），`Formatter` trait 仅 1 实现（`formatter/mod.rs:5`）；`/feed/m3u`、`/webdav` 路由 grep 0 hit（`routes.rs:19-20` 仅 2 路由） | 功能未实现 | P0 |
| G2 | SPECS §5.1 | "`/play?url=...` → 302 redirect" | `/play` 路由不存在；实际是 `/resolve`（`routes.rs:20,100`） | 路由名不符 | P1 |
| G3 | SPECS §5.2 | "`proxy_response: true` → Core 反代、注入 headers、pipe chunks" | `delivery`/`proxy` 字段在 `config.rs:16,73` 反序列化标 `#[allow(dead_code)]`，`provider.rs`/`routes.rs` **0 次消费**；无 proxy pipe 逻辑 | 功能未实现 | P1 |
| G4 | README Quick Start §3 | `http://localhost:3000/feed/m3u?url=...`、`http://localhost:3000/webdav/` 可用 | 两端点 404（`routes.rs:19-20` 无此路由） | 文档虚假 | P0 |
| G5 | README Key Features | "Stateless & Zero Disk Usage / high-performance gateway" | 不存媒体字节属实；但无响应缓存（src grep `cache`/`ETag` 0 hit），每次刷新重跑慢 provider；enclosure URL 依赖请求 Host 头（`routes.rs:51-60`）→ 非纯函数 | 宣称部分破产 | P1 |
| G6 | README Key Features | "Core engine is 100% agnostic of specific media platforms" | `map_stream` 硬编码 `$.url`/`$.entries[0].url` fallback（`mapper.rs:71-73`），绕过 manifest；2 份 provider 样本都 unpack `$.stdout`+`$.entries` 指向同一 ytdlp-wrapper | 隐式耦合 | P2 |
| G7 | README/schemas | `provider.schema.json` 定义 `delivery.mode` enum、`method` enum | schema 运行时 0 加载（src grep `schema`/`jsonschema` 0 hit，仅 yaml-lsp 注释）；manifest 有效性仅 serde 兜底，未知字段静默忽略 | 纸面契约 | P1 |
| G8 | README/SPECS vs src | 端口一致性 | `main.rs:30` / Dockerfile 默认 8080；README compose 用 3000（`README.md:94,100,115,119`）；`routes.rs:54` host 兜底硬编码 `localhost:3000` | 配置不一致 | P1 |
| G9 | README docker-compose | `image: ghcr.io/killbus/stream-prism:latest`（注释 `Placeholder tag`） | 文档自标占位；docker.yml workflow 推 `ghcr.io/${{ github.repository }}`（实际 repo 决定，非 README 写死） | 镜像引用存疑 | P2 |

---

## 3. 维度评分表

> 评分 0–5；总分非加权平均，**最弱维度决定可用性**。

| 维度 | 评分 | 一句话依据 |
|---|---|---|
| A 工程 | 3.0 | 构建可重复、lint 严、CI 全基础项；但测试覆盖薄、无 cargo-audit/覆盖率/MSRV、tokio "full" 过配 |
| B 结构 | 3.5 | 模块边界清晰单向、`Formatter` trait 预留扩展点；但 fetch_feed/resolve_stream 重复、错误用 `String`/`Box<dyn Error>` |
| C 设计 | 2.5 | 抽象方向正确且廉价；但 M3U/WebDAV/proxy 宣称未实现、`map_stream` 耦合泄漏、`delivery` 死代码、schema 纸面 |
| D1 正确性/健壮性 | 2.5 | RSS 路径 happy-path 可用；无超时、无 graceful shutdown、启动脆弱、`format_rfc2822(0)` 静默伪造今日 |
| D2 安全 | 2.0 | 开放重定向无校验（裁决 P0）、SSRF 含 target_url 经 wrapper 本地文件读独立路径（裁决 P1）、payload 无转义、无超时 DoS；多靠"运维运气" |
| D3 性能/无状态边界 | 2.0 | 无缓存致每次刷新重算、单实例瓶颈；stateless 在 enclosure URL 上有隐式状态反例（裁决 P1）；ops 指出生产可用需 TTL+ETag+singleflight 触及 State 重构 |
| D4 契约一致性 | 2.5 | schema ↔ config ↔ yaml ↔ 代码四方存在死字段与未消费项；schema 不被代码读取 |
| D5 文档真实性 | 1.5 | README Quick Start 直接给 404 端点、镜像 Placeholder、端口漂移；无 Roadmap 框定 |
| D6 可维护性 | 3.0 | 代码清晰、命名好；但 provider.rs 两 action 重复、错误非 typed、无 metrics 难诊断 |

**综合可用性判定**：当前制品不可作为生产网关直接部署；可作为"RSS 折射"单功能原型，但需补安全/缓存/文档诚信后方达到宣称门槛。

---

## 4. 逐维度发现（带 fact 引证、严重度、建议）

### 维度 A：工程

**A1 构建可重复性 — 3/5 OK**
- `Cargo.lock` 存在（52KB）、`rust-toolchain.toml` 固定 1.96、Dockerfile 用 cargo-chef 分层（`Dockerfile:2-17`）。✅ 可重复。
- 建议：无。

**A2 依赖健康 — 2.5/5**
- `tokio = { features = ["full"] }`（`Cargo.toml:7`）过配：源码仅用 `#[tokio::main]` + `TcpListener` + `axum::serve`，grep `tokio::spawn`/`block_on`/`task::`/`join!`/`select!`/`tokio::sync` 全 0 hit → 可收窄为 `["rt-multi-thread", "macros", "net"]` + signal（graceful shutdown 用）。P3。
- `reqwest` 仅 `["json"]`：用默认 native-tls，Dockerfile 装 `ca-certificates`（`Dockerfile:21`）兜底 OK；无 gzip/brotli（当前只 redirect 不代理，可接受）。P3。
- 建议：收窄 tokio features（减二进制体积、明确意图）；考虑 `rustls` 以去 native-tls 依赖。

**A3 Lint 策略 — 4/5 良好**
- `unsafe_code=forbid`、`unwrap_used/expect_used=warn`、`enum_glob_use=deny`（`Cargo.toml:24-30`）；CI `clippy -D warnings`（`ci.yml:30`）。生产代码无裸 unwrap（grep 仅 `mapper.rs:170/199/203/229` 在 `#[cfg(test)]`）。✅
- 建议：CI 可补 `cargo fmt --check` 已有；无。

**A4 测试覆盖 — 2/5 薄弱**
- `tests/routing_tests.rs`：3 个空 registry 的 4xx 校验 + 1 个 youtube payload 插值；`mapper.rs` 内联 2 个 happy-path（170-231）。
- **缺口**：错误路径（provider HTTP 错、JSON 畸形、JSONPath miss）、契约（manifest ↔ schema）、集成（真实 /feed/rss 端到端）、超时/正则匹配边缘 0 覆盖。
- 建议：补 mapper 错误路径与 map_stream 耦合点回归；补一个 mock provider 的 /feed/rss 集成测试。P2。

**A5 CI 完整性 — 2.5/5**
- `ci.yml`：fmt/clippy/test/docker build ✅；`docker.yml`/`release.yml` 多架构发布完备。
- **缺口**：无 `cargo-audit`/`cargo-deny`（依赖漏洞）、无覆盖率上报、无 MSRV 检查、无 miri（虽 unsafe=forbid）。
- 建议：加 cargo-audit/deny 到 CI。P2。

**A6 配置与可观察性 — 1.5/5**
- tracing info（`main.rs:11-15`）+ `TraceLayer`（`routes.rs:21`）✅；但**无 /health、无 metrics、无 graceful shutdown**（src grep `graceful`/`with_graceful_shutdown`/`health`/`metrics` 全 0 hit）。
- 建议：加 `/health`、`/metrics`（prometheus）、`with_graceful_shutdown`。P1（ops 议题4 核心）。

### 维度 B：结构

**B1 模块边界 — 4/5 良好**
- config→model→mapper→provider→routes→formatter 单向依赖，无循环；`lib.rs:1-6` 导出清晰。✅

**B2 抽象点 — 3/5**
- `Formatter` trait（`formatter/mod.rs:5`）设计正确但仅 1 实现 `RssFormatter` → trait 未被"第二个格式化器"压力测试。P2（YAGNI 风险，但预留廉价）。
- `ProviderRegistry`（`provider.rs:11`）是真注册表（load + regex 编译 + priority 排序 + find），非假抽象。✅

**B3 扩展性 — 3/5**
- 新增 provider：丢一个 yaml，0 改核心 ✅（B4 链路验证）。
- 新增输出格式：加一个 `Formatter` impl + 一条路由 ✅（trait 槽预留）。
- **但**：`map_stream`（`mapper.rs:71-73`）硬编码 `$.url`/`$.entries[0].url`，使"新增非 yt-dlp 形状后端"仍需改核心 → 扩展性宣称在 stream 提取点泄漏。P2。

**B4 配置驱动真实性 — 3.5/5**
- 链路真实：load_from_dir → regex 编译 → priority 排序（`provider.rs:59`）→ find_provider 正则匹配（`provider.rs:63`）→ interpolate_value（`provider.rs:74-93`）→ POST → map_feed/map_stream JSONPath（`mapper.rs`）→ format。✅ "0 改核心加 provider"对 fetch_feed 成立。
- 例外：`map_stream` 硬编码 fallback（见 B3）；`delivery` 死代码。

**B6 可维护性 — 3/5**
- `provider.rs` fetch_feed（95-127）与 resolve_stream（129-161）大段重复（仅 action 名/payload 不同）→ 应抽 `invoke_action(action: &ActionConfig, url)`。P3。
- mapper 错误用 `Result<_, String>`（`mapper.rs:8`），provider 用 `Box<dyn Error>`（`provider.rs:95`）→ 非 typed error，难 `?` 传播与匹配。P3。

### 维度 C：设计

**C1 核心抽象成立性 — 3/5 成立但泄漏**
- 声明式 manifest + JSONPath 把"抓取知识"移出编译产物，对照替代方案：yt-dlp 无 podcast 直出、RSSHub 把抓取焊死 JS、硬编码 provider 模块正是本抽象要消灭的 → **方向成立**。registry 本体 ~40 LOC，非 plugin ABI，谈不上过设计。
- **泄漏**：`map_stream` 硬编码 `$.url`/`$.entries[0].url`（`mapper.rs:71-73`）绕过 manifest，是引擎级耦合到 yt-dlp 形状。这是该修的局部伤口，非整个抽象的问题。P2。

**C2 耦合度 — 2.5/5**
- 宣称"100% 平台无关"，但：两份 provider 都 unpack `$.stdout`+`$.entries` 指向同一 ytdlp-wrapper（`providers/youtube.yaml:40,48`、`bilibili.yaml:40,48`）；`map_stream` 硬编码 yt-dlp 字段。**抽象层从未被第二个异构后端验证**，"platform-agnostic"是未经验证的宣称。P2。

**C3 投递模型 — 1.5/5 未实现**
- SPECS §5.2 宣称 `proxy_response` 反代、pipe chunks、注入 headers；`delivery`/`DeliveryConfig` 在 `config.rs:16,73` 反序列化标 `#[allow(dead_code)]`，`provider.rs`/`routes.rs` 0 消费。**proxy 模式完全未实现，302 硬编码在 `routes.rs:100`**。P1。

**C4 契约三方一致性 — 2/5**
- `provider.schema.json` 声明 `delivery.mode` enum、`method` enum，但**运行时 0 加载**（src grep `schema`/`jsonschema` 0 hit，仅 `providers/*.yaml:1` 的 yaml-lsp 注释）。manifest 有效性仅 serde 兜底，未知字段静默忽略 → schema 是"纸面契约"。`version` 字段仅记录不校验，无兼容机制。P1。

**C5 演进路径 — 2/5**
- `version` 字段（`config.rs:8`）仅记录不校验；manifest 无 schema 版本协商、无向后兼容机制。P3。

### 维度 D：扩展维度（TEAM A 自定）

**D1 正确性/健壮性 — 2.5/5**
- `Method::from_str`（`provider.rs:106,140`）失败路径：`?` 传播，OK。
- `res.json()` 失败（`provider.rs:124,158`）：provider 返回非 JSON → `Err` 传播为 500，OK 但错误信息糊。
- **无超时**（`provider.rs:20` `reqwest::Client::new()` 无 builder）：慢 provider → 请求永久挂起。P0（可用性 DoS）。
- **启动脆弱**：`load_from_dir` 任一 manifest 解析失败/regex 编译失败 → `return Err`（`provider.rs:45,54`）→ main.rs:22 `?` → **整个进程退出**，无跳过/容错。单个坏 manifest 让网关无法启动。P1。
- **`format_rfc2822(0)`**（`rss.rs:57`）：pub_date 缺失（mapper `unwrap_or(0)`）→ 静默标"今天发布" → 播客按日期排序错乱、信息失真。P2。
- **`find_provider` 优先级冲突静默**（`provider.rs:59,63`）：两个 manifest 正则都匹配时取高优先级，无告警 → 不可见路由歧义。P3。

**D2 安全 — 2/5**
- **开放重定向**（`routes.rs:100` `Redirect::temporary(&stream_url)`）：stream_url 来自 provider JSON，无 scheme/host 校验。被篡改 manifest 可 302 到任意 URL；`format=json` 分支（`routes.rs:98`）直接 JSON 交出任意 URL。P0/P1（取决于 manifest 可控性，见 Round 2 裁决）。
- **SSRF**（`provider.rs:80` endpoint 来自 yaml 无白名单）：providers 目录可写 → endpoint 指内网元数据/10.0.0.0/8。P1/P2（取决于威胁模型）。
- **payload 注入**（`provider.rs:78` `s.replace("{{target_url}}", target_url)` 无转义）：target_url 来自 HTTP query（`routes.rs:31`），含 `"`/`\` 可破坏 payload JSON 或注入额外字段。虽影响面限于发给 provider 的请求，但属输入未校验。P2。
- **输入校验**：`url` 参数仅 trim 非空（`routes.rs:31,86`），无 schema/长度限制。
- **凭证**：`/data/yt.txt` cookies 路径硬编码进 payload（`youtube.yaml:22-23`）；endpoint 明文 `http://localhost`。

**D3 性能/无状态边界 — 2/5**
- 无缓存（src grep `cache`/`ETag`/`304` 0 hit）：每次 `/feed/rss` 刷新 → POST `--flat-playlist --dump-single-json`（`youtube.yaml:23`），大频道数十秒。多订阅者 × 周期刷新 = 打爆上游 wrapper / 被 yt 限流。P1。
- **stateless 反例**（`routes.rs:51-60`）：enclosure 的 `/resolve` 自引用 URL = `{proto}://{host}/resolve?url=...`，host 取请求 Host 头、兜底 `localhost:3000`（`routes.rs:54`）。输出依赖运行时请求头，非纯函数 → "zero state"在 enclosure 生成行为上破产；且兜底 `localhost:3000` 与默认 8080 不符 → 远程客户端拿到 `localhost:3000` 的 enclosure 无法播放。P1。

**D4 契约真实性 — 2.5/5**
- 见 C4：schema 不被代码读；`DeliveryConfig` 死代码；`delivery.mode` enum 不校验。P1。

**D5 文档真实性 — 1.5/5**
- README Quick Start `/feed/m3u`、`/webdav/` 直接 404（`README.md:115,119`）；端口 3000 vs 8080 不一致；镜像 "Placeholder tag"；README/SPECS grep `roadmap`/`planned`/`WIP` **0 hit** → 未完成项无框定，被当现役能力宣传。P0（getting-started 入口）。

**D6 可维护性 — 3/5**
- 见 B6：fetch_feed/resolve_stream 重复、错误非 typed、无 metrics 难诊断。P3。

---

## 4.5 对抗式讨论裁决（Round 2，4 视角压力测试后定级）

> 4 角色 Round 1 在 4 议题上暴露分歧，Round 2 经源码核实后裁决如下。裁决结果已回填上方维度评分与风险清单。

| 分歧 | Round 1 立场 | Round 2 裁决 | 关键 fact + 理由 |
|---|---|---|---|
| 1 开放重定向 | skeptic/ops=P0；architect/enduser=P1 | **坚持 P0** | `routes.rs:100` + `mapper.rs:65-80`。武器化路径不是"篡改 manifest"，而是控制 wrapper HTTP 响应（DNS 劫持/wrapper RCE/mitm/上游被攻陷）即可让 gateway 对任意外部域 307，无需触碰 `./providers`。manifest 可控性前提被消解。 |
| 2 SSRF | skeptic=P1；architect=P2 | **折中 P1** | `provider.rs:80` endpoint 写面本应 P2（写入者已等价拿到 manifest 投递权）；但独立路径成立——`provider.rs:78` `s.replace` 无转义，`target_url` 作 `url=` query 经 wrapper 触发 `file://`/内网 URL 本地文件读/内网探测，**无需写 providers**，抬到 P1。 |
| 3 README gap | enduser=P0；architect/ops=P1 | **坚持 P0** | `README.md:113-119` Quick Start 以可复制 URL 写出 `/feed/m3u`、`/webdav/`；grep `roadmap\|planned\|WIP` 0 hit 无框定；源码 0 实现 0 桩 = 文档虚假非未完成 MVP。"Placeholder tag"（`README.md:91`）坐实镜像不可用但不改 gap 性质。 |
| 4 stateless | skeptic/enduser/ops=假；architect=P1 | **折中 P1** | `routes.rs:51-60` 用 Host + x-forwarded-proto 拼 `host_uri` 喂 `RssFormatter`（`routes.rs:64`）生成 enclosure 自引用 URL，是**真实反例**（输出依赖运行时请求头可被投毒），"zero state"在 enclosure 生成行为破产；但 ops 指出的"生产可用需 TTL+ETag+singleflight 触及 `Arc<AppState>` 重构、与无状态冲突"是叠加可用性问题，架构可降级为"stateless 核 + 可选缓存层"，定位未全面否定。health/shutdown 归 ops P0、缓存归架构边界。 |

ops 视角补强结论（归档 channel seq 52）：
- 议题3 揭示第三条 SSRF 路径：`target_url` 经 `{{target_url}}` 进 payload，wrapper 是本地 yt-dlp，`url=file://` 或内网 URL 经 wrapper 触发本地文件读/内网探测（与分歧2 裁决一致）。
- 议题4 详列 5 个生产坑：端口矩阵错位（K8s 3000 监听 8080 + routes.rs:54 兜底 localhost:3000 致 enclosure 全 404）、滚动更新无 graceful shutdown 掉请求、wrapper 慢死无 timeout 致假活、加 provider 需全实例重启（无 reload）、无 metrics 盲飞。
- ops 核心论断：**无缓存是架构边界而非补丁**——生产可用需 provider+url 键的 TTL cache + ETag/304 + singleflight 去重，触及 `routes.rs:17` `Arc<ProviderRegistry>` → `Arc<AppState{registry, cache}>` 的状态化重构，与"无状态核心"定位直接冲突。TEAM A 采纳为改进建议 #6 的依据。

---

## 5. 第一性原理评估

### 三问

**Q1：StreamPrism 解决什么不可省的问题？**
把"任意流媒体源 → 标准协议消费端（RSS/M3U/WebDAV）"的转换，从一次性脚本提升为**可声明复用、协议解耦的网关**。这个"中间层"价值成立的前提是：(a) 多平台源、(b) 多消费协议、(c) 解耦让新增源/协议不动核心。问题本体真实存在（podcast/IPTV/Jellyfin 用户确实需要把 yt-dlp 能力折射成各自协议）。

**Q2：声明式 manifest + JSONPath 是最简正确解吗？**
对照替代方案：
- yt-dlp 直出 RSS：不存在 podcast/m3u 输出模式，不可行。
- RSSHub：抓取逻辑焊死 JS、审计/重配成本高于 YAML，且无 M3U/WebDAV。
- 硬编码 provider 模块：正是本抽象要消灭的。
→ **manifest + JSONPath 是恰当的最简解**：registry ~40 LOC，控制反转点（mapper 对 wrapper schema 盲视）正确。**方向成立**。

**Q3：过设计还是欠设计？**
- **过设计点**：对当前仅 1 个 wrapper 后端 + 1 个 Formatter 实现而言，JSONPath 抽象是"前期投资"，但投资廉价（YAML 驱动，非 plugin ABI），可接受；`map_stream` 硬编码 fallback 反而是"投资没投到位"（抽象在 stream 提取点泄漏）。
- **欠设计点**：README 宣称的 M3U/WebDAV/proxy 三项能力完全未实现却进 Quick Start；安全（超时/重定向校验/SSRF 白名单）、可观察性（health/metrics/graceful）、缓存层全部缺失。**这些是"宣称为成品、实为骨架"的欠设计**。

### 判定
**抽象成立，实现欠交付。** 核心折射链路（manifest→regex→interpolate→JSONPath→RSS→302）设计正确、代码干净、可作为 RSS 单功能原型运行；但"三棱镜"宣称只剩一棱（RSS），安全与生产可用性边界未达"可部署网关"门槛。更简等价方案不存在（RSSHub/RSS 不替代），故问题不在"该不该做"，而在"宣称与实现的差距需收敛"。

---

## 6. 风险清单（P0 → P3）

| ID | 风险 | fact 引证 | 严重度 |
|---|---|---|---|
| R1 | 开放重定向：302 目标无校验（Round 2 裁决 P0：控制 wrapper 响应即可武器化，非依赖 manifest 可控） | `routes.rs:100`、`mapper.rs:65-80` | P0 |
| R2 | 无超时 DoS：reqwest 无 timeout + 无 graceful shutdown | `provider.rs:20`、`main.rs:35` | P0 |
| R3 | README Quick Start 端点 404（/feed/m3u、/webdav）+ 镜像 Placeholder（Round 2 裁决 P0：无 Roadmap 框定=文档虚假） | `README.md:115,119,91`、`routes.rs:19-20` | P0 |
| R3a | SSRF 独立路径：target_url 经 wrapper 触发本地文件读/内网探测（无需写 providers） | `provider.rs:78`、`routes.rs:31` | P1 |
| R4 | 启动脆弱：单个坏 manifest 致进程退出 | `provider.rs:45,54`、`main.rs:22` | P1 |
| R5 | stateless 反例：enclosure URL 依赖 Host 头 + 兜底 localhost:3000（Round 2 裁决 P1） | `routes.rs:51-60` | P1 |
| R6 | proxy/delivery 投递模式未实现却进 SPECS；redirect 冒充 proxy 是架构选择 | `config.rs:16,73`、`routes.rs:100` | P1 |
| R7 | schema 运行时不加载，契约纸面化 | src grep `schema` 0 hit | P1 |
| R8 | 端口不一致（3000 vs 8080）致 enclosure 自引用错位 | `main.rs:30`、`README.md:94,100`、`routes.rs:54` | P1 |
| R9 | 无 /health /metrics /graceful shutdown | src grep 0 hit | P1 |
| R10 | `format_rfc2822(0)` 静默伪造"今天发布" | `rss.rs:57` | P2 |
| R11 | `map_stream` 硬编码 yt-dlp 字段（耦合泄漏） | `mapper.rs:71-73` | P2 |
| R12 | payload 插值无转义（target_url 注入 payload JSON） | `provider.rs:78` | P2 |
| R13 | 测试覆盖薄（错误路径/契约/集成/超时 0 覆盖） | `tests/routing_tests.rs` | P2 |
| R14 | CI 无 cargo-audit/coverage/MSRV | `ci.yml` | P2 |
| R15 | tokio "full" 过配 | `Cargo.toml:7` | P3 |
| R16 | fetch_feed/resolve_stream 重复、错误非 typed | `provider.rs:95-161` | P3 |
| R17 | find_provider 优先级冲突静默 | `provider.rs:59,63` | P3 |

---

## 7. 改进建议（按 ROI）

### Quick win（低成本高收益）
1. **README 收敛宣称**：把 `/feed/m3u`、`/webdav/`、`/play`、proxy 移入显式 Roadmap 段或删除；统一端口（建议 8080 并修 README）；镜像 tag 去占位。→ 解决 R3/R8 大半，消 P0 文档虚假。
2. **reqwest 加 timeout**：`Client::builder().timeout(Duration::from_secs(60)).build().unwrap()`（或配置化）。→ 解决 R2 的超时半。
3. **`/health` 路由 + with_graceful_shutdown**：~10 行。→ 解决 R9，改善 R2。
4. **stream_url 校验**：302 前校验 scheme ∈ {http,https}（可选 host 白名单）。→ 解决 R1。
5. **启动容错**：`load_from_dir` 对单个坏 manifest `log::error!` + `continue` 而非 `return Err`。→ 解决 R4。

### 中等
6. **响应缓存**：provider+url 为键的内存 TTL cache + RSS `Cache-Control`/ETag。→ 解决 R5 缓存面、改善 D3。
7. **补 map_stream 通过 manifest 配置 stream URL 路径**（消除硬编码 fallback）。→ 解决 R11，恢复解耦宣称。
8. **错误改 typed error**（thiserror）+ 抽 `invoke_action`。→ 解决 R16。
9. **补测试**：mapper 错误路径、/feed/rss 集成（mock provider）、map_stream 回归。→ 解决 R13。
10. **CI 加 cargo-audit + cargo-deny**。→ 解决 R14。
11. **schema 运行时校验**（启动时用 jsonschema 校验 manifest）或删除 schema 死字段。→ 解决 R7。

### 大改（按需）
12. **实现 M3U formatter + 路由**（trait 槽已预留，中等工作量）。→ 兑现 G1 的 M3U。
13. **实现 WebDAV VFS**（.strm/.nfo/-poster，SPECS §6 描述详细，工作量较大）。→ 兑现 G1 的 WebDAV。
14. **实现 proxy 投递**（消费 `delivery`/`proxy_response`，pipe chunks）。→ 兑现 G3。

---

## 8. 审计方法与证据索引（可复现性）

### 数据源分层
- **L0 fact（结论唯一依据）**：`src/*.rs` 9 模块全量读取；`Cargo.toml`/`Cargo.lock`；`tests/routing_tests.rs`；`examples/debug_resolve.rs`；`providers/{youtube,bilibili}.yaml`；`schemas/provider.schema.json`；`Dockerfile`；`rust-toolchain.toml`；`.github/workflows/{ci,docker,release}.yml`。
- **L1 宣称（对照集）**：`README.md`、`SPECS.md`。
- **L2 叙事（不读作结论依据）**：`.trellis/workspace/*`、TEAM B 过程文档默认不读。

### 复现命令
```bash
# gap 核实
grep -nE "feed/m3u|webdav|/play" src/*.rs src/**/*.rs        # 预期 0 hit
grep -n "delivery" src/*.rs src/**/*.rs                       # 仅 config.rs:16 定义
grep -rnE "timeout|with_graceful_shutdown|health|metrics|cache|schema" src/  # 关键缺口
grep -niE "roadmap|planned|WIP" README.md SPECS.md            # 预期 0 hit
grep -rnE "8080|3000|WEB_PORT" src/ README.md                 # 端口漂移
```

### 对抗式讨论存档
- channel：`audit-stream-prism`（`trellis channel messages audit-stream-prism --raw`，共 53 事件可查）
- Round 1：architect（seq 38）/ skeptic（seq 34）/ enduser（seq 41）由真实 claude worker spawn 跑完；ops（seq 52）由 sub-agent 补跑归档（原 worker turn 后超时退出未发回）。各角色 4 议题硬结论带 file:line。
- Round 2：adjudicator（seq 53）4 分歧裁决——开放重定向坚持 P0、SSRF 折中 P1、README gap 坚持 P0、stateless 折中 P1，均经源码核实。
- 角色结论归档：`.trellis/tasks/07-08-team-a-systematic-audit/audit-report.md`（本报告）+ channel 事件日志。

### 局限
- 本审计为静态只读，未运行服务做动态验证（如真实 provider 联调）；动态行为（yt-dlp 实际延迟、并发连接池耗尽）基于代码推断 + chatroom 推理。
- chatroom Round 1 中 ops 视角原 worker spawn 完成 turn但未发回 `--as ops` message，由 sub-agent 基于 fact 补跑并归档为 channel seq 52；Round 2 裁决为 sub-agent 同步跑后归档为 seq 53。其余 3 视角 Round 1 为真实 channel worker 产出。
- 审计期间未读 TEAM B 的 `.trellis/workspace/*`/`research/` 叙事作为结论依据（AC6）；README/SPECS 仅作 L1 宣称对照。
