# Chatroom 讨论：.strm 支持怎么落地

## 争议起点（用户直觉 vs SPECS 原设计）

用户提出：`.strm` 文件本质就是"一行纯文本 URL"，能不能像 M3U 那样，用一个无状态路由直接返回纯文本，而不搞 WebDAV？这更贴合项目"无状态折射网关"定位（用户已在 next-steps 决策中选 A2 坚守无状态）。

而 SPECS §6 的原设计把 `.strm` 放进 WebDAV VFS：一个内存 WebDAV 服务器，动态生成目录树 `channels/频道名/[日期]标题[video_id].strm`，每个 .strm 配套 `.nfo`（XML 元数据）+ `-poster.jpg`（封面），供 Jellyfin/Emby/Kodi 刮削。

## 已确认 fact（当前代码 b1-b3 已合并到 main）

- 现有路由：`/health`、`/feed/rss`、`/feed/m3u`、`/resolve`（src/routes.rs:19-26）。
- `Formatter` trait（formatter/mod.rs:5）：`format(&self, feed: &MediaFeed, host_uri: &str) -> Result<String, String>`——签名是"一个 feed → 一个文本串"。RssFormatter、M3uFormatter 各一实现。
- M3U 实现（formatter/m3u.rs）：`#EXTM3U` + 每 item 一行 `#EXTINF:{duration}:{title}` + 一行 `{host_uri}/resolve?url={encoded}`。~21 行，无状态。
- resolve 链路：enclosure/条目 URL 都指向 `/resolve?url=...`，客户端拉取时 302 到真实流（routes.rs:167-176）。这是"stateless 折射"的核心：feed 里存的是可解析的间接 URL，不是直连流。
- MediaItem 字段（model.rs）：id/title/description/pub_date/duration/original_url/thumbnail_url。够生成 .nfo 基本元数据（title/plot/aired/thumb）。
- 用户已决策 A2 坚守无状态（next-steps.md）：不做内置缓存、不做状态化重构。
- WebDAV 需要实现 PROPFIND/OPTIONS 等方法，Axum 不原生支持，需额外 crate 或手写协议。

## 4 个议题（每角色对每议题表态：立场 + fact 依据 + 定级/建议）

### 议题1：.strm 的最小正确形态是什么？
- 选项 A：单文件纯文本路由 `/feed/strm?url=...` 返回一行 `{host_uri}/resolve?url=...`（跟 M3U 一样轻，无状态，Content-Type text/plain）。
- 选项 B：多文件打包，`/feed/strm?url=...` 返回一个 zip，内含 `频道/标题.strm`（+ 可选 .nfo/poster）目录结构，供用户解压到媒体库。仍无状态（zip 内存生成）。
- 选项 C：完整 WebDAV VFS（SPECS §6 原设计），动态目录树 + .nfo + poster，Jellyfin 直接挂载。需状态/协议实现。
- 关键问题：Jellyfin/Emby 消费 .strm 的真实机制是什么？单个 .strm 纯文本 URL 能不能被媒体库直接刮削？还是必须放进它扫描的目录结构里？

### 议题2：.strm 和 M3U 是否功能重复？
- 两者都是"纯文本 + 指向 /resolve 的 URL"。M3U 给播放器（VLC/Infuse 直接播放列表），.strm 给媒体库（Jellyfin/Emby 刮削成媒体条目）。
- 消费场景是否真的不同到值得单独一个输出格式？还是 .strm 只是 M3U 的一种变体（去掉 #EXTM3U 头、每 item 一个文件）？
- 如果单文件 .strm 就是"一行 URL"，它和直接给用户一个 /resolve URL 有何区别？用户为什么需要 .strm 格式而不是直接用 /resolve？

### 议题3：不做 WebDAV 会丢失什么？值不值得？
- SPECS §6 的卖点是 Jellyfin 里能看到带封面/元数据的"媒体库"体验（.nfo + poster）。
- 若走选项 A（单文件纯文本），用户拿到的只是 URL，无法直接进 Jellyfin 媒体库（Jellyfin 扫的是文件系统目录，不是一个 HTTP 纯文本响应）。
- 若走选项 B（zip 打包目录结构 + .nfo），用户解压后能进媒体库，但是"快照"——频道更新后要重新下载解压，非动态。
- 这个"丢失动态性"对目标用户（单用户/少量自托管，A2）是否可接受？

### 议题4：与项目定位（无状态折射网关）的契合度
- 用户论点：单文件纯文本 .strm 最贴合"无状态"定位，不引入 WebDAV 的状态/协议复杂度。
- 反方论点：如果 .strm 单文件只是"一行 URL"，它没解决 Jellyfin 用户的真实需求（媒体库刮削），等于宣称支持 .strm 但用户用不起来——重蹈审计发现的"文档虚假"覆辙。
- 折中：选项 B（zip 目录快照）是否是"无状态"与"可用性"的最佳平衡？

## 输出要求
每角色对 4 议题：一句话立场 + ≤2 条 fact 依据 + 对"选 A/B/C"的投票 + 一个预期被反驳点。architect 辩护抽象契合度，skeptic 攻击"单文件 .strm 是否真能用/是否文档虚假 2.0"，ops 关注无状态/部署，enduser 站在 Jellyfin/Emby 实际用户角度说"我拿到这个东西能不能用起来"。
