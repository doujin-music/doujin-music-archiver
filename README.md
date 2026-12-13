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

# 5. 启动内置轻量 Web 控制台（支持单行紧凑审阅、右侧详情抽屉、在线试听与一键归档）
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

可选环境变量：
- `BGM_ACCESS_TOKEN`：Bangumi API v0 个人令牌（未设置时以公开匿名权限访问）。

## 开发与测试

```bash
# Rust 后端检查与自动化测试
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test

# TypeScript Web 前端构建（构建后 ui/dist 由 `serve` 子命令自动托管）
cd ui
npm install
npm run build
```
