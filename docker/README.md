# 服务器容器运行说明

服务器在项目根目录使用 `docker-compose.yml`。
当前部署使用独立的 `docker-compose` 命令，所有容器均以 UID 和 GID 1000 运行，根文件系统只读，关闭额外的 Linux capabilities。
Docker 按 `unless-stopped` 重启容器。
宿主机需先挂载项目磁盘，再启动这些容器。

## 容器与数据

| 容器 | 职责 | 数据访问 |
|---|---|---|
| `api` | 运行现有 Rust 后端 | 挂载 `data/`，仅在宿主机回环地址发布完整 API |
| `android-http` | Android 默认 HTTP 入口 | 无曲库和密钥挂载，只允许读取专辑、分轨、作者、歌词和实体发行资料 |
| `android-https` | 保留原 HTTPS 来源 IP 限制 | 只读挂载现有网关证书和对应私钥，不挂载 CA 私钥 |
| `scheduler` | 北京时间中午同步四站并维护，空闲时连续补录实体发行资料 | 挂载 `data/`，只读使用 `datadb/bangumi_archive_latest.zip` |
| `musicbrainz` | 可选，每天北京时间 04:35 从已提交的序号继续同步 | 挂载曲库、增量包缓存和独立的只读令牌目录 |
| `lyrics-worker` | 常驻同步三站歌曲页和歌词 | 歌词归档与断点在 `data/lyrics/progress.db`，已关联的分轨写入 `data/cache.db` |
| `bio-worker` | 可选，按署名次数优先补全作者与社团简介 | 只读曲库，简介和进度保存在 `data/biographies/progress.db` |
| `vocadb`、`touhoudb`、`utaitedb` | 各自校验缓存、续抓缺失专辑、完成后每 6 小时复查 | 只读挂载编号快照，仅可写入各自的 `data/enrichment/cache/<站点>/` |

服务器的 HTTP 入口经外部端口转发。
部署时桥接端口在本机可用，公网请求失败，因此只让 `android-http` 使用宿主机网络，监听指定的局域网 IP 和原端口 8787。
该入口保持 HTTP，转发的搜索内容未经 TLS 加密。
HTTPS 入口用桥接网络发布到指定局域网地址的 18787 端口。
两个入口的只读白名单仅包含 `GET /api/catalog`、`GET /api/catalog/tracks`、`GET /api/catalog/artist`、`GET /api/catalog/lyrics` 和 `GET /api/catalog/releases`。
发布相关专辑功能时，先更新 API 二进制并在只读网关单独放行 `GET /api/catalog/related`，验证成功后再发布前端。
管理接口请在服务器通过 `127.0.0.1:8787` 使用。

调度器按 TouhouDB、UtaiteDB、VocaDB、Bangumi 的顺序进行增量同步。
单站失败仍继续后面的站点和维护，四站增量同步共限时 4 小时，维护限时 1 小时。

`data/scheduler.lock` 使用文件锁防止重叠。
`data/scheduler.last` 记录最近完成的调度日期，包括部分失败的轮次。
首次部署将最近已到点的时段交由原任务负责，避免重复抓取。
之后停机错过多个时段时，只补最近一轮。
启动和每轮调度结束时，调度器读取 SQLite 并原子替换 `data/enrichment/ids/<站点>.json`。
专辑补抓容器不接触线上数据库，抓取详情单独保存，见[补录说明](../data_enrichment/README.md)。

## MusicBrainz 增量更新

先按[快照导入说明](../data_enrichment/README.md#musicbrainz-日本相关发行)准备含有唯一 `mb_import` 记录的 `data/cache.db`。
迁移已有曲库时保留 `mb_delta`，不要重复导入快照。
同一曲库只运行一个增量任务。

将 MetaBrainz 令牌保存为项目目录外的 `../doujin-secrets/musicbrainz/metabrainz.token`。
目录和文件由容器用户 UID 1000 所有，权限分别为 `0700` 和 `0600`。
如需改变位置，用 `MUSICBRAINZ_SECRETS_DIR` 指定专用目录。
容器只读挂载这个目录，令牌值不进入 Compose 文件、命令参数或镜像。

在已有 API 和运行镜像的部署目录执行以下命令。

```sh
docker compose --profile musicbrainz config -q
docker compose --profile musicbrainz up -d --no-deps --no-build musicbrainz
docker compose --profile musicbrainz logs --tail 20 musicbrainz
```

首次启动补跑最近一次到点的任务，重启后通过 `data/musicbrainz/worker.last` 判断是否需要补跑。
缺少令牌时每分钟检查一次，收到 HTTP 401 或 403 后会等待凭据更新。
临时失败间隔 15 分钟重试，每个调度日最多尝试三次，每次最多两小时。
调度日记录与数据断点分别保存，实际提交进度以曲库的 `mb_delta.sequence` 为准。
下载缓存位于 `data/musicbrainz/packets/`，写库时与其他任务共用 `data/catalog-sync.lock`。
完成后通过宿主机回环地址的 API 刷新检索索引。
如果整小时的增量包缺失，容器不会跳过该小时。
可按[全量对账步骤](../data_enrichment/README.md#复核和全量对账)指定经过校验的后续快照，恢复后继续每日增量。

## 抓取任务使用宿主机代理

Linux 宿主机需先启动 Clash Verge，确保 HTTP 混合代理在 `127.0.0.1:7891` 可用，无需开启 TUN 或桌面系统代理。
`scheduler`、`lyrics-worker`、`bio-worker`、`musicbrainz`、`vocadb`、`touhoudb` 和 `utaitedb` 使用宿主网络，可访问宿主机的回环服务，不对外监听端口。
这些任务保留只读根文件系统、非特权用户和能力限制。
API 和 Android 网关不使用这组代理设置。

默认使用 `127.0.0.1:7891`，可在 Compose 的 `.env` 用 `CATALOG_PROXY=主机:端口` 覆盖，无需填写协议。
调度器内的 Rust 和 curl 使用 `HTTPS_PROXY`、`http_proxy`，回环请求通过 `NO_PROXY` 排除。
Python 歌词、专辑和 MusicBrainz 客户端使用 `CATALOG_PROXY` 建立 HTTP CONNECT 隧道，并校验目标站点 TLS 证书。
在容器外未设置此变量时，Python 客户端沿用直连方式。
宿主代理不可用时抓取会失败，任务保留原重试和断点策略。
修改代理地址后需重建抓取容器，切换 Clash 节点则无需重建。

## 连续补录实体发行资料

调度器启动时和中午维护后，轮流为 TouhouDB、UtaiteDB 和 VocaDB 运行 `sync-releases --provider <站点> --pages 5`。
每批最多 5 页，限时 5 分钟，同站两批至少间隔 1 秒，每天不限批数。
Rust 每页提交一次，同时保存该站的发行断点，重启后从已提交的位置继续。
成功执行但断点没有前进时，该站本轮结束。
距离下次中午同步不足或等于 5 分钟时停止启动新批次。
发行补录不占用中午同步的文件锁，歌词任务可以继续运行。

单站失败或超时后，其他站点继续补录。
失败站点分别等待 10、30、60 分钟后重试，连续四次失败则保留断点，等下一轮再试。
查看最近的批次、断点和重试记录可运行 `docker-compose logs --tail=50 scheduler`。

## 常驻作者与社团简介采集

每天从 `data/cache.db` 查找新增的专辑和曲目署名者，优先核对署名次数多的档案。
VocaDB、TouhouDB、UtaiteDB 和 Bangumi 按站内编号补充原本空白的简介，每站两次请求至少间隔 6 秒。
MusicBrainz 每分钟至多处理一批 20 个艺人编号，通过 Wikidata 的 P434 关联校验百科条目，依次取中文、日文、英文导言。
编号关联有歧义、消歧义页和重定向页都跳过，不用同名搜索替代编号匹配。

在项目根目录使用有权写入 `data/` 的 UID 1000 创建目录，确保容器可以写入该子目录。
以下命令使用 Docker Compose 插件，独立版可将 `docker compose` 替换为 `docker-compose`。

```bash
mkdir -p -m 0700 data/biographies
docker compose --profile biographies up -d --no-deps bio-worker
docker compose --profile biographies exec -T bio-worker python3 -B /app/docker/bio_worker.py --status
docker compose --profile biographies logs --tail=20 bio-worker
```

同一目录只允许一个采集进程。
重启后从已提交的断点继续，空结果在 30 天后复查，有正文的档案在 90 天后刷新。
网络错误会退避重试，刷新时的空结果不会清除旧简介。
`--status` 中 `total` 为队列档案数，`checked` 包含查过但没有正文的档案，`collected` 为已保存正文数。

新版 `GET /api/catalog/artist` 按来源和编号读取独立简介库，在 `artist.description` 中返回补充正文。
补充结果包含 `description_url` 和 `description_fetched_at`，百科简介另有 `description_language`、修订链接和署名许可。
MusicBrainz 原有的消歧义说明在返回百科简介时移至响应的 `disambiguation` 字段，主库保持原样。

## 常驻歌词采集

`lyrics-worker` 使用 VocaDB、TouhouDB 和 UtaiteDB 的 `/api/songs` 接口，按添加时间倒序读取 `fields=Lyrics`，每页最多 100 首。
`advancedFilters[0][filterType]=Lyrics` 和 `advancedFilters[0][param]=*` 将结果限制为有任意语言歌词条目的歌曲。
三站共用 120 秒请求间隔，失败和重启也保留请求时间。
全量扫描的相邻页面重叠一首，每天另从首页追到上次已采集的歌曲。
每个站点全量结束 30 天后再扫描一轮，复查旧歌和列表变动。
HTTP 403 至少暂停该站 6 小时，429 至少暂停 1 小时，按更长的 `Retry-After` 等待。
网络错误、分页结构异常或筛选失效时保留原页，连续失败时逐步延长到每天再试一次。

采集时忽略空白语言代码，缺少语言信息的歌词标为 `und`。
单首歌曲的歌词解析失败时，按站点和歌曲编号记入 `data/lyrics/progress.db` 的 `song_retries` 表。
待补抓记录、其他歌曲和分页断点在同一笔归档事务中提交。
首次补抓至少等待 10 分钟，使用 `/api/songs/{id}?fields=Lyrics`，三站共用原请求间隔，每 10 分钟最多补抓一首。
补抓成功或正常分页再次取得该歌曲后自动移出队列。
单曲补抓不改变全量和增量断点，遇到 HTTP 403、429 时仍遵守站点限流。

归档按站点与歌曲编号保存检查时间、歌词版本、语言、来源和正文，包括暂未关联专辑的歌曲。
仅将能精确匹配的歌词同步到现有分轨，每天从归档补一次新增关联。
空结果保留旧歌词和时间轴，离线导入与单曲刷新见[作者主页与歌词](../README.md#作者主页与歌词)。
`data/lyrics/worker.lock` 提供单实例锁和心跳。
中午调度期间由 `scheduler` 持有 `data/catalog-sync.lock`，歌词任务自动等待。

首次切换筛选时，`lyrics_v2.sql` 将原先的三站断点存入 `unfiltered_progress`，保留已有歌词和重试时间。
筛选后的列表从偏移量 0 开始，每页成功写入曲库后，在同一笔 SQLite 事务中保存归档和对应站点的断点。
重启时从 `data/lyrics/progress.db` 读取断点，未提交的页面会重新处理。
保留项目的 `data/` 挂载即可续抓。

在服务器项目根目录查看各站进度，`total` 是筛选后的歌曲总量，`filtered_songs` 是筛选后已检查的去重歌曲数。
`songs` 包含旧任务的历史歌曲，`with_lyrics` 为有正文的歌曲数，`versions` 为归档版本数。
`next_start` 与 `head_start` 分别为全量和每日增量的下一页偏移量，`rounds` 为已完成轮次，`retry_at` 为出错后最早重试的 Unix 秒数。
`pending_repairs` 为待补抓的歌曲数。

```sh
docker-compose exec -T lyrics-worker python3 -B /app/docker/lyrics_worker.py --status
docker-compose logs --tail=20 lyrics-worker
```

## 运行和验证

在服务器项目根目录执行。
保留现有 `.env` 中的 `CATALOG_LAN_IP`，以及用户目录中的网关证书和二进制。
初次准备时应先核对服务器已有的 `maintenance/`、`android-gateway/`、`doujin-music-archiver`、`data/cache.db` 和 Bangumi 归档。
本地开发仓库不包含所有的服务器专用文件。

```sh
docker-compose config -q
docker-compose up -d --no-build --no-recreate
docker-compose ps
docker-compose logs --tail=20 scheduler lyrics-worker vocadb touhoudb utaitedb
curl -fsS http://127.0.0.1:8787/api/health
```

首次构建或需要更新时，从项目根目录构建运行镜像和容器专用网关。
运行镜像只包含 Python、系统库和同步工具，数据、密钥与项目代码不进入构建上下文。

```sh
docker build -t doujin-catalog:20261217 ./docker
(cd android-gateway && CGO_ENABLED=0 go build -trimpath -o "$HOME/.local/lib/doujin-music-archiver/container-gateway" .)
```

修改挂载目录内的 Python 脚本后，重启对应容器即可加载。
从旧版切换时，先在中午任务结束后执行 `docker-compose restart scheduler`，使旧的每日歌词任务退出，再启动 `lyrics-worker`。
修改镜像、Compose 配置或单文件挂载的二进制时，需要重新创建受影响的容器。
重新部署前应确认没有同项目的旧调度器或重复抓取进程。
无需在宿主机安装项目的 systemd 服务或 cron 任务。

## 离线检查

```sh
python3 -B -m unittest discover -s docker -p 'test_*.py'
python3 -B -m unittest discover -s data_enrichment/tests -t .
```
