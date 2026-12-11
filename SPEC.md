# doujin-music-archiver：同人音乐 / 角色歌整理归档与原曲溯源器

- **来源看板**：[GitHub Project #6 新点子](https://github.com/users/SiIverAsh/projects/6)
- **优先级**：P2 · 中期孵化
- **形态**：新 Repo
- **方向**：二次元工具与自托管
- **预估工作量**：🔨 周末级 (1-2天)
- **技术栈**：Rust / Go 单文件 CLI
- **关联仓库**：`SiIverAsh/doujin-music-archiver`

[📦 关联仓库: SiIverAsh/doujin-music-archiver](https://github.com/SiIverAsh/doujin-music-archiver)

### 定位与痛点
M3 / Comiket 同人音乐碟与动画角色歌抓轨后普遍存在 Shift-JIS 文件名乱码、CUE 分轨编码错误、同人社团罗马音/异体字分裂，以及缺少东方/术曲/游戏原曲溯源标签的问题。

### 核心方案
不依赖 `thcdb`，直接对接公开标准元数据链（`VocaDB / TouhouDB / UtaiteDB` REST API + `MusicBrainz / AcoustID` + `VGMdb` + `Bangumi API v0`），自建本地 SQLite 缓存：先输出非破坏式整理计划（Dry-Run JSON），确认后将乱码转码、CUE 无损切分、封面与原曲关联标签写入新目标目录（绝不覆盖原始抓轨包）。

## 验收标准 (Acceptance Criteria)
- [ ] 核心链路最小可用原型（MVP）实现并通过本地自测
- [ ] 关键逻辑具备自动化单元测试（`node --test` / 对应语言测试框架）
- [ ] 无硬编码凭据或敏感信息泄露
