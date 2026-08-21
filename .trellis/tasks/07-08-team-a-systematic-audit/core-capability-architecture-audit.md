# StreamPrism Core 能力架构第一性审计

- 日期：2026-08-21
- 状态：本任务当前最高层架构裁决
- 取代范围：取代 [audit-report.md](./audit-report.md) 的架构/实施建议，以及 [youtube-composite-field-audit.md](./youtube-composite-field-audit.md) 的所有规范性字段、schema/API v2 和实施验收建议；两份旧报告仅保留历史审计与仍可由当前源码复现的事实观察
- 触发点：`youtube-composite` 暴露出声明字段以当前实现为本体，尤其是 Core 固定 `output_profile: hls_vod`
- 讨论证据：Trellis channel `audit-youtube-composite` Round 3，seq 13–19

## 1. 根本判断

现有问题不是 YAML 字段位置不够合理，而是 Core 先验地认定了这些概念属于平台本体：

- provider 必须同时拥有 feed 与 stream；
- response 必须通过 Core 的 JSONPath mapping 归一化；
- stream 只有 direct 或 video/audio components；
- composite 必须调用一种固定 `mux` processor；
- processor 只产生 `hls_vod` 或 `dash_static`；
- Core 再决定 JSON 或 redirect response。

这些并不是第一性事实，而是当前 YouTube + yt-dlp wrapper + 外部 mux 路径的实现词汇。把它们做成更整齐的 schema v2，仍然会把偶然实现固化为第二版平台本体。

当前源码直接证明了封闭世界假设：

- `ProviderManifest` 固定包含 capabilities、两种 actions、全局 response mapping 与可选 processor（`src/config.rs:5-19,31-54`）；
- `OutputProfile` 是 Core enum，且 Core 硬编码 HLS/DASH 名称与 MIME（`src/config.rs:121-150`）；
- processor request 固定 `operation: "mux"` 与 protocol `"1"`（`src/processor.rs:9,23-35,69-76`）；
- Core 依据 source 数量/role 写死 direct/composite 分支（`src/provider.rs:175-186,261-280`）；
- API response 写死 JSON 或 redirect（`src/routes.rs:217-238`）。

**最终裁决：StreamPrism 应从“字段驱动的 provider gateway”重构为“固定媒体端口 + 受治理能力注册表”的控制平面。**

## 2. 第一性输入与输出

用户真正表达的只有三件事：

1. **播放什么**：`ResourceRef`，例如一个 URL；
2. **要求怎样播放**：`PresentationRequirements`，例如 finite、random access、reconnect、minimum lifetime，以及标准 media type 偏好；
3. **如何交付给当前客户端**：`DeliveryRequirements`，例如 JSON metadata 或 HTTP redirect。

Core 不应让调用者指定 yt-dlp、ffmpeg、processor endpoint、plugin id 或 hosting transport。

最小稳定 IR 是：

- `ResourceRef@1`：待解析资源；
- `MediaAsset@1`：typed tracks、timeline、asset identity/revision、auth scope、source expiry 与 opaque locator/credential leases；
- `PresentationRef@1`：已物化的播放资源，包含 opaque locator、标准 media type、已证明 guarantees 与 expiry；
- `Delivery@1`：面向 API/客户端的 JSON、redirect 或其他交付描述。

locator 和 credential 是受作用域约束的 handle，不是可任意复制、记录或跨 origin 转发的字符串 map。

## 3. 固定三个版本化端口

```text
Resolve@1:
  (ResourceRef, RequestContext) -> MediaAsset@1

Present@1:
  (MediaAsset@1, PresentationRequirements, RequestContext)
  -> PresentationRef@1

Render@1:
  (PresentationRef@1, DeliveryRequirements, RequestContext)
  -> Delivery@1
```

`RequestContext` 传递 security context、deadline、cancellation、idempotency、budget 与最小权限 credential lease。Resolve/Present 声明 network/compute/storage/secret effects；Render 只做 API 边界投影，不把媒体字节拉回 Core。

当前只需要固定组合：

```text
Render(Present(Resolve(resource), presentation_requirements), delivery_requirements)
```

Resolve 之后可以根据实际 tracks/caps 选择 Present implementation；这是一次受约束的 registry selection，不等于需要通用图规划器。

`feed/item` 属 catalog application layer，可另定义 catalog port，但不能继续作为每个 resolver 的必填能力。

## 4. `hls_vod` 应是什么

`hls_vod` 不是 config profile，也不是插件名字。它是一个 versioned presentation capability contract 的简写，例如：

```text
media.presentation.hls.vod@1

input:  MediaAsset@1
output: PresentationRef@1
guarantees:
  media_type: application/vnd.apple.mpegurl
  duration: finite
  random_access: true
  reconnect: true
  stable_segments_for: declared lifetime
```

公开 API 不必暴露该内部 contract ID，可以使用标准 MIME 与结构化 requirements：

```http
POST /v2/present
Accept: application/vnd.apple.mpegurl

{
  "source": {"url": "https://youtube.com/..."},
  "require": {
    "duration": "finite",
    "seek": "random-access",
    "reconnect": true
  }
}
```

Core 的职责不是相信 `hls_vod` 这个名字，而是选择一个经认证、其 guarantees 蕴含全部 requirements 的 Present implementation。仅返回正确 MIME 的 endless/event playlist 不满足该能力。

## 5. Capability definition、implementation 与 binding

三者必须独立版本化，不能再合并成一个 manifest 节点。

### 5.1 Capability definition

平台治理的契约包，至少包含：

- namespaced id 与 contract major；
- canonical input/output IR schema fingerprint；
- typed requirements/guarantees；
- compatibility、conjunction/entailment 规则；
- effect 与 error contract；
- conformance suite id/digest。

新的 capability 可以由扩展包提供，不要求修改 Base Core enum；但未经注册 schema 和兼容规则的字符串不能参与协商。

### 5.2 Implementation descriptor

一个签名 artifact 对既有 capability 的实现声明：

- implementation id/version/artifact digest；
- 实现的 port 与 contract fingerprint；
- accepted input caps 与 produced guarantees；
- required effects、成本与容量信息；
- 已通过的 conformance suite digest。

implementation 不能仅通过自报字符串创造能力；descriptor 与运行结果都要验证。

### 5.3 Deployment binding

部署者只负责：

- pin/allowlist implementation；
- 选择 builtin、WASI 或 RPC hosting；
- 绑定 endpoint、mTLS/secret 与 effect grants；
- 配置 deadline、memory/fuel、inflight、queue、quota 与 circuit breaker；
- 设置确定性的候选顺序和 named user presets。

部署配置不能替 implementation 伪造 guarantees。

## 6. Core plugin 与外部微服务是同一语义端口

同一 Present capability 可以由不同 hosting 提供：

- **builtin**：编译进 Core，低调用成本，但共享进程权限和故障域；
- **WASI Component**：通过 WIT/IDL 实现同一 port，只授予必要 host imports，并限制 memory/fuel/deadline；
- **RPC**：外部微服务通过相同语义 contract/handshake 提供能力，使用 mTLS、endpoint allowlist、target concurrency、queue 与 circuit breaker。

WIT、RPC 和 service discovery 只解决 invocation/hosting，不定义媒体语义。切换 hosting 时，下列内容必须保持不变：

- Resolve implementation 与 `MediaAsset`；
- API requirements；
- presentation capability contract；
- conformance suite；
- Render 行为和客户端验收。

如果从 builtin 切换到 ffmpeg-over-ip adapter 还要修改 YouTube resolver、API 或 capability 名，说明 transport 已泄漏。

不可信 native Rust DSO 不是可接受的插件边界；Rust ABI 不稳定，且共享 Core 地址空间与权限。native implementation 要么视同 Core 发布，要么放入隔离进程。

## 7. 为什么现在不应实现通用 operator graph

GStreamer 的 element registry、typed pads 和 caps negotiation 是成熟参考，但当前只应借用 registry/caps 思路。StreamPrism 传递的是 descriptor/handle，不是媒体 buffer data plane。

当前事实只有线性路径：provider call → mapping → direct 或一次 processor → playback target → JSON/redirect。没有真实的 fan-out/fan-in、共享中间 artifact、checkpoint 或跨供应商多步组合需求。

只有同时满足以下条件，才允许把固定三端口升级为 Core 生成的静态 typed DAG：

1. 至少三个独立生产用例必须跨 implementation 组合不同长度或分支；
2. intermediate IR 已能独立版本化并通过跨 transport conformance；
3. identity/auth/expiry/effects 有可组合规则；
4. 搜索空间有界，同一 registry snapshot 的 plan 确定且可解释；
5. Core 已拥有 intermediate artifact lifecycle、partial retry、join/cancel 与 compensation 语义。

即使未来满足，DAG 也应是 Core 的内部、静态验证 IR，不是用户可写 YAML。

## 8. 声明式 mapping 的正确位置

Core 应删除 universal provider/feed/stream/JSONPath mapping。异构来源的归一化属于 Resolve implementation。

简单 HTTP+JSON 来源仍可低代码接入，但形态应是一个普通插件：

```text
http-json-resolver implements Resolve@1
```

该插件拥有自己的 generated config schema、受限纯投影表达式、fixtures、timeout 与资源限制。它的 config 不进入 Base Core ontology。

当需求出现条件分支、fallback shape、join、动态 header derivation、错误恢复或版本协商时，mapping 已经成为贫弱编程语言，应改写为 typed resolver implementation，而不是继续扩充 YAML DSL。

## 9. YouTube split A/V 到 seekable HLS

1. YouTube Resolver implementation 执行严格 split resolution，独自理解 yt-dlp response，产出 `MediaAsset@1`：video/audio tracks、codec/timeline、opaque source leases、asset revision/auth scope/expiry。Core 不知道 `requested_formats[0]`。
2. 调用方或 `media-server` preset 要求 HLS、finite、random access、reconnect 与 minimum lifetime；没有 `output_profile`。
3. Registry 在 Present slot 选择一个经 HLS VOD conformance 认证的 implementation。它可以是 builtin，也可以通过 RPC 调用 ffmpeg-over-ip adapter。
4. Core 验证 source lease、effect grants、deadline 与容量后 seal 本次 selection；执行期间不 silent fallback 到 direct 或另一 implementation。
5. Presenter 在自己的故障域内 mux/package/publish，返回 `PresentationRef@1`。conformance 验证 ENDLIST、HEAD、断线重连、中/末段 seek 与 segment lifetime；Core 再校验 URI、media type、guarantees 与 expiry。
6. Render 根据调用面输出完整 JSON metadata 或 307。Emby/Kodi 仍只消费稳定播放 URL。

这一流程中，替换 Presenter hosting 只改 deployment binding；新增 DASH/LL-HLS 等能力只安装新的 contract/implementation，不修改 YouTube Resolver 或 Core enum。

## 10. 选择、并发和故障语义

启动/readiness 阶段生成 immutable registry snapshot，校验 contract major/fingerprint、artifact signature、hosting handshake、effect grants、secret refs、容量与默认 preset 是否有候选。请求在 Resolve 得到 observed asset 后完成 Present selection，记录 registry generation、选择原因及每个拒绝候选的 typed reason。

运行期间：

- health 只能剔除候选，不能降低 requirements；
- plan/selection seal 后不能因 5xx 隐式换 implementation；
- retries 固定 implementation revision 与 idempotency scope；
- global → capability → implementation → tenant 分层限制 inflight、queue 与 quota；
- retry 共用一个 total deadline/budget；
- source credential lease 只交给被选 implementation，并绑定 origin/auth scope/expiry；
- URL、header、secret 不进入日志或 metric labels。

conformance failure 与普通健康失败分开：前者 quarantine implementation，后者触发 circuit/availability 处理。

## 11. 产品表面

普通用户只面对：

- 播放什么；
- 要求怎样播放；
- 获得的 URL/media type/expiry 或明确不可满足原因。

部署者只面对：

- 安装和启用哪些实现；
- hosting binding、secret/effect grants、limits；
- 默认播放 preset。

插件作者只面对：

- 选择实现 Resolve、Present 或 Render 中的一个 port；
- 使用 SDK/WIT/IDL 生成类型；
- 通过对应 contract fixtures/conformance。

capability fingerprint、plan generation、transport 与 rejected candidates 放在 `plugins list`、`validate`、`plan explain` 和 tracing 中，不倾倒进普通用户配置。

## 12. 明确否定

1. 不继续扩充 Core `OutputProfile` enum；
2. 不把 `hls_vod` 从 provider 机械搬到 deployment 后宣称解耦完成；
3. 不接受无 schema、无 conformance 的 capability 字符串；
4. 不把任意 HTTP/JSONPath/condition/secret/operator graph 暴露成 YAML；
5. 不把 HLS/DASH manifest AST 当作 split tracks 的 universal canonical IR；
6. 不把 WASI/WIT 或 RPC 本身误称为 capability architecture；
7. 不在 runtime 因实现失败静默降低 constraints 或切换语义；
8. 不为尚不存在的多步组合需求预建通用 workflow engine。

## 13. 下一阶段门槛

在修改 `youtube-composite.yaml` 或实施 schema v2 前，应先形成 capability architecture RFC，至少冻结：

1. 四个 IR 的字段、生命周期与安全标签；
2. 三个 port 的 versioned typed contract 与 error model；
3. capability definition/implementation descriptor/binding 的分层；
4. constraint/guarantee matching 与 selection determinism；
5. builtin/WASI/RPC hosting adapter 边界；
6. conformance、readiness、quarantine 与 explainability；
7. deadline、idempotency、inflight/queue、auth scope 与 expiry 传播；
8. 当前 direct 与 processor 路径如何作为首批 Resolver/Presenter/Renderer implementation 迁入。

本项目已明确不以向后兼容为目标。迁移应在新 contracts 验收后一次性移除旧 `ProviderManifest`/`OutputProfile`/processor 特例，不保留双真源 alias 或长期 legacy execution path。
