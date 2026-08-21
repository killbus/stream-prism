# StreamPrism 下一步计划（TEAM A chatroom 决策）

> 主持：coordinator（基于 `audit-report.md`，所有 fact 经源码二次核实）
> 模式：4 角色对抗式表态 -> A/B 裁决 -> TEAM B 未决问题 -> 下一步行动
> channel 归档：`audit-stream-prism` seq 58（`trellis channel messages audit-stream-prism --raw`）
> 决策日期：2026-07-08

---

## 一、4 角色表态

### architect（架构视角：抽象成立性与演进路径）

**决策点 A（架构定位）- 倾向 A3 折中**
报告 §5 已裁定"抽象成立、实现欠交付"。无状态是 *核心* 的真实属性（`routes.rs:17` `Arc<ProviderRegistry>` 确为只读 registry，无会话/无磁盘），R5 的"enclosure 依赖 Host 头"是 *格式化期输入* 泄漏，修在 `routes.rs:51-60` 即可消除，不构成"必须整体状态化"的理由。ops 主张的 TTL+ETag+singleflight 是 *部署可用性增强*，可作为 core 外的可插拔层，不应绑架核心定位。强行 A1 会让 ~40 LOC 的 registry 变成 AppState 容器，违背"廉价抽象"的第一性结论。A2 过激--把缓存全推给部署者等于承认 gateway 不可独立生产可用。A3 保留核心纯度同时给生产留出路，与 §4.5 议题4 裁决"架构可降级为 stateless 核 + 可选缓存层"一致。

**决策点 B（修复路线图）- 先止血后兑现，缓存可后置**
报告 §7 已分 quick win / 中等 / 大改三档，但执行序应是：(1) 文档收敛（建议1，消 P0 虚假宣称，`README.md:115,119` 端点 404）+ 安全 quick win（建议2/3/4/5，消 R1/R2/R4）--这两批无依赖可并行，~1-2 天；(2) 修 R5/R8 的 enclosure/端口错位（`routes.rs:51-60`、`:54` 兜底 `localhost:3000`、`main.rs:30` vs `README.md:94`），这是"已实现那条棱能不能用"的最后一公里；(3) 缓存（建议6）单独立项，作为 A3 的可选 feature flag，不阻塞前面批次；(4) M3U/WebDAV/proxy 大改（建议12-14）放最后，且需 TEAM B 先拍板"做 vs 删宣称"。

### skeptic（怀疑视角：宣称可信度与最小可用性）

**决策点 A - 倾向 A2，但接受 A3 作为底线**
报告 §4.5 议题4 裁决"zero state 在 enclosure 生成行为破产"--R5 是真反例，但根因是 `routes.rs:54` 把 Host 当配置源。A1 会引入新状态面（缓存失效/TTL 一致性/singleflight 锁泄漏），对一个目前仅 RSS 单棱、`tests/routing_tests.rs` 只有 4 个空 registry 测试的项目，是过早投资。A3 的"可选缓存 feature flag"听起来稳，但风险是默认关闭时仍不可生产部署、默认开启时又背 stateful 包袱--两头不讨好。诚实的做法是 A2：明确把"无缓存、单实例、刷新重跑 wrapper"写进 README 作为已知边界，让部署者用 nginx/varnish 前置。若 TEAM B 确认目标用户规模需要内置缓存，再升 A1。当前 fact 不足以支撑状态化投入。

**决策点 B - 文档收敛必须第一批，且 M3U/WebDAV 在 TEAM B 拍板前一律移入 Roadmap**
报告 §2 G1/G4 + §6 R3 把 `/feed/m3u`、`/webdav/` 404 定 P0 文档虚假，无 Roadmap 框定（`grep roadmap|planned|WIP` 0 hit）。这意味着**第一批不能只"修文档"，必须"删/降级宣传中的未实现项"**--把 M3U/WebDAV/proxy/`/play` 全部移入显式 Roadmap 或删除，直到真正实现。否则无论修多少安全 quick win，README 仍在撒谎。R1 开放重定向（`routes.rs:100`）与 R2 无超时（`provider.rs:20`）应同批，因为它们是"已实现棱"的真实安全洞，不是宣称问题。缓存（建议6）与 M3U/WebDAV（建议12-14）都不应进入"止血批次"--前者依赖 A 决策、后者依赖 TEAM B 决策。

### ops（运维视角：可部署性与生产坑）

**决策点 A - 强烈主张 A1，但接受 A3 作为 A 决策前的过渡**
报告 §4.5 ops 核心论断已归档：无缓存是架构边界非补丁--每次 `/feed/rss` 刷新 POST `--flat-playlist --dump-single-json`（`youtube.yaml:23`），大频道数十秒，多订阅者周期刷新打爆 wrapper / 被 yt 限流；加 provider 需全实例重启（无 reload）；滚动更新无 `with_graceful_shutdown`（`main.rs:35`）掉请求；wrapper 慢死无 timeout 致假活。这些不是"部署者前置 nginx 能解决"--nginx 缓存不了 POST 响应体里的 enclosure URL，singleflight 必须在进程内做。所以 A2 把缓存全推给部署者是甩锅。但 A1 的状态化重构（`Arc<ProviderRegistry>` -> `Arc<AppState{registry,cache}>`）触及 `routes.rs:17` 签名，工作量大、需测试覆盖（当前 R13 几乎为零）。折中：**A3 作为过渡，A1 作为生产可用目标**--先按 A3 落地可选 in-memory 缓存 feature flag 验证路径，证明价值后再固化为默认。

**决策点 B - 先让它"可部署"，再谈"兑现宣称"**
ops 视角下，R9（无 health/metrics/graceful shutdown）+ R8（端口矩阵错位：K8s 3000 监听 8080 + `routes.rs:54` 兜底 `localhost:3000` 致 enclosure 全 404）+ R2（无 timeout + 无 graceful）是"连稳定运行都做不到"的三件套，优先级高于 M3U/WebDAV 功能兑现。批次应为：(0) 文档止血（与 skeptic 一致，但 ops 更看重端口/镜像同步修正，否则部署即失败）；(1) 可部署性三件套--`/health`、`with_graceful_shutdown`、reqwest timeout + 端口统一为 8080、修 `routes.rs:54` 兜底；(2) 安全 quick win（R1 校验、R4 容错、R3a SSRF target_url 转义，`provider.rs:78`）；(3) 缓存（依赖 A 决策）；(4) 功能兑现（依赖 TEAM B）。ops 不接受"先做 M3U 再修可部署性"--那是给一个跑不稳的进程加功能。

### enduser（终端用户视角：getting-started 能不能跑通）

**决策点 A - 弱相关，倾向 A3 但要求 README 诚实**
enduser 不关心 stateful/stateless，关心"按 README 复制的 URL 能不能播"。当前 `README.md:110` 的 `/feed/rss` 是唯一能跑通的，`:115` M3U、`:119` WebDAV 直接 404，`:91` 镜像 Placeholder，`:94` 端口 3000 但 `main.rs:30` 默认 8080--第一步就失败。A1/A2/A3 对 enduser 的差异只在 README 怎么写：A2 会写"需自备缓存层"（劝退小白），A3 会写"默认无缓存，开启 `--features cache` 后适合多订阅者"（清晰），A1 会写"内置缓存可直接用"（最好但最贵）。enduser 投票给"先把 README 改诚实"，至于 A 选哪个看 TEAM B 愿投多少。

**决策点 B - 第一批必须是"README 复制即能用 RSS"，其余全部 Roadmap**
enduser 的验收标准极简：照 README 走，`http://localhost:8080/feed/rss?url=...` 在播客客户端订阅成功且 enclosure 能 302 到真实流。这要求：(a) 端口统一（修 `README.md:94,100` 或 `main.rs:30` 二选一）；(b) `routes.rs:54` 兜底 `localhost:3000` 改成与实际端口一致或从配置读；(c) 镜像 tag 落地（`README.md:91` 去占位）。这三项是"已实现棱能不能被用起来"的前提。安全 quick win（R1/R2）enduser 不直接感知但要求"不被坑"。M3U/WebDAV enduser 想要，但宁要"诚实说没有"也不要"复制就 404"--所以同样要求先进 Roadmap。

---

## 二、决策点 A 裁决

**TEAM A 裁决：选 A3（stateless 核 + 可选 in-memory 缓存 feature flag），并将"生产可用需 A1 状态化"作为显式演进目标写入 Roadmap。**

理由（基于报告 fact，非折中调和）：

1. **报告 §5 已定调"抽象成立、实现欠交付"**。核心 `Arc<ProviderRegistry>`（`routes.rs:17`）是只读结构，R5 的"stateless 反例"根因在 `routes.rs:51-60` enclosure 生成期对 Host 头的依赖，是**可局部修复的格式化输入泄漏**，不构成"核心必须整体状态化"的论证。A1 在当前测试覆盖（R13，`tests/routing_tests.rs` 仅 4 个空 registry 用例）下引入 `Arc<AppState{registry,cache}>` + TTL + singleflight 锁，是过早投资且新增一致性/锁泄漏面。

2. **ops 的"无缓存=架构边界"论断成立但不即时强制**。报告 §4.5 归档 ops 核心论断为"生产可用需 TTL+ETag+singleflight 触及状态化重构"--这是**生产可用目标**，与"当前批次该做什么"不同。A3 的 feature flag 路径让缓存可落地验证、价值可证伪，证明后再固化为默认（演进到 A1），符合报告 §4.5 议题4 裁决"架构可降级为 stateless 核 + 可选缓存层，定位未全面否定"。

3. **A2 不可接受**：报告 §4.5 ops 详列 5 个生产坑中，"nginx 缓存不了 POST 响应体里的 enclosure URL、singleflight 必须进程内"--把缓存全推部署者等于承认 gateway 不可独立生产可用，与 §5"问题本体真实存在、更简等价方案不存在"的第一性结论矛盾。

**对 README 定位的影响**：
- 当前 README Key Features 的 "Stateless & Zero Disk Usage / high-performance gateway"（G5）须改为："Stateless core (zero disk) with optional in-memory response cache (feature flag) for multi-subscriber deployments."
- 必须新增 Roadmap 段，框定"内置缓存固化为默认（A1 演进）"为既定方向，与"无缓存"作为当前已知边界并列。
- "high-performance" 在缓存未默认开启前应删除或改为 "low-overhead"。

---

## 三、决策点 B 修复路线图

| 批次 | 包含项（报告建议#） | 对应风险 | 依赖 | 工作量 | 验收点 |
|---|---|---|---|---|---|
| **B0 文档止血** | #1 README 收敛宣称：`/feed/m3u`、`/webdav/`、`/play`、proxy 移入显式 Roadmap 或删除；统一端口为 8080（修 `README.md:94,100,110,115,119`）；镜像 tag 去占位（`README.md:91`）；新增 Roadmap 段 + 写明 A3/A1 演进 + 缓存边界 | R3, R8（文档侧）, G4, G5, G8, G9 | 无 | S | `grep roadmap\|WIP README.md` 非 0；README 所有 Quick Start URL 实测不 404；端口单一来源 |
| **B1 可部署性三件套** | #2 reqwest timeout（`provider.rs:20` 加 builder + 60s）；#3 `/health` 路由 + `with_graceful_shutdown`（`main.rs:35`）；修 `routes.rs:54` 兜底 `localhost:3000` -> 从 `WEB_PORT`/Host 派生或显式配置；端口单一化 8080 | R2, R9, R8（代码侧）, R5（enclosure 端口部分） | B0 | S | `curl /health` 200；SIGTERM 后在途请求完成而非断；慢 provider 60s 超时返回 504 非永久挂起；远程客户端 enclosure URL 含正确 host:port |
| **B2 安全 quick win** | #4 stream_url scheme 校验 ∈ {http,https}（`routes.rs:100`）；#5 启动容错（`provider.rs:45,54` 改 `error!+continue`）；target_url 转义（`provider.rs:78`，R3a SSRF）；endpoint 内网白名单可选配置（R3a） | R1, R3a, R4, R12 | B0 | S-M | 302 目标非 http(s) 被拒 400；坏 manifest 不致进程退出仅 warn；`url=file://` 经 wrapper 不触发本地文件读 |
| **B3 测试与契约加固** | #8 typed error（thiserror）+ 抽 `invoke_action`；#9 补 mapper 错误路径 + /feed/rss 集成（mock provider）+ map_stream 回归；#10 CI 加 cargo-audit/deny；#11 schema 运行时校验或删死字段（`delivery`/`DeliveryConfig`，`config.rs:16,73`） | R7, R13, R14, R16 | B1, B2 | M | cargo-audit CI gate 绿；mock provider 集成测试覆盖 fetch/resolve/format；未知 manifest 字段被拒或显式忽略并 warn |
| **B4 可选缓存层（A3 落地）** | #6 provider+url 键 in-memory TTL cache + ETag/304 + singleflight，置于 `--features cache` feature flag；`Arc<ProviderRegistry>` -> `Arc<AppState>` 重构（`routes.rs:17`）；同批补 #7 map_stream 通过 manifest 配置路径消除硬编码（`mapper.rs:71-73`） | R5（缓存面）, R11, D3 | B3（需测试覆盖才动状态化） | M-L | feature off 行为同 B1 后；feature on 时同 url 命中 cache、304 链路通、并发 singleflight 仅 1 次 wrapper 调用；map_stream 不再硬编码 `$.url` |
| **B5 功能兑现（依赖 TEAM B 拍板）** | #12 M3U formatter + 路由（trait 槽已预留）；#13 WebDAV VFS；#14 proxy 投递（消费 `delivery`/`proxy_response`） | G1, G3, R6 | TEAM B 决策"做 vs 删宣称" | L | 若做：M3U 在 VLC/Infuse 订阅成功；WebDAV 在 Jellyfin 出片；proxy pipe chunks 且注入 header。若删：从 SPECS §5.1/§5.2/§6 与 README Roadmap 移除 |

**批次执行原则**：
- B0/B1/B2 可部分并行（B0 纯文档、B1/B2 代码改动点不重叠），B0 必须最先或同批，因为它定义"宣称集合"。
- B3 是 B4 的前置--状态化重构（`Arc<AppState>`）在测试覆盖不足时风险过高（R13）。
- B5 严格 gate 在 TEAM B 决策之后，避免"做完发现该删"的返工。
- B4 是 A3 的落地批次，也是通往 A1 的验证步骤；其结果直接决定是否在后续迭代把缓存固化为默认（升 A1）。

---

## 四、需 TEAM B（项目方）拍板的未决问题

1. **目标用户规模与部署形态**：单用户自托管（A2 可接受、缓存可外置）还是多订阅者/多实例生产（必须 A1 内置缓存+singleflight）？这直接决定 A3 的 feature flag 默认开/关，以及是否要演进到 A1。报告无此数据，TEAM B 必须给。
2. **是否接受 stateful 演进**：A3 是过渡，A1 是生产目标。TEAM B 是否接受 `Arc<AppState>` 状态化重构改写 `routes.rs:17` 签名、放弃"纯无状态核心"宣传？若不接受，则强制走 A2，须重写 README 定位并接受"不可独立生产可用"。
3. **M3U/WebDAV/proxy 三项宣称：做还是删**？报告 §7 建议12-14 是大改（L），B5 工作量最大。若 TEAM B 不打算近期做，应从 README Key Features + SPECS §4/§5.1/§5.2/§6 删除，而非留在 Quick Start。当前"0 实现 0 桩 0 Roadmap"状态（G1/G3/G4）不可继续。
4. **`/play` vs `/resolve` 命名**：SPECS §5.1 宣称 `/play`，源码是 `/resolve`（`routes.rs:20`，G2）。是改代码加 `/play` 别名，还是改 SPECS/README 用 `/resolve`？影响 B0 文档收敛的具体动作。
5. **`delivery`/`proxy_response`/`DeliveryConfig` 死代码（`config.rs:16,73`，R6/R7）**：B5 做则消费，不做则删字段 + 同步删 `provider.schema.json` 对应 enum。TEAM B 决定 schema 是"契约"（B3 运行时校验）还是"纸面"（删死字段）。
6. **端口单一来源**：8080（`main.rs:30`/Dockerfile 默认）还是 3000（`README.md:94,100`）？B0/B1 必须二选一并贯通 env/docs/compose/routes 兜底。报告未替 TEAM B 拍。
7. **镜像 tag `Placeholder`（`README.md:91`）**：是否已有可发布的 `ghcr.io/killbus/stream-prism:latest`？B0 要么落地真实 tag 要么删除 compose 段。docker.yml workflow 推 `ghcr.io/${{ github.repository }}`（实际 repo 决定），需 TEAM B 确认 repo 名与 README 一致。

---

## 五、一句话下一步行动

**先执行 B0（文档止血，~0.5 天，零代码风险）并行启动 TEAM B 决策征询（问题1-7），B0 完成后立即进入 B1 可部署性三件套--在 TEAM B 拍板前不触碰 B4/B5。**

---

## 附：执行依赖图

```
B0 文档止血 ─┬─> B1 可部署性三件套 ─┐
            └─> B2 安全 quick win ──┴─> B3 测试与契约加固 ─> B4 可选缓存层(A3)
                                                              │
                                                              └─(价值证伪后)─> A1 演进(缓存固化默认)
            TEAM B 决策(问题1-7) ──────────────────────────────> B5 功能兑现/删宣称
```
