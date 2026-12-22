# doujin-music-archiver

同人音乐（M3 / Comiket / 例大祭）与动画角色歌抓轨归档与原曲溯源单文件 CLI。

Android 客户端已独立维护，源码和构建说明见 [doujin-music-android](https://github.com/doujin-music/doujin-music-android)。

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

VocaDB 全量同步会在抓取专辑前同步独立原曲（`Original`）。
启用 `--incremental` 后，还会抓取新增原曲、处理原曲修订并回填关联分轨。
线上原曲同步不包含重制版（`Remaster`）。

### 结构化曲库与离线补录

首次打开已有曲库时，Rust 后端会自动扩展专辑和分轨表，建立艺术家、专辑署名、曲目署名和歌词表。
业务迁移记录在 `catalog_schema_migrations` 中，`PRAGMA user_version` 仍由搜索索引管理。
歌词通过单独的导入和同步命令写入，曲库查询仅访问本地数据。

建议先通过 SQLite 的 `.backup` 创建独立副本，以下示例使用一个新的目标文件。
已有补录进度时直接重复运行 `backfill`，不要重新复制原库。

```bash
mkdir -p data/structured
test ! -e data/structured/cache.db && \
  sqlite3 -readonly datadb/cache.db ".backup 'data/structured/cache.db'"

./target/release/doujin-music-archiver --cache-db data/structured/cache.db \
  backfill --bangumi-archive datadb/bangumi_archive_latest.zip \
  --http-cache --details-dir data/enrichment/cache --index
```

`backfill` 只访问本地文件，所有选项均可单独使用。
不传参数时，仅从同站、同歌曲 ID 的 `catalog_songs` 补齐缺失的分轨秒数。
要让 API 读取副本，运行 `serve` 时也指定 `--cache-db data/structured/cache.db`。

| 选项 | 用途 |
|---|---|
| `--bangumi-archive` | 使用 `unzip` 读取 subject、person、subject-persons 和 episode 四份 JSON Lines，按专辑分批写入 |
| `--http-cache` | 重放 SQLite 中三站成功的专辑、歌曲和艺术家 JSON 响应，含已过期的缓存 |
| `--details-dir` | 读取三站详情缓存，目录结构为 `<站点>/<编号末两位>/<编号>.json.gz` |
| `--index` | 完成待处理的搜索索引更新，省略时在首次筛选时处理 |

三站详情可由 `python3 -B -m data_enrichment` 获取，下载与离线回写分开进行。
补录进度保存在 `catalog_backfill_progress`，与常规同步游标和水位记录独立。
归档按压缩包和曲库内容识别，重启后仍要扫描归档才能定位后续记录。
三站缓存按文件内容及本地曲目身份识别，未下载的文件和标题不符的专辑会单独计数。

- 同一站点的同一歌曲 ID 可关联多张专辑，分轨署名无需对应的独立原曲记录。
  离线补录保留已有综合署名和正数时长，来源总时长单独存放。
- Bangumi 专辑署名只在明确标注曲号时下放到分轨，多碟中未指明碟号的关系会跳过。
  分轨介绍中可识别的署名单独提取，人员关系优先。
- 旧社团值与明确的厂牌、发行商或录音方一致时，改用来源标明的社团，未标明则留空。
  不批量清除历史别名或手动钉选。
- 缺失或为 `null` 的署名字段保留旧记录，完整的空列表会清除对应署名。
  同一人员的多个职务分别保存，原曲作者和制作人不会自动获得作曲署名。

### 署名查询

`GET /api/catalog` 和 `GET /api/catalog/tracks` 分别返回专辑和分轨的 `credits` 数组。
每条记录包含 `name`、`artist_id`、`role`、`raw_role`、`sort_order` 和 `source`。
未提供人员编号时 `artist_id` 为 `null`，编号只在同一站点内有效。
旧客户端仍可读取 `album_artist`、`artist`、`duration_seconds` 和原曲信息。

```http
GET /api/catalog?artist=nomico&role=vocalist
GET /api/catalog?artist=Haruka&role=lyricist
GET /api/catalog?artist=ZUN&role=composer
GET /api/catalog/tracks?provider=touhoudb&album_id=150
```

指定 `role` 时，职务精确匹配，`artist` 在同一条署名中按名称部分匹配。
也可以只传 `role`，或叠加 `q`、`circle` 和 `provider`。
关键词可匹配中英文标题和结构化署名。

### 按发行日期排序

Android 的曲库、收藏和作者主页，以及 Web 控制台的全量曲库，均可选择「最新发行」或「最早发行」。
切换排序会保留筛选条件并从第一页开始。

```http
GET /api/catalog?q=Bad%20Apple&sort=release_desc&limit=24&offset=0
GET /api/catalog/artist?provider=touhoudb&artist_id=164&role=vocalist&sort=release_asc
```

- `release_desc` 从新到旧，`release_asc` 从旧到新，支持与关键词、来源和署名筛选组合。
- 不传 `sort` 时，曲库按更新时间浏览，搜索优先按相关性排列，作者页默认最新发行。
- 排序使用来源提供的发行日期，包含预告的作品。
  同一年内，只有年份的记录升序时在有月份的记录前，降序时在其后，年月同理。
  缺失、非标准格式或日历无效的日期在两个方向均排末尾。
- 后端先对全部匹配作品排序，再按 `limit` 和 `offset` 分页。
  同日作品依次按更新时间降序、专辑编号降序和来源升序排列。
  本地收藏同日保留收藏列表原顺序。

业务迁移第 3 版为 `catalog_albums` 增加虚拟列 `release_key` 和日期索引，保留原始 `release_date`。
升级前备份曲库，并一起更新使用同一曲库的 API 和同步程序。
旧版程序无法打开高于自身版本的业务库。

### 实体唱片与购买渠道

Android 专辑详情的「实体唱片」按发行版本显示商品页，另外提供 BOOTH、骏河屋和 CDJapan 的站内搜索。
曲库查询只读本地 SQLite，打开商品页时才跳转到商店。

```http
GET /api/catalog/releases?provider=bangumi&album_id=486692
```

业务迁移第 4 版新增 `catalog_releases` 和 `catalog_purchase_links`，保留搜索索引版本和原同步进度。
`releases` 按来源、专辑和版次区分，同一盘号可以对应多个版本。
版次不明时使用 `unspecified`。
条码按字符串保存并校验校验位。
商品链接中的 `candidate` 表示来源提供的线索，`verified` 表示已核对商品身份和实体介质。
核验时间 `last_checked_at` 使用 Unix 秒，未核验时为空。
价格、库存与新旧状态以商店为准。
`search_links` 仅包含搜索入口，优先使用单一盘号，否则使用标题。
已收录但缺少发行资料时 `releases` 为空数组，未知专辑返回 404，缺少参数返回 400。

```bash
bin=./target/release/doujin-music-archiver
db=data/structured/cache.db
"$bin" --cache-db "$db" sync-releases \
  --bangumi-archive datadb/bangumi_archive_latest.zip
"$bin" --cache-db "$db" sync-releases --provider touhoudb \
  --pages 5 --cache-dir data/physical/responses
"$bin" --cache-db "$db" sync-releases --provider vocadb --album-id 47
"$bin" --cache-db "$db" match-release --provider touhoudb --album-id 32470 \
  --url https://www.diverse.direct/alstroemeria-records/arcd0091/
```

TouhouDB、VocaDB 和 UtaiteDB 均支持独立分页补录，每页最多 100 条，单次 1 至 100 页。
空标题及已合并条目跳过并计数，下载或解析失败的页面保留原断点。
指定 `--album-id` 只查单张专辑。
`--cache-dir` 复用已有的压缩快照，追加 `--offline` 可在同一进度的副本上离线重放。
需要重新联网核实时省略缓存目录。

`match-release` 仅对支持的商品地址发起请求，不跟随重定向。
也可以用 `--url` 指定社团专辑官网，同时传入 `--html` 指向已保存的页面。
官网仅提取可识别的商品直链作为候选。
商品核验要求标题和实体介质证据，另需盘号匹配，或社团和发售日期同时匹配。
版次、明确标注的盘号或发售日期冲突时拒绝写入。
分类页、明确的数字下载链接和搜索页不会成为已核验商品。

### 作者主页与歌词

```http
GET /api/catalog/artist?provider=touhoudb&artist_id=164&role=vocalist&limit=24&offset=0
GET /api/catalog/lyrics?provider=touhoudb&album_id=150&disc_number=1&track_number=1
```

作者主页返回 `artist`、全量职务统计 `roles` 和当前筛选的专辑页 `total/limit/offset/items`。
同站同编号的专辑与分轨署名按专辑去重，作品按发行日期倒序排列。
不传 `role` 时展示全部作品，每页 1 至 200 张，作者不存在时返回 404。
没有编号的署名可以按名字搜索，不能据此合并档案。

分轨接口只增加 `has_lyrics` 标记，点开歌词才读取正文。
歌词接口按专辑、碟号和曲序返回数组，每一版包含 `language`、`kind`、`source`、`body` 和 `lines`。
纯文本的 `lines` 为空，时间轴按毫秒升序返回 `time_ms` 和 `text`。
无歌词时返回空数组。

```bash
./target/release/doujin-music-archiver --cache-db data/structured/cache.db \
  sync-lyrics --provider touhoudb --song-id 1041
./target/release/doujin-music-archiver --cache-db data/structured/cache.db \
  sync-lyrics --provider vocadb --limit 20
./target/release/doujin-music-archiver --cache-db data/structured/cache.db \
  import-lyrics --input lyrics.jsonl
```

同步支持 `touhoudb`、`vocadb` 和 `utaitedb`，按同站歌曲编号查找分轨，不依赖独立原曲记录。
使用 [VocaDB 公开 API](https://wiki.vocadb.net/docs/public-api) 的 `fields=Lyrics`，仅保存来源提供的版本。
罗马字用带 `Latn` 的语言标记与原文区分。
默认每批 20 首，最多 100 首，优先检查关联专辑多且尚未检查的歌曲。
完成记录保存在 `catalog_lyric_sync`，30 天后可复查，指定 `--song-id` 可提前刷新。
空列表和 404 保留既有歌词，限流、超时及解析失败会中止本批，重跑可继续。

离线导入使用 UTF-8 JSONL，每行一版，单行最多 1 MiB。
以下为格式示例，编号需替换为曲库内实际记录。

```jsonl
{"provider":"vocadb","song_id":"123","language":"ja","kind":"original","source":"booklet","body":"夜明け"}
{"provider":"vocadb","song_id":"123","language":"zh-Hans","kind":"translation","source":"translator","body":"黎明"}
{"provider":"vocadb","album_id":"456","disc_number":1,"track_number":2,"song_id":"123","language":"ja","kind":"timeline","source":"LRC","body":"[00:02.50]夜明け"}
```

按分轨导入时可省略 `song_id`，若提供则必须与分轨一致。
不同发行版可能有不同前奏，时间轴建议绑定到具体分轨。
支持 LRC 多时间标签、空白提示行和毫秒偏移，正偏移提前显示。
同一分轨、语言、类型和来源重复导入会更新正文，任一行错误或目标缺失则整份文件回滚。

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
未指定职务时，曲库的歌手筛选会匹配专辑和分轨的综合署名及各项职务，可能包含制作人，不包括原曲作者字段。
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

Bangumi 归档测试使用 `zip` 和 `unzip` 构造并读取本地样本。
HTTP 测试会绑定本机回环端口。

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

## 许可证

本项目使用 [MIT 许可证](LICENSE)。
