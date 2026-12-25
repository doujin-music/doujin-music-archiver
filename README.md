# doujin-music-archiver

同人音乐（M3 / Comiket / 例大祭）与动画角色歌的非破坏式抓轨归档、原曲溯源与本地曲库工具。
提供单文件 Rust CLI 与 React Web 控制台，配套 Android 客户端见 [doujin-music-android](https://github.com/doujin-music/doujin-music-android)。

## 核心特性

- **乱码恢复与两阶段无损归档**：自动识别并还原 `Shift_JIS`、`EUC-JP`、`GB18030`、`UTF-8-BOM` 与 `UTF-16` 编码的 CUE 及日文文件名乱码。
  先由 `plan` 生成可审阅的 `plan.json`（含源文件 SHA-256 指纹），确认后再由 `apply` 调用 `ffmpeg` 完成无损切分、封面内嵌与断点续跑，绝不改动原始抓轨目录。
- **多源公开元数据与原曲溯源**：直连 `TouhouDB`、`VocaDB`、`UtaiteDB`、`VGMdb`、`Bangumi API v0` 与 `MusicBrainz` 获取标准元数据（缺失字段严格留空）。
  本地统一社团罗马音与异体字别名，并将原曲信息写入 `ORIGINAL_TITLE`、`ORIGINAL_ARTIST`、`ORIGINAL_WORK` 与 `ORIGINAL_URL` 标签。
- **本地结构化曲库与全文检索**：基于 SQLite 与 FTS5 存储专辑、分轨、职务署名、多版本歌词及实体唱片版次信息。
  支持大小写、全半角、平片假名与盘号连字符归一检索，支持按发行日期排序，并可按需查询 Apple Music 日本区与 Deezer 流媒体链接。
- **Web 控制台与只读发布**：内置 HTTP 服务托管本地管理控制台，也支持构建纯静态只读前端（如部署至 GitHub Pages）或通过只读网关对接移动端。

## 环境要求

- Rust 1.80+（编译后端二进制）
- `ffmpeg`（运行 `apply` 执行无损切分、转码与封面内嵌时必需）
- Node.js 与 npm（可选，构建 `ui/` Web 控制台时使用）
- Python 3.12+（可选，运行 `data_enrichment` 离线补录或容器调度脚本时使用）

## 快速上手

### 1. 编译与环境自检

```bash
cargo build --release
./target/release/doujin-music-archiver doctor
```

### 2. 两阶段抓轨归档

```bash
# 生成非破坏式整理计划（Dry-Run JSON，不改动源目录）
./target/release/doujin-music-archiver plan \
  --source /path/to/raw-rips \
  --target /path/to/music-library \
  --out plan.json

# 审阅无误后执行无损切分与标签写入（支持中断续跑）
./target/release/doujin-music-archiver apply --plan plan.json
```

### 3. 启动 Web 控制台与曲库 API

```bash
npm --prefix ui ci
npm --prefix ui run build

./target/release/doujin-music-archiver serve \
  --bind 127.0.0.1:8787 \
  --source /path/to/raw-rips \
  --target /path/to/music-library \
  --plan plan.json
```

启动后在浏览器访问 `http://127.0.0.1:8787`。
如需构建连接远程只读网关的 GitHub Pages 静态站点，可指定 `VITE_CATALOG_API_BASE`（填写不含 `/api` 的 HTTPS 根地址）：

```bash
VITE_CATALOG_API_BASE=https://music.example.com npm --prefix ui run build -- \
  --base=/doujin-music-archiver/ --outDir ../dist/pages
```

## 常用命令与曲库维护

全局参数 `--cache-db <PATH>` 用于指定本地 SQLite 数据库路径（默认 `data/cache.db`）。

| 子命令 | 说明 |
| --- | --- |
| `plan` | 扫描抓轨目录，输出非破坏式 `plan.json` 归档计划 |
| `apply` | 按归档计划调用 `ffmpeg` 执行切分、写标签与封面内嵌 |
| `serve` | 启动本地 HTTP API 与 Web 控制台服务 |
| `doctor` | 检查外部 `ffmpeg` 与本地 SQLite 缓存库可用性 |
| `cache` | 查看缓存统计（`stats`）、维护社团别名（`add-alias` / `lookup-circle`）或清理过期缓存（`clear-expired`） |
| `sync` | 全量或增量（`--incremental`）同步 `touhoudb`、`utaitedb`、`bangumi`、`vocadb` 曲库元数据 |
| `import-vocadb` | 离线导入 VocaDB 快照包（`.jsonl` / `.jsonl.gz`）并回填原曲链 |
| `backfill` | 从 Bangumi 归档包、HTTP 缓存或详情目录离线补录结构化署名、时长并刷新搜索索引（`--index`） |
| `sync-releases` / `match-release` | 同步实体唱片版次、条码与候选商品链接，或对指定商店商品页进行核验 |
| `sync-lyrics` / `import-lyrics` | 按歌曲拉取三站公开歌词，或从 UTF-8 JSONL 离线导入多语种与 LRC 时间轴歌词 |

### 作者主页与歌词

服务端为 Web 与 Android 客户端提供作者主页与多版本歌词查询，支持原文、罗马字、译文及 LRC 时间轴。
常用同步与离线导入示例：

```bash
# 按站点批量拉取或指定单曲刷新歌词
./target/release/doujin-music-archiver --cache-db data/cache.db \
  sync-lyrics --provider vocadb --limit 20
./target/release/doujin-music-archiver --cache-db data/cache.db \
  sync-lyrics --provider touhoudb --song-id 1041

# 从 UTF-8 JSONL 离线导入原文、译文或分轨 LRC 时间轴
./target/release/doujin-music-archiver --cache-db data/cache.db \
  import-lyrics --input lyrics.jsonl
```

## 只读接口与环境变量

对外暴露给只读前端或 Android 客户端时，反向代理仅需放行以下只读 `GET` 接口，归档与管理接口应仅限本机或内网访问：

- `GET /api/catalog`：分页浏览、检索与按发行日期排序（`sort=release_desc` / `release_asc`）专辑
- `GET /api/catalog/tracks`：获取专辑分轨、职务署名与原曲信息
- `GET /api/catalog/releases`：获取实体唱片版次、条码与购碟链接
- `GET /api/catalog/artist`：获取创作者主页、职务统计与参与作品
- `GET /api/catalog/lyrics`：按专辑、碟号与曲序读取多版本歌词

可选环境变量：

- `BGM_ACCESS_TOKEN`：Bangumi API v0 个人访问令牌（未设置时以公开匿名权限访问）。
- `DMA_UI_DIR`：自定义前端构建产物目录（默认读取 `ui/dist`）。

服务器 Docker Compose 部署、只读网关与常驻定时任务见 [docker/README.md](docker/README.md)。
三站专辑详情离线补抓与 MusicBrainz 日本相关发行导入见 [data_enrichment/README.md](data_enrichment/README.md)。

## 开发与测试

```bash
# Rust 格式、静态检查与测试
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test

# 前端类型检查、构建与单测
npm --prefix ui ci
npm --prefix ui run build
node --test ui/test/*.test.mjs
```

## 许可证

本项目基于 [MIT 许可证](LICENSE) 开源。
