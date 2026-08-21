# B0 文档止血 + 删 delivery 死代码 执行计划

## 背景
TEAM A 审计完成（audit-report.md），next-steps.md 决策：先执行 B0 文档止血。TEAM B（用户）已拍板 7 个未决问题：
- 端口统一 **8080**
- M3U/WebDAV/proxy **移入 Roadmap**（保留为规划，SPECS 设计描述保留作参考）
- 架构定位 **A2 坚守无状态**（不做 B4 缓存层，README 写明无缓存/单实例为已知边界）
- `/play` -> 改 SPECS 用 `/resolve`
- delivery 死代码 **删除**（config.rs + providers/*.yaml + schema）
- 镜像 tag **落地真实 tag** `ghcr.io/killbus/stream-prism:latest`（去 Placeholder）
- 用户规模 **单用户/少量自托管**

## 分支
在 main 上新建分支 `b0-doc-triage` 执行（不直接污染 main）。B0 完成后由用户决定合并/PR。

## 改动清单（6 文件）

### 1. `README.md`
- **L3**：`high-performance, stateless` -> `stateless`（删 high-performance，A2 模式下不宣称高性能）。
- **L5**："refracts it into multiple standard protocol feeds (RSS/Podcast XML, M3U playlists, or a virtual WebDAV filesystem)" -> 改为"refracts it into standard protocol feeds (currently RSS/Podcast XML; M3U and WebDAV are planned — see Roadmap)"。
- **L13-24 ASCII 图**：把三路 (RSS)/(M3U)/(WebDAV) 改为单路 RSS（M3U/WebDAV 标注 planned 或从图移除）。
- **L29 Stateless**：改写为 A2 诚实边界："Stateless & Zero Disk Usage: No media bytes saved to disk. **Note: no response cache — every feed refresh re-runs the provider. Suited for single-user / low-subscriber self-hosting; for multi-subscriber deployments, put a caching reverse proxy (nginx/varnish) in front.**"
- **L32-35 Multi-Protocol Outputs**：保留 RSS 条目；M3U、WebDAV 条目改为"Planned (see Roadmap)"或移到 Roadmap 段。
- **L73-104 docker-compose**：端口 3000 -> 8080（L94 `"3000:3000"`->`"8080:8080"`、L100 `WEB_PORT=3000`->`WEB_PORT=8080`）；L91 镜像去 `# Placeholder tag` 注释。
- **L106-119 Quick Start §3 Subscribe**：删 M3U (L113-115) 和 WebDAV (L118-119) 两小节（已移 Roadmap）；保留 RSS；RSS URL 端口 3000->8080（L110）。
- **新增 Roadmap 段**（在 Technical Specifications 前）：列出 M3U、WebDAV VFS、proxy 投递、内置缓存（A1 演进）为 planned，并注明当前已知边界（无缓存/单实例/无 health/metrics/graceful shutdown——后者指向 B1）。

### 2. `SPECS.md`
- **L33 架构图**：`- RSS (Podcast XML), M3U (Playlist), WebDAV (VFS)` -> `- RSS (Podcast XML) [implemented]; M3U, WebDAV (VFS) [planned]`。
- **L185 §5.1**：`/play?url=...` -> `/resolve?url=...`（与 routes.rs:20 一致）。
- **§5.2 proxy / §6 WebDAV**：在段首加标注框 `[PLANNED — not yet implemented as of v0.1.0; see Roadmap]`，保留设计描述作参考（不删，因 Roadmap 保留为规划）。
- SPECS 顶部或 §1 加一句"Current implemented surface: /feed/rss, /resolve only"。

### 3. `src/config.rs`（删死代码，最小范围，不碰功能）
- 删 L16 `pub delivery: Option<DeliveryConfig>,`
- 删 L71-76 `#[allow(dead_code)]` + `DeliveryConfig` struct 整块。
- 注意：删后检查 `DeliveryConfig` 无其他引用（grep 已确认 0 消费）。

### 4. `providers/youtube.yaml`
- 删 L62-63 `delivery:` 块（`mode: "redirect"`）。

### 5. `providers/bilibili.yaml`
- 删 L58-61 `delivery:` 块（`mode: "redirect"` + `headers: Referer`）。注意：bilibili 的 Referer header 原本也未被代码消费（delivery 死代码），删除安全。

### 6. `schemas/provider.schema.json`
- 删 L115-132 `delivery` 顶级 property 定义块。
- 注意：`required` 数组（L6-13）不含 delivery，无需改。

## 不做（B0 边界）
- 不实现 M3U/WebDAV/proxy（B5，gate 在后续）。
- 不加缓存（A2 不做 B4）。
- 不加 /health/graceful shutdown/timeout（B1，下一批次）。
- 不改 routes.rs:54 兜底 localhost:3000（属 B1 代码改动，但若 B0 改 README 端口为 8080 而 routes.rs:54 仍 3000 会暂时不一致——在 Roadmap/已知边界里注明此点待 B1 修）。
- 不动 Cargo.toml、CI、Dockerfile。

## 验证
- `cargo build` 通过（删 delivery 后编译无残留引用）。
- `cargo clippy -- -D warnings` 通过。
- `cargo test` 通过（routing_tests.rs 不依赖 delivery）。
- `grep -rn delivery src/ providers/ schemas/` 预期 0 hit。
- `grep -nE "3000|Placeholder|/feed/m3u|/webdav|/play" README.md SPECS.md` 预期只剩 Roadmap/planned 标注里的提及。
- README 端口单一为 8080。

## 提交
B0 改动在 `b0-doc-triage` 分支提交（commit message 描述文档止血 + 删 delivery 死代码，引用 audit-report/next-steps）。是否合并/PR 由用户定。
