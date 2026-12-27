# 曲库数据补录

在项目根目录运行，使用 Python 3.12 或更高版本，依赖仅限标准库。
脚本会从 `datadb/cache.db` 读取已有专辑编号，获取 TouhouDB、UtaiteDB 和 VocaDB 的专辑详情。
作曲、编曲、作词和演唱等分工单独导出，保留来源角色与人员编号。
本机命令不改表结构，不部署到服务器，也不下载音频和歌词正文。

## MusicBrainz 日本相关发行

这组命令使用服务器筛选好的快照，单独运行，不依赖三站补抓。
范围包括日本相关艺人的发行和在日本发行的唱片，也包含海外艺人的日本版。
先用 SQLite 在线备份接口将运行中的 `data/cache.db` 备份为独立的 `before.db`，不要直接复制正在写入的主文件。
下面以首批快照为例，`RUN` 指向包含备份的新工作目录，`APP` 指向服务器已有的 Rust 可执行文件。

```sh
INPUT="$HOME/music_data/japan/20261219-001001"
RUN="$HOME/music_data/imports/20261219-001001"
APP="$PWD/doujin-music-archiver"
python3.12 -B -m data_enrichment.musicbrainz.stage "$INPUT" "$RUN/entities.db"
python3.12 -B -m data_enrichment.musicbrainz.stage "$INPUT" "$RUN/releases.db" \
  --catalog "$RUN/before.db"
python3.12 -B -m data_enrichment.musicbrainz.merge "$RUN/before.db" "$RUN" \
  "$RUN/candidate.db" --sequence 191353
"$APP" --cache-db "$RUN/candidate.db" backfill --index
```

每次处理新快照要换用新目录，并核对四个原始包内的 `REPLICATION_SEQUENCE` 一致。
中间库和候选库均须使用未占用的文件名。
流式读取 JSONL 压缩包时，程序会核对清单数量和每行发行编号。
候选库沿用目录版本 4 和搜索版本 2，独立的 `mb_import` 表保存快照及序号。
同一快照和序号重复导入不会增加记录，已有其他快照时程序会拒绝全量覆盖。

- 同一发行组内，碟号、曲序和每首录音的 MBID 都一致才共用一个目录项。
  有加曲、换录音、换顺序或缺少分轨时分别保留。
- 与旧库比对时，要求专辑标题和完整分轨吻合，并用条码、品番或明确的艺人加完整日期确认。
  曲名比对统一引号字形和括号旁的空格，保留版本名称，允许曲名末尾出现分轨艺人栏里相同的合作署名。
  没有足够证据时保留独立记录，不改旧专辑、歌词或来源编号。
- `mb_release` 保留每个发行 MBID、筛选依据、内容指纹、匹配原因和最终目录键。
  合并的不同版次在这里保留各自的原始曲目编号和署名，目录搜索只索引主条目。
  新分轨的 `source_track_id` 是分轨 MBID，`song_id` 是录音 MBID。
  通过 `mb_performance`、`mb_work` 和 `mb_writer` 可查录音关联的作品和创作人员。

上线前需核对旧记录、外键、数据库完整性、搜索索引和接口。
`backfill --index` 也会从已有歌曲补缺失时长，应检查其输出。
切换时暂停使用该库的 API、调度器和歌词进程，确认线上数据仍与基准备份一致，保留旧库和相关日志文件用于回滚。
有新写入时先重新同步差异，不能用旧副本直接覆盖。

### 增量更新

[Docker 增量任务](../docker/README.md#musicbrainz-增量更新)每天北京时间 04:35 运行，停机错过的任务会在恢复后补跑。
任务按 [MetaBrainz API](https://metabrainz.org/api/) 的小时序号追赶，处理艺人、发行组、发行和作品四类 JSON 包。
旧唱片也可能被补录或更正，不能仅按发行日期增量抓取。

容器使用 `--interface default`，通过 `CATALOG_PROXY` 指定的 HTTP CONNECT 代理访问官方 HTTPS 接口。
令牌文件挂载到 `/run/secrets/metabrainz.token`。
在容器外运行时，未设置 `CATALOG_PROXY` 的默认路由直接访问接口。
在 Linux 上显式指定网卡时需要 `ip` 和 `dig`，HTTPS 和 DNS 都绑定该网卡。
下载的压缩包按序号保留在缓存中，中断后复用，不展开为完整数据文件。
小时包每次请求 192 KiB，续传时用强 ETag 或 Last-Modified 确认版本，并核对分段位置、长度和文件总大小。
网络中断时仅重试当前分段，进程重启后会重新下载未完成的包。
若服务端忽略首段范围请求并返回完整文件，仍会校验整包后再写入缓存。

#### 同步与恢复

首轮从 `mb_import.sequence + 1` 开始，之后从最后一个连续提交的 `mb_delta.sequence + 1` 续跑。
下载后核对压缩流、包内序号、实体名、数据库和 JSON 格式版本。
某个实体类型没有变化时可能没有对应的包。
程序会再次确认 404，并等待后续完整时段来确认缺少的类型。
官方最新序号可能先于 JSON 文件发布，此时只处理已就绪的部分。
中间缺失整小时会停止，不跨过缺口。

每批最多六小时，同一实体只保留该批的最后一次修订。
沿用全量筛选和去重逻辑，已发布的目录编号保持稳定。
写库时与调度器和歌词任务共用 `data/catalog-sync.lock`。
数据、复核记录、搜索待更新队列和本批断点在同一个 SQLite 事务中提交。
若搜索刷新失败，下一次启动会先通过本机曲库 API 处理待更新队列。
临时网络错误会退避重试，HTTP 401 或 403 会让本轮同步以退出码 78 结束。
检查容器日志时可区分下载进度、已提交批次和搜索索引刷新。

在曲库副本上测试时指定 `--indexer` 和可选的 `--through` 截止序号。
例如在部署目录下运行以下命令，`COPY` 指向单独的 SQLite 备份，`APP` 指向服务器的 Rust 程序。

```sh
python3.12 -B -m data_enrichment.musicbrainz.sync \
  --catalog "$COPY" --indexer "$APP" \
  --cache "$HOME/music_data/incremental/packets" \
  --token-file "$HOME/.config/doujin-music-archiver/metabrainz.token" \
  --interface default
```

#### 复核和全量对账

`mb_review` 保留有冲突的实体原文和原因，例如需要拆分的版本、可能被删除的记录或艺人地区变更。
程序不会按一个包中未出现某条记录推断其已删除。
地区变动可能影响未包含在当批的旧发行，录音和艺人间接关联也可能有延迟。
定期用完整快照对账可发现这些遗漏，目前没有启用自动全量重下。

当完整小时的 JSON 包不可用时，可用后续[官方全量快照](https://data.metabrainz.org/pub/musicbrainz/data/json-dumps/)恢复。
快照对账能恢复该时点的元数据，无法还原缺口中每次编辑的历史。
以下步骤只在明确需要对账时执行。

1. 在 `data/musicbrainz/snapshots/<快照名>/` 下保存同一次快照的 `artist.tar.xz`、`release-group.tar.xz`、`release.tar.xz` 和 `work.tar.xz`。
   从官方 `SHA256SUMS` 中取出这四行，另存为该目录中的 `SHA256SUMS`。
   核实四份包内的 `REPLICATION_SEQUENCE` 一致并晚于当前断点。
2. 在 `data/musicbrainz/reconcile.request` 写入一行，用空格分隔快照名、复制序号和上述四行清单文件的 SHA-256。
   快照名使用 `YYYYMMDD-HHMMSS`。
   重启 `musicbrainz` 容器后，增量任务等待下载器完成。
3. 下载器在快照目录执行 `sha256sum -c SHA256SUMS`，全部通过才将复制序号原子写入 `verified`。
   容器会再次核对清单和文件摘要，再逐行检查包内序号、版本和实体。

对账任务将原库备份和完整差异保存在 `data/backups/musicbrainz-<快照名>-from-<原断点>/`。
任务先在独立副本上应用差异并检查外键和数据库完整性。
正式写入沿用增量事务，校验断点和副本统计，保留原有目录编号和待复核记录。
通过后刷新搜索索引、归档请求文件，立即从快照的下一序号继续。
若校验失败，任务暂停并保留请求，检查日志和输入后重启容器。
下载可用支持断点续传的工具，未完成的快照扫描在重启后会从头开始。

#### 只读预览发行差异

先把下一次完整快照的发行记录处理为新的 `releases.db`，再只读预览差异。

```sh
python3.12 -B -m data_enrichment.musicbrainz.diff data/cache.db "$NEXT/releases.db"
```

预览仅比较发行 MBID 和入库字段的指纹，分别报告新增、变更、未变和待复核的缺失记录。
艺人、发行组和作品自身的改动需另行核对。
不要用单小时的变化包做完整快照差异比较，也不要按发行日期判断增量，旧唱片会有后补和更正。

## 服务器三站补抓

服务器使用 [Docker Compose](../docker/README.md) 分别运行 VocaDB、TouhouDB 和 UtaiteDB 补抓。
`scheduler` 启动时和每日维护结束后从 `data/cache.db` 读取专辑编号，发布至 `data/enrichment/ids/`。
各容器使用 `--provider` 选站，从 `--ids-dir` 加载编号快照，无需访问正式曲库。
每份校验通过的响应单独保存在 `data/enrichment/cache/<站点>/`，中断后复用。
补抓容器只写本站缓存，不执行导出或回写。

每次只请求一张专辑，请求开始时间至少间隔 1.2 秒。
遇到拒绝访问、持续限流或连续三次失败，首轮暂停 15 分钟。
如果连续没有进展，等待时间逐次翻倍，最多 6 小时，服务端要求更久时遵循 `Retry-After`。
一轮结束后每 6 小时重新读取编号快照，检查新增或尚未成功的专辑。
进程异常退出后由 Docker 按 `unless-stopped` 策略重启。

在服务器项目根目录检查服务和已保存的详情数。

```sh
docker-compose ps
docker-compose logs --tail=20 vocadb touhoudb utaitedb
find data/enrichment/cache/vocadb -name '*.json.gz' -type f | wc -l
```

例如，使用 `docker-compose stop vocadb` 暂停，使用 `docker-compose start vocadb` 继续。

## 本机运行

先查看各站能复用的详情和待请求数量。

```sh
python3 -B -m data_enrichment --status
```

在这台 Mac 上，下面的命令会在运行期间防止空闲睡眠，完成下载与导出后自动备份并补齐本地空字段。
请接上电源、保持终端打开，运行期间不要合盖或拔掉存放项目的磁盘。

```sh
caffeinate -i python3 -B -m data_enrichment --apply
```

每个站点最多同时请求一张专辑，三个站点并行。
默认同一站两次请求的开始时间至少间隔 1.2 秒。
如果 VocaDB 还需请求约 42,440 张，单是请求间隔就约需 14 小时 9 分钟。
网络延迟、退避等待、导出和校验都会增加耗时。
请避免同时启动两份下载任务。

## 试跑、续跑和离线处理

按 Ctrl+C 停止后，重新运行同一命令即可。
每张完整详情都在校验后独立保存，重启时重新校验缓存。
脚本也会读取曲库文件同级目录下 `metadata-*/sources/<站点>.jsonl.gz` 中的试抓详情。
本地抓取过的 240 张专辑可直接复用。

只试抓东方曲库的 5 张缺失专辑并导出，不写数据库。

```sh
python3 -B -m data_enrichment --provider touhoudb --limit 5
```

只使用现有详情生成预览，不发出网络请求。
加上 `--apply` 可以将预览中的可用数据补入本机曲库，运行时会重新匹配当前数据库。

```sh
python3 -B -m data_enrichment --offline
python3 -B -m data_enrichment --offline --apply
```

如需重新提取 Bangumi 专辑人员和分轨职务，使用曲库同级目录下的 `bangumi_archive_latest.zip`。
此选项只额外生成两份 Bangumi 文件，不会修改 Bangumi 数据。
已保留上次提取结果时，可以跳过这一步。

```sh
python3 -B -m data_enrichment --offline --bangumi
```

| 参数 | 用途 |
|---|---|
| `--provider` | 指定 `vocadb`、`touhoudb` 或 `utaitedb`，可重复指定 |
| `--delay` | 设置每站请求间隔秒数，必须为有限正数 |
| `--limit` | 每站本轮最多尝试多少张未缓存的专辑，已缓存条目仍参与导出 |
| `--db` | 指定已有的本地曲库，默认使用项目中的 `datadb/cache.db` |
| `--output` | 指定缓存和输出根目录，默认使用项目中的 `data/enrichment` |
| `--apply` | 将成功校验的结果写入曲库，仅填充 SQL NULL |

默认复用已完成的详情。
若要从头请求最新详情，可用 `--output` 指定新目录，曲库旁的试抓数据仍会复用。

## 结果与写入规则

在 `data/enrichment/cache/` 中按来源和专辑编号保存原始详情。
每次导出都创建独立的 `data/enrichment/runs/<时间戳>-<随机后缀>/`，终端会打印本轮路径。
数据文件采用 UTF-8 编码，每行一条 JSON 记录。

| 文件 | 内容 |
|---|---|
| `summary.json` | 已完成、待抓、不可用与出错的专辑统计，错误编号，以及建议和实际写入行数 |
| `voca-family-albums.jsonl.gz` | 三站专辑级职务与原始角色 |
| `voca-family-tracks.jsonl.gz` | 三站分轨级职务、歌曲 ID、来源版本和时长 |
| `changes.jsonl.gz` | 本轮建议写入的记录，是否已写入以汇总为准 |
| `cache-before.db` | 有实际待写记录并传入 `--apply` 时，写入前的完整 SQLite 备份 |
| `bangumi-albums.jsonl.gz`、`bangumi-tracks.jsonl.gz` | 选择 `--bangumi` 后生成的归档提取结果 |

- 只有专辑 ID 和标题一致时，才填 `album_artist` 和唯一明确的 `circle`。
  厂牌不自动作为社团。
- 只用相同站点的 `song_id` 给分轨补 `artist` 和正数 `duration_seconds`。
  不按同名曲、原曲 ID 或整张专辑的总时长推断。
  同一首歌出现在多张专辑时，采用最新歌曲版本。
  最新版本的内容有冲突时跳过，并在 `conflicting_song_ids` 计数。
- 署名中的 `producer` 不自动视为作曲。
  详细职务保留在导出文件中，现有 Android 客户端仍使用综合署名。
- 写入前用 SQLite 备份接口保存并检查原库。
  写入事务中会再次检查曲目身份和目标空值。
  如果这些条件已变化或完整性检查失败，整批写入回滚。

## 异常处理

- 网络错误和临时服务错误最多尝试 3 次，遇到限流遵循服务端给出的等待时间。
  访问被拒绝、持续限流、要求等待超过 5 分钟或连续出现 3 个错误时暂停该站。
  其他站点继续处理。
- 下架、重定向及返回不同专辑编号的记录列在 `unavailable` 中，下轮移到队尾。
  这些记录没有写入成功缓存。
- 有请求或解析错误时，已验证的部分仍会导出。
  如果同时传入 `--apply`，已验证的部分也会写库。
  检查 `summary.json` 的 `errors` 和 `remaining` 后重跑相同命令即可。
- 退出码 0 表示本轮正常结束，1 表示存在错误，2 表示命令参数无效，130 表示用户中断。
  限量和离线运行允许仍有待抓专辑。

## 离线测试

```sh
python3 -B -m unittest discover -s data_enrichment/tests -t .
```
