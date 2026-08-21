# YouTube Composite 声明契约第一性审计（Addendum）

> **已被更高层裁决取代（2026-08-21）**：本文件对当前源码的事实观察仍有效；所有规范性内容——包括第 1 节的目标边界、第 3–6 节的字段裁决/设计建议、第 7–8 节的 schema/API v2 方案及第 9 节验收条件——仅保留为 Round 1–2 的历史记录，不得作为后续实施依据。用户指出 `output_profile` 等概念本身就是未经证明的 Core 先验；Round 3 已将目标收敛为固定媒体端口 + capability/implementation registry。当前且唯一的架构路线见 [core-capability-architecture-audit.md](./core-capability-architecture-audit.md)。

- 审计日期：2026-08-21
- 对象：`examples/providers/youtube-composite.yaml`
- 证据基线：当前工作区源码；旧 `_chatroom/audit-brief.md` 不作为事实来源
- 方法：TEAM A `architect` / `skeptic` / `ops` / `enduser` 四角色首轮审计，加一轮交叉压力测试
- 讨论存档：Trellis channel `audit-youtube-composite`，首轮 seq 3–6，压力测试 seq 7–11，判官裁决 seq 12

## 1. 结论

**P1：当前 YAML 能描述一个成功样例，但不是一个加载后即可证明成立的闭合声明。**

应保留的核心边界是：provider 把上游结果归一化成 `MediaResolution`，Core 将 composite resolution 交给稳定的 processor v1，processor 返回一个有限、可 seek 的 HLS VOD 或 static DASH URL，Core 再把它作为 `PlaybackTarget` 交给客户端。

问题出在 provider manifest 同时承载了六类变化原因不同的上下文：

1. URL 路由与 provider 选择；
2. 上游服务调用；
3. action response 的 envelope 解码；
4. feed/stream 领域映射；
5. processor 的部署地址、凭据与故障策略；
6. 最终播放格式选择。

这些字段虽然处于同一 YAML，却不属于同一所有者、生命周期或信任域。继续在现有扁平结构上增加 alias 会固化错误边界；目标应是一次不保留旧结构的 schema v2 破坏性重构。

## 2. 当前 response 能力事实

当前 `/v1/resolve` 与 `/v1/play/...` 最终都只消费一个 `PlaybackTarget`：

1. registry 按 priority 降序选取第一个 URL pattern 匹配的 provider（`src/provider.rs:82-83,112-119`）。
2. `resolve_stream` 调用 provider action，再按静态 mapping 生成一个 muxed source，或恰好一个 video 加一个 audio source（`src/provider.rs:161-187,235-280`；`src/mapper.rs:82-123`）。
3. direct source 直接成为 playback URL；composite source 必须调用 manifest 内的 processor（`src/provider.rs:175-186`）。
4. processor v1 收到 `operation: mux`、sources 和 output profile，返回 HLS/DASH playback URL（`src/processor.rs:23-43,69-77,121-137`）。Core 不代理媒体字节，seek 能力来自 processor 发布的有限 HLS VOD/static DASH 资源，不来自一次持续 mux 连接（`docs/media-processor-protocol.md:92-126`）。
5. `/v1/resolve` 的外部 JSON 目前只有 `{version, playback_url}`；`PlaybackTarget.content_type` 与 `expires_at` 没有对外返回（`src/routes.rs:180-201,222-238`；`src/model.rs:51-55`）。`/v1/play/...` 返回临时 redirect 和 `Cache-Control: no-store, private`（`src/routes.rs:308-314`）。

所以当前最终 response 能力是“把 direct 或 split source 收敛为一个可播放 URL”，而不是流代理或通用 response plugin。对于 composite，是否真的可 seek 是 processor 的媒体制品契约；Core 只验证协议 JSON、URL、content type 与 expiry 格式，不验证实际 playlist/segments。

## 3. 字段所有权审计

| 当前字段 | 当前语义 | 第一性所有者 | 裁决 |
|---|---|---|---|
| `id`, `version` | provider 身份；version 只进日志 | provider contract；兼容版本应另名 `schema_version`，内容修订另名 `revision` | 拆名；当前 version 无兼容语义（`src/provider.rs:69-72`） |
| `endpoint` | ytdlp wrapper 地址 | deployment service binding | 移出 portable provider |
| `priority` | 多 provider 冲突时的选择顺序 | deployment routing policy | 移出；example 的 200 会静默抢占 shipped provider |
| `actions.*` | 上游 request shape | 对应 operation | 保留，但改为 `operations.<name>.request` |
| 全局 `response_mapping.unpack_field` | 从 wrapper envelope 取 JSON 字符串并解析 | 对应 action response decoder | 下沉到 operation；缺失或解析失败必须报错 |
| `response_mapping.stream/feed/item` | 多个 operation 的领域输出映射 | 各 operation response | 拆开；feed/item 不应成为 playback-only provider 的必填项 |
| `components[].role` | 作者给数组路径贴的 video/audio 标签 | typed composite output | 改成 `sources.video` / `sources.audio` 键；role 不是对上游节点的证明 |
| `components[].headers` | processor 拉取某个媒体源时使用的 header | 单次 source resolution + deployment allowlist | 改成逐项 `source_request_headers` mapping |
| `media_processor.endpoint/headers` | Core 到 processor 的部署地址和身份 | deployment | 移出；凭据只能引用 secret |
| `output_profile` | HLS/DASH 的最终消费选择 | deployment playback policy / caller capability | 移出 provider |
| `timeout_seconds/max_attempts` | processor 故障与容量策略 | deployment execution policy | 移出，并增加 total deadline、并发和队列 |

## 4. 上下文关系必须显式化

当前 `unpack_field` 同时服务 feed 与 stream（`src/config.rs:47-54`），而 mapper 对缺失或不可解析的 unpack path 静默退回 raw JSON（`src/mapper.rs:139-149`）。JSONPath 直到请求发生时才 parse，parse failure 也只表现为没有值（`src/mapper.rs:152-180`）。

目标契约必须定义四个不同的求值根：

```text
raw action response
    -> response.decode selector
decoded operation value
    -> output/source selector
selected source node
    -> url/mime/codec/header value selectors
selected feed item
    -> item field selectors
```

每个 selector 都必须在字段定义处说明相对哪个 root 求值。加载期可证明 JSONPath 语法和跨字段形状；运行期负责证明 selector 在实际 response 上恰好命中期望类型。错误必须包含 manifest 文件、行列、完整字段路径、错误码和修复建议。

## 5. YouTube composite 示例的具体矛盾

### 5.1 `/best` fallback 与静态 composite mapping 冲突

action 请求 `bestvideo+bestaudio/best`（example `:22`），mapping 却只读取 `requested_formats[0]` 和 `[1]` 并固定声明 video/audio（example `:33-41`）。若 yt-dlp 使用 muxed `/best` fallback，`requested_formats` 可以不存在；当前 mapper 会在运行期失败，无法转入 direct 分支。

裁决：本例删除 `/best`，严格请求 split output。暂不引入任意 `when/path-exists` 条件 DSL。只有上游提供互斥的 `kind: direct|composite` 判别符，并有覆盖 fixtures 时，才值得加入 tagged union。

### 5.2 数组位置不是媒体角色

schema 和 loader 能证明 YAML 中恰好声明一个 video 与一个 audio role（`schemas/provider.schema.json:93-130`；`src/provider.rs:235-258`），却不能证明 `requested_formats[0]` 实际是 video、`[1]` 实际是 audio。mapper 只把 YAML role 复制到命中的 URL（`src/mapper.rs:102-120`）。

裁决：输出结构使用 `sources.video` / `sources.audio`；优先要求 ytdlp service adapter 输出命名节点。若必须直接消费数组，selector 应带可编译的 codec predicate，并用 response fixtures 验证顺序交换、缺流和错误 codec。

### 5.3 composite 与 processor 依赖没有加载期闭合

schema/serde 都允许没有 `media_processor`（`schemas/provider.schema.json:31`；`src/config.rs:17-18`），loader 只验证 stream mapping 形状。请求完成上游调用后才可能得到 `ProcessorNotConfigured`（`src/provider.rs:166-181`）。

裁决：provider 只声明 typed composite output；启动时联合验证 deployment 是否提供 composite playback processor。不把具体 processor ref 重新塞回 provider。

### 5.4 playback-only 被迫伪装成 feed provider

schema 与 Rust types 都强制 `fetch_feed`、feed mapping 和 item mapping 存在（`schemas/provider.schema.json:22-35`；`src/config.rs:31-54`）。这让 operation capability 由占位字段决定，而不是由真实支持能力决定。

裁决：`operations.resolve` 与 `operations.feed` 独立可选；存在即表示支持，并各自拥有 request/decode/output。

### 5.5 三种 header 同名但信任域不同

- action headers：Core 发给 source service（`src/provider.rs:208-219`）；
- component headers：processor 拉取媒体 origin（`src/mapper.rs:102-118`）；
- processor headers：Core 发给 processor（`src/processor.rs:151-169`）。

裁决：使用不同字段名。processor auth 只能来自 deployment `from_secret`。source header 的目标名必须静态列出，值可从 selected node 取标量；deployment 控制 allowlist、origin 和 redirect 策略。永久拒绝 Host、Proxy-* 与 hop-by-hop headers；Cookie/Authorization 默认拒绝。示例不得包含 `Bearer replace-me` 这类可复制 secret literal。

## 6. 并发与故障事实

当前并发行为不满足可控 processor gateway 的预期：

- 每个入站 resolve 都独立执行 provider call 和 processor call；Core 没有 semaphore、queue、singleflight 或 circuit breaker。reqwest `pool_max_idle_per_host(10)` 是 idle connection pool 配置，不是并发限制（`src/provider.rs:33-45,161-187`）。
- processor 的 `timeout_seconds` 是每次 attempt 的 timeout，不是 provider + 所有 attempts + backoff 的总 deadline（`src/processor.rs:55-114`）。
- 每个请求独立重试 transport failure、429、502、503、504；高并发故障会按 `max_attempts` 放大下游请求（`src/processor.rs:94-142,293-318`）。
- request id 包含 provider、target、profile、source URLs、metadata 和 header values（`src/provider.rs:283-336`）。它保证同一 request body 的 retries 使用同一幂等键，但签名 URL 变化时不会跨 resolution 去重。
- backoff jitter 由稳定 request id 和 attempt 决定（`src/processor.rs:310-318`）；相同输入的并发请求会得到相同 jitter，可能同步重试。

正确设计要区分三层：

1. **attempt idempotency**：同一 attempt 序列使用相同 body 与 key；
2. **in-flight exact dedupe**：只合并完整 processor body 一致、权限域一致的同时在途请求；
3. **cross-request job reuse/cache**：默认关闭。只有 provider 给出 `asset_id + revision + auth_scope + source_expires_at`，且 playback expiry 覆盖使用窗口时才可开启。

此外应分别给 provider 和 processor 配置并发预算、有界队列、总 deadline 与指标。容量不能依赖不安全的 target-only dedupe。

## 7. 目标字段树

portable provider contract：

```yaml
schema_version: 2
id: youtube-composite
revision: 1.0.0
match:
  url_patterns:
    - "^https?://(www\\.)?youtube\\.com/.*"
source_service: ytdlp
operations:
  resolve:
    request:
      path: /run
      method: POST
      body:
        args: ["-f", "bestvideo+bestaudio", "--dump-single-json", "{{target_url}}"]
    response:
      decode:
        json_string_at: "$.stdout"
      output:
        kind: composite
        sources:
          video:
            select: "<named video node or role predicate>"
            url_from: "$.url"
            mime_type_from: "$.mime_type"
            codec_from: "$.vcodec"
          audio:
            select: "<named audio node or role predicate>"
            url_from: "$.url"
            mime_type_from: "$.mime_type"
            codec_from: "$.acodec"
```

deployment-owned values：

```yaml
services:
  ytdlp:
    endpoint: http://ytdlp-wrapper:8080

provider_selection:
  youtube-composite:
    enabled: true
    precedence: 200
    override: youtube

media_processor:
  endpoint: https://media-processor:8090/v1/process
  auth:
    from_secret: media-processor-token
  output_profile: hls_vod
  timeout:
    attempt: 15s
    total: 35s
  max_attempts: 3
  limits:
    max_inflight: 8
    queue: 16
  allowed_source_headers: [Referer, User-Agent]
```

MVP 不需要同时暴露 `upstream_class`、`execution_class`、`capability`、binding 和 policy。一个 `source_service` symbolic binding、一个 typed `output.kind`、一份 deployment media processor policy 已足够。真有多个 processor 协议或 pipeline 后，再引入命名 pipeline，而不是预先向 manifest 作者收取抽象成本。

## 8. 对外 response v2 建议

内部 `PlaybackTarget` 已有 URL、content type 和 expiry，外部 JSON 应至少无损返回这三项：

```json
{
  "version": "2",
  "playback_url": "https://processor.example/session/master.m3u8",
  "content_type": "application/vnd.apple.mpegurl",
  "expires_at": "2026-08-21T19:30:00Z"
}
```

不建议静态返回 `seekable: true`。Core 没有验证实际媒体制品；seekability 应由 HLS VOD/static DASH conformance 和部署验收证明。`/v1/play/...` 可继续 redirect，`/v1/resolve` 负责返回完整 metadata。

## 9. 验收条件

进入实现前，schema v2 至少应有这些可执行验收：

1. resolve-only manifest 不需要 feed/action/item 占位字段；
2. 每个 operation 的 decode/output selector 有唯一、文档化的求值 root；
3. 非法 JSONPath、缺 service binding、composite 缺 processor、literal processor credential、非法 source header 在启动/validate 阶段失败；
4. 严格 split example 不含 `/best`，并有 video/audio 顺序交换、缺流、muxed-only fixtures；
5. provider 文件中不存在 concrete endpoint、processor secret、retry/capacity、priority/override；
6. generated JSON Schema 与 Rust runtime types/validator 在 CI 中保持同源；
7. 并发测试证明 max inflight、有界 queue、total deadline、exact in-flight dedupe 和不同 auth scope 不合并；
8. JSON response 保留 processor 返回的 content type 与 expiry；HLS/DASH seek 仍由 processor conformance 与用户的 Emby/Kodi 验收负责。
