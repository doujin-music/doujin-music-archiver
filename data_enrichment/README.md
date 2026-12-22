# 曲库数据补录

在项目根目录运行，使用 Python 3.12 或更高版本，依赖仅限标准库。
脚本会从 `datadb/cache.db` 读取已有专辑编号，获取 TouhouDB、UtaiteDB 和 VocaDB 的专辑详情。
作曲、编曲、作词和演唱等分工单独导出，保留来源角色与人员编号。
本机命令不改表结构，不部署到服务器，也不下载音频和歌词正文。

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
