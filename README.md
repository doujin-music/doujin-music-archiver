# doujin-music-archiver

同人音乐（M3 / Comiket / 例大祭）与动画角色歌的非破坏式抓轨归档、原曲溯源与本地曲库工具。
提供单文件 Rust CLI 与 React Web 控制台，配套 Android 客户端见 [doujin-music-android](https://github.com/doujin-music/doujin-music-android)。

## 核心特性

- **乱码恢复与两阶段无损归档**：自动识别并还原 `Shift_JIS`、`EUC-JP`、`GB18030`、`UTF-8-BOM` 与 `UTF-16` 编码的 CUE 及日文文件名乱码。
  先由 `plan` 生成可审阅的 `plan.json`（含源文件 SHA-256 指纹），确认后再由 `apply` 调用 `ffmpeg` 完成无损切分、封面内嵌与断点续跑，绝不改动原始抓轨目录。
- **多源公开元数据与原曲溯源**：直连 `TouhouDB`、`VocaDB`、`UtaiteDB`、`VGMdb`、`Bangumi API v0` 与 `MusicBrainz` 获取标准元数据（缺失字段严格留空）。
  本地统一社团罗马音与异体字别名，并将原曲信息写入 `ORIGINAL_TITLE`、`ORIGINAL_ARTIST`、`ORIGINAL_WORK` 与 `ORIGINAL_URL` 标签。
- **本地结构化曲库与全文检索**：基于 SQLite 与 FTS5 存储专辑、分轨、职务署名、多版本歌词及实体唱片版次信息。
  支持大小写、全半角、平片假名、中日异体字与盘号连字符归一检索，也支持按发行日期排序。
  常规搜索无结果时，自动对专辑、曲目、歌手和社团进行模糊匹配。
  点击社团名或歌手署名旁的时间线图标，可按发行顺序浏览专辑，关闭详情会回到原来的位置。
  可按需查询 Apple Music 日本区与 Deezer 流媒体链接。
  在专辑详情中展开「相关专辑」，可查看最多 10 张具有共同署名的作品及匹配职务。
  已导入日本相关发行快照的曲库可在网页按 MusicBrainz 筛选，后续由独立容器按小时序号补齐变更。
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
MusicBrainz 的快照导入和增量更新使用[专用补录脚本](data_enrichment/README.md#musicbrainz-日本相关发行)，部署步骤见 [Docker 说明](docker/README.md#musicbrainz-增量更新)。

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
可选的[简介采集服务](docker/README.md#常驻作者与社团简介采集)按站点和作者编号补充署名者、社团的公开简介，支持断点续抓。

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
- `GET /api/catalog/related?provider=touhoudb&album_id=2692` 获取相关专辑及共同署名
- `GET /api/catalog/lyrics`：按专辑、碟号与曲序读取多版本歌词

搜索「亚咲花」「亞咲花」或「亜咲花」都能找到日文署名「亜咲花」，结果保留原文。
常规检索没有结果时，每个符合条件的词允许错一个字、多一个字、少一个字或相邻两个字颠倒。
含汉字或假名的词至少需要 3 个字，其他词至少需要 4 个字母，最多 48 个字符。
带数字或特殊符号的词和盘号不做纠错。
模糊结果的 `search_match.approximate` 为 `true`，网页标注「近似匹配」。
多词检索仍要求曲目相关条件在同一分轨命中，数据源和职务筛选保持精确。

前后端共用[检索字表](shared/han-variants.txt)，取自 [OpenCC](https://github.com/BYVoid/OpenCC) 的简繁和日文新字体数据，另补入常见姓名异体字。
详见[来源、修改说明和许可](ui/public/licenses/OpenCC.txt)。
字形转换只用于检索，保留已有索引和自动归档规则。

时间线按数据源与职务分别展示社团、演唱和艺术家署名。
在专辑或分轨中，点击姓名可查看已有资料或按署名检索，点击旁边的时间线图标可查看对应职务的发行记录。
有艺人编号时按编号归集合作作品，缺少编号时按同源同职务的署名匹配，可能包含同名者。
仅有艺术家署名的作品不标为演唱。

相关专辑在同一数据源内按艺术家编号和相同职务匹配专辑与分轨署名。
每个编号只计权重最高的一项，优先考虑作曲、编曲、作词、演唱、制作和混音改编，同分时优先选择发行时间相近的作品。
缺少可匹配署名时返回空列表。

可选环境变量：

- `BGM_ACCESS_TOKEN`：Bangumi API v0 个人访问令牌（未设置时以公开匿名权限访问）。
- `DMA_UI_DIR`：自定义前端构建产物目录（默认读取 `ui/dist`）。

## 项目结构

| 功能 | 目录与入口 |
| --- | --- |
| 命令行与公共接口 | [src/main.rs](src/main.rs) 解析命令，[src/lib.rs](src/lib.rs) 导出 Rust 模块 |
| 抓轨归档 | [src/archive/](src/archive/) 包含扫描、编码恢复、CUE 解析、元数据匹配、计划和执行 |
| 曲库与检索 | [src/cache/](src/cache/) 包含 SQLite 迁移、全文索引、艺人和相关专辑查询 |
| 数据获取 | [src/providers/](src/providers/) 对接上游站点，[src/sync.rs](src/sync.rs) 负责全量同步，[src/sync/](src/sync/) 包含增量更新和 VocaDB 导入 |
| 歌词与实体发行 | [src/lyrics/](src/lyrics/) 处理歌词同步和 LRC，[src/releases/](src/releases/) 处理版次与商店匹配 |
| HTTP 服务 | [src/server.rs](src/server.rs) 分发请求，[src/server/](src/server/) 处理曲库详情和流媒体查询 |
| 网页入口 | [ui/src/App.tsx](ui/src/App.tsx) 切换页面，[ui/src/api.ts](ui/src/api.ts) 请求后端数据 |
| 页面与控件 | [views/](ui/src/views/) 包含曲库、归档、别名和设置页面，[components/](ui/src/components/) 提供通用控件 |
| 详情与动画 | [details/](ui/src/details/) 包含专辑详情、艺人资料、社团和歌手时间线、相关专辑和封面动画 |
| 离线补录 | [data_enrichment/](data_enrichment/README.md) 包含三站专辑补抓、Bangumi 归档处理和 MusicBrainz 导入 |
| 容器部署 | [docker-compose.yml](docker-compose.yml) 定义服务，[docker/](docker/README.md) 包含调度器、歌词任务和部署说明 |
| 测试 | [Rust 集成测试](tests/)、[网页测试](ui/test/)、[补录测试](data_enrichment/tests/)、[容器任务测试](docker/tests/) |

### 本地数据与构建产物

- Rust CLI 默认使用 `data/cache.db`，Compose 也将这份库挂载到容器。
  歌词任务将原始记录和断点保存在 `data/lyrics/progress.db`。
- Python 补录工具默认从 `datadb/cache.db` 读取专辑编号，将缓存和导出结果写入 `data/enrichment/`。
  `datadb/` 还可能包含上游归档和历史备份。
- `data/structured/cache.db` 和 `data/physical/cache.db` 是可选的本地验证副本，使用时通过 `--cache-db` 显式指定。
- `target/` 存放 Rust 构建产物，`ui/dist/` 存放默认网页构建，`dist/pages/` 存放上述 Pages 命令的输出。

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

# 补录和容器任务的离线测试
python3 -B -m unittest discover -s data_enrichment/tests -t .
python3 -B -m unittest discover -s docker -p 'test_*.py'
```

## 许可证

本项目基于 [MIT 许可证](LICENSE) 开源。
