# 无状态 STRM 播放 URL

## Goal

为 Jellyfin/Emby/Kodi 等能读取 `.strm` 的客户端提供稳定、可读、无 token 的播放入口。客户端保存 StreamPrism endpoint 与 YouTube 原始 URL；服务端每次请求现场匹配外置 Provider、解析流地址并返回临时重定向。

## Background and confirmed facts

- 当前播放入口是 `GET /resolve?url=...`，由 `ProviderRegistry::resolve_stream` 调用外置 Provider，再使用 Axum `Redirect::temporary` 返回临时重定向（`src/routes.rs:151-176`）。
- Provider manifest 在启动时从 `PROVIDERS_DIR` 加载；YouTube/Bilibili manifest 通过 HTTP 调用独立 `ytdlp-http-wrapper`（`src/main.rs:21-25`、`src/provider.rs:31-67`、`providers/youtube.yaml`）。
- Resin 的反向代理使用 protocol/host/escaped path/raw query 重建目标 URL；本任务只借鉴该 URL 编码形态，不引入 Resin 的 token、identity 或 sticky session。
- 部署边界已确认：首版只面向私有部署、LAN/VPN 或由反向代理保护的 endpoint，不承诺匿名公网服务。

## Requirements

- R1. 增加 Resin-like canonical path 入口：`/resolve/{scheme}/{host}/{path...}?{raw_query}`，例如 `/resolve/https/www.youtube.com/watch?v=abc`。
- R2. 只解码并校验 scheme、host；remaining path 保留 escaped 形式，raw query 原样拼接，重建出原始 `http(s)` URL 后复用现有 Provider registry。
- R3. 不引入 token、服务端 URL 映射、会话、持久化存储、内置缓存或认证层。
- R4. path 入口成功时返回临时重定向，默认沿用当前 307 语义并禁止永久缓存；不使用 301/308。现有 `/resolve?url=...` 继续兼容。
- R5. 对非法协议、空/非法 host、无法重建的 escaped path 返回 400；不改变现有 Provider 未匹配和 Provider 错误的基本行为。
- R6. 文档说明 `.strm` 示例、私有部署边界、path 组成规则和旧 query 入口兼容性。
- R7. 增加 parser 与路由回归测试，覆盖 raw query、多值 query、`%2F`、host:port、非法协议、非法 host 和旧 query 入口。

## Out of scope

- 服务端代理流、Range/206 转发、Cookie/Referer 注入。
- WebDAV VFS、自动生成媒体库目录、`.nfo`/poster。
- token/HMAC、匿名公网认证、URL 映射表。
- Provider 热加载、解析缓存、singleflight、M3U/RSS 输出格式重构。

## Acceptance Criteria

- [x] `GET /resolve/https/www.youtube.com/watch?v=abc` 能重建 `https://www.youtube.com/watch?v=abc` 并进入现有 Provider resolve 链路。
- [x] `GET /resolve/https/www.youtube.com/watch?v=abc&list=xyz` 保留完整 raw query，不把 `list` 当成 StreamPrism 参数。
- [x] escaped path（例如 `%2F`）、host:port 和合法 target query 能无损重建。
- [x] `ftp`、空 host、非法 host、畸形 escaped segment 返回 400。
- [x] 旧 `/resolve?url=<encoded-url>` 行为保持兼容。
- [x] 成功响应仍为临时重定向并带 `Cache-Control: no-store`；不产生持久服务端状态。
- [x] 单元/集成测试覆盖上述行为，且任务文件 fmt、clippy、cargo test 通过。

## Open questions

无。307 先沿用当前实现；若真实客户端验证失败，另立兼容性修复，不阻塞本任务。
