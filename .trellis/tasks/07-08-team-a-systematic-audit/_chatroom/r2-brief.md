# Round 2 压力测试：裁决分歧

你们 3 个（architect/skeptic/enduser）的 Round 1 暴露了 4 个关键分歧。TEAM A 需要你们各自对这些分歧给出**最终裁决**：坚持原判 or 让步改判，并给出**一条最硬的 fact 反证或确认**（用 file:line）。不要复述 R1，只回答分歧。

## 分歧1：开放重定向定级（routes.rs:100 `Redirect::temporary(&stream_url)` 无校验）
- skeptic: P0（任意重定向 oracle，影响最终用户）
- architect/enduser: P1（信任边界，需 manifest 被篡改才武器化）
**裁决问题**：在**默认部署**（docker-compose 挂 `./providers:/app/providers`，无 HTTP 写入面）下，攻击者现实控制 manifest 的路径是否成立？若仅"运维故意/误写"才触发，是 P1 还是 P0？给一条 fact。

## 分歧2：SSRF 前提（provider endpoint 可任意内网，provider.rs:102）
- skeptic: P1（providers 可挂载可写）
- architect: P2（需已有 fs 写权，SSRF 是其最不痛伤口）
**裁决问题**：谁能写 `./providers`？compose 把它作为 bind mount 来自宿主机受信运维；代码无 `/providers` 写端点。在此威胁模型下，SSRF 是 P1 还是 P2？若攻击者已能写 providers 目录，他还能做什么比 SSRF 更糟的（如直接改 delivery 投递恶意 302）？

## 分歧3：README/Quick Start 宣称未实现（/feed/m3u、/webdav/、/play、proxy）
- enduser: P0（getting-started 第一步 404 + 镜像 Placeholder tag）
- architect: P1（RSS 工作路径自洽，缺的是附加输出，trait 槽已预留）
**裁决问题**：区分标准是"README 有无 Roadmap 框定"。事实：README **无任何 Roadmap/planned 字样**，把 /feed/m3u、/webdav/ 以可复制 URL 写进 Quick Start。这是"未完成 MVP"还是"文档虚假"？镜像 tag 自标 "Placeholder tag" 是否改变定级？

## 分歧4：stateless 宣称真实性
- architect: P1（属性真实，缺缓存是叠加层，不破抽象）
- skeptic/enduser: stateless 在生产是假的（无缓存 + routes.rs:54 host 兜底 `localhost:3000` = 生成 enclosure URL 依赖 Host 头 = 隐式外部状态）
**裁决问题**：routes.rs:51-60 用请求 Host 头拼 enclosure 的 `/resolve` 自引用 URL。这是否是"stateless 宣称"的**反例**（输出依赖运行时请求头，非纯函数）？若是，"zero state"宣称在 enclosure 生成这一具体行为上是否破产？

## 输出格式（每分歧 ≤5 行）
- 分歧N：[坚持原判 P? 或 让步至 P?] — 一条 fact（file:line）+ 一句理由
- 全部答完，结尾不加客套。final text 即输出。
