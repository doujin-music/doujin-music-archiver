# doujin-music-archiver

同人音乐（M3 / Comiket / 例大祭）与动画角色歌抓轨归档与原曲溯源单文件 CLI。

## 核心能力

- **编码检测与乱码逆向恢复**：自动识别 `Shift_JIS` / `EUC-JP` / `GB18030` / `UTF-8-BOM` / `UTF-16` CUE 与文本，支持中文 Windows (`GBK`) 或西欧环境解压导致的日文文件名乱码逆向还原。
- **公开标准元数据直连（零 `thcdb` 依赖）**：内置 `TouhouDB` / `VocaDB` / `UtaiteDB`、`VGMdb`、`Bangumi API v0`、`MusicBrainz` 四类客户端，多源置信度打分与缺失字段互补填充（未知字段严格留空，绝不伪造）。
- **社团别名归一与原曲溯源**：本地 SQLite 缓存 API 响应与社团罗马音 / 假名 / 异体字映射表（如 `Alstroemeria Records` ↔ `アルストロメリアレコーズ`），并将东方 / 术曲 / 游戏原曲信息写入 `ORIGINAL_TITLE`、`ORIGINAL_ARTIST`、`ORIGINAL_WORK`、`ORIGINAL_URL` 标签。
- **非破坏式两阶段执行**：
  1. `plan`：校验源目录只读与路径隔离，输出可审阅的 Dry-Run `plan.json`（含源文件 SHA-256 指纹）；
  2. `apply`：调用外部 `ffmpeg` 完成采样级无损 CUE 切分、封面内嵌（`attached_pic`）与 UTF-8 CUE 重写；支持增量断点续跑（`checkpoints`），已归档曲目自动归入 `duplicates` 跳过，绝不覆盖原始抓轨包。

## 环境要求

- Rust 1.80+（编译期）
- Node.js 和 npm（仅构建 Web 控制台时需要）
- `ffmpeg`（运行 `apply` 执行无损切分、转码与封面内嵌时必需）

## 快速上手

```bash
# 1. 编译单文件二进制
cargo build --release

# 2. 环境自检（验证外部 ffmpeg 与本地 SQLite 缓存库）
./target/release/doujin-music-archiver doctor

# 3. 生成非破坏式整理计划（Dry-Run JSON，不改动源目录任何文件）
./target/release/doujin-music-archiver plan \
  --source /path/to/raw-rips \
  --target /path/to/music-library \
  --out plan.json

# 4. 审阅确认后执行无损切分、标签与原曲写入（支持中断后续跑）
./target/release/doujin-music-archiver apply --plan plan.json

# 5. 首次使用或更新 Web 控制台后，在项目根目录构建前端
npm --prefix ui ci
npm --prefix ui run build

# 启动服务，在浏览器打开 http://127.0.0.1:8787
./target/release/doujin-music-archiver serve \
  --bind 127.0.0.1:8787 \
  --source /path/to/raw-rips \
  --target /path/to/music-library \
  --plan plan.json

# 6. 全量曲库初始化同步与后续水位线动态增量更新（AdditionDate 早停 + activityEntries 修订流）
./target/release/doujin-music-archiver sync \
  --providers touhoudb,utaitedb,bangumi,vocadb \
  --page-delay-ms 250 \
  --incremental

# 7. 离线导入 VocaDB 快照包（`.jsonl` / `.jsonl.gz`）并自动回填跨表原曲链
./target/release/doujin-music-archiver import-vocadb \
  --input vocadb_full_bundle.jsonl.gz

# 7. 管理社团标准名与异体字别名（手动钉选优先级高于自动抓取）
./target/release/doujin-music-archiver cache add-alias \
  --canonical "Alstroemeria Records" \
  --aliases "アルストロメリアレコーズ,アルストロメリア・レコーズ"
./target/release/doujin-music-archiver cache stats
```

`serve` 默认托管 `ui/dist` 中的 React 构建产物。
找不到前端时，首页返回 HTTP 503 并提示构建步骤，`/api/*` 仍可使用。

### 可选环境变量

- `DMA_UI_DIR`：指定前端构建目录，目录下应包含 `index.html`。
- `BGM_ACCESS_TOKEN`：Bangumi API v0 个人令牌（未设置时以公开匿名权限访问）。

### 本地搜索

抓轨归档和全量曲库都能按专辑、曲目、署名、社团、盘号、展会、原曲名、原作者和原作名搜索。
用空格组合关键词，例如 `凋叶棕 めらみぽっぷ` 或 `Bad Apple!! nomico`。
每个词都要命中，专辑信息可以和分轨信息组合，但不会用两首不同的分轨凑齐条件。
数字后缀和前面的词一起匹配，例如 `Concert 1`。

搜索会统一大小写、全半角、平假名与片假名，并识别部分异体字。
盘号可省略空格和连字符，例如 `RDWL0034` 可以找到 `RDWL-0034`。
全量曲库会查已登记的社团别名，自动导入的别名与实际社团名冲突时优先保留实际名称。
手动钉选始终保留为额外候选。

抓轨归档和全量曲库都支持按社团、歌手分别输入部分名称，也可叠加关键词等条件。
歌手筛选会匹配分轨和专辑艺术家的署名，可能包含制作人，不包括原曲作者字段。
点击详情中的社团或艺术家名称，可直接在全量曲库中筛选。

全量曲库按专辑返回结果，优先显示盘号、专辑名和曲名的精确匹配，再显示前缀和包含匹配。
如果命中分轨，封面和表格会显示匹配曲目，打开详情可定位到该轨。
不输入关键词时保留原有的浏览顺序。

首次使用关键词或署名筛选时，程序会在当前 SQLite 缓存中分批建立搜索表和 FTS5 倒排索引。
曲库较大时首次搜索需要等待，后续只更新发生变化的专辑。
长度不足三个字符的查询可以直接扫描预聚合文本，例如 `東方`。
该索引只用于曲库检索，不影响自动归档匹配。

### 流媒体查询

在专辑或分轨详情点击「查找流媒体」，服务端才会用作品名和署名查询 Apple Music 日本区和 Deezer。
只发送搜索文字，不上传文件、路径或音频。
分轨链接要求平台标记为可播放，专辑链接只表示找到了专辑页。
实际可听范围取决于版本、地区和订阅。
离线模式下仅显示 Spotify、YouTube Music 和网易云音乐的手动搜索入口，点击会打开外部网站。

## 开发与测试

```bash
# Rust 后端检查与自动化测试
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test

# TypeScript 类型检查和前端构建
npm --prefix ui ci
npm --prefix ui run build
node --test ui/test/*.test.mjs
```
