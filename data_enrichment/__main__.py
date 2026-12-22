"""Run local music metadata enrichment."""

import argparse
import json
import logging
import math
import sqlite3
import tempfile
import zlib
from collections.abc import Sequence
from concurrent.futures import ThreadPoolExecutor, as_completed
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path
from threading import Event
from typing import Final
from zipfile import BadZipFile

from .bangumi import export_bangumi
from .catalog import apply_catalog, export_catalog, read_catalog
from .collect import Progress, Source, collect
from .download import HOSTS

_ROOT: Final = Path(__file__).resolve().parents[1]
_DATABASE: Final = _ROOT / "datadb" / "cache.db"
_OUTPUT: Final = _ROOT / "data" / "enrichment"
_DELAY: Final = 1.2
_LOG: Final = logging.getLogger(__name__)


@dataclass(frozen=True)
class _Options:
    database: Path
    output: Path
    providers: tuple[str, ...]
    delay: float
    limit: int | None
    status: bool
    apply: bool
    bangumi: bool


def _options(argv: Sequence[str] | None) -> _Options:
    parser = argparse.ArgumentParser(
        prog="python3 -m data_enrichment",
        description="按本机曲库中的专辑编号断点补录署名和时长。默认联网导出，不改库。",
    )
    parser.add_argument(
        "--db", type=Path, default=_DATABASE, help="本地曲库文件，默认 datadb/cache.db"
    )
    parser.add_argument(
        "--output",
        type=Path,
        default=_OUTPUT,
        help="缓存和输出根目录，默认 data/enrichment",
    )
    parser.add_argument(
        "--provider",
        choices=tuple(HOSTS),
        action="append",
        help="可重复指定，默认三个站点",
    )
    parser.add_argument(
        "--delay", type=float, default=_DELAY, help="同一站点最小请求间隔，默认 1.2 秒"
    )
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--status", action="store_true", help="仅检查本地缓存和待抓数量")
    mode.add_argument(
        "--offline", action="store_true", help="仅用已有缓存和试抓数据导出"
    )
    mode.add_argument("--limit", type=int, help="每站本轮最多尝试的新专辑数")
    parser.add_argument(
        "--bangumi", action="store_true", help="同时从本地 Bangumi ZIP 导出署名"
    )
    parser.add_argument(
        "--apply", action="store_true", help="先备份，再按导出结果补齐三站曲库空字段"
    )
    args = parser.parse_args(argv)
    if not math.isfinite(args.delay) or args.delay <= 0:
        parser.error("--delay 必须是大于零的有限秒数")
    if args.limit is not None and args.limit <= 0:
        parser.error("--limit 必须是正整数")
    if args.status and (args.apply or args.bangumi):
        parser.error("--status 不导出或写入数据，不能和 --apply 或 --bangumi 同用")
    return _Options(
        database=args.db.expanduser().resolve(strict=True),
        output=args.output.expanduser().resolve(),
        providers=tuple(dict.fromkeys(args.provider or HOSTS)),
        delay=args.delay,
        limit=0 if args.offline else args.limit,
        status=args.status,
        apply=args.apply,
        bangumi=args.bangumi,
    )


def _sources(options: _Options) -> list[Source]:
    cache = options.output / "cache"
    if not cache.resolve().is_relative_to(options.output):
        raise ValueError(f"缓存目录超出输出根目录 {cache}")
    sources = []
    with read_catalog(options.database) as db:
        # Fail on an incompatible schema before a long network run.
        db.execute(
            "SELECT provider, album_id, title, circle, album_artist FROM catalog_albums LIMIT 0"
        )
        db.execute(
            """SELECT provider, album_id, disc_number, track_number, title, song_id,
                      artist, duration_seconds FROM catalog_tracks LIMIT 0"""
        )
        for provider in options.providers:
            rows = db.execute(
                """SELECT album_id FROM catalog_albums WHERE provider=?
                   ORDER BY length(album_id) DESC,album_id DESC""",
                (provider,),
            )
            ids = tuple(row[0] for row in rows)
            if any(not isinstance(key, str) for key in ids):
                raise ValueError(f"{provider} 的本地专辑编号不是文本，请检查曲库")
            sources.append(Source(provider, ids, options.database, cache))
    return sources


def _collect_all(sources: list[Source], options: _Options) -> dict[str, Progress]:
    stop = Event()
    results = {}
    with ThreadPoolExecutor(max_workers=len(sources)) as pool:
        jobs = {
            pool.submit(
                collect,
                source,
                options.delay,
                options.limit,
                stop,
                status=options.status,
            ): source.provider
            for source in sources
        }
        try:
            for job in as_completed(jobs):
                results[jobs[job]] = job.result()
        finally:
            stop.set()
    return results


def _run(options: _Options) -> int:
    archive = options.database.with_name("bangumi_archive_latest.zip")
    if options.bangumi and not archive.is_file():
        raise ValueError(f"找不到 Bangumi 归档 {archive}，可去掉 --bangumi")
    sources = _sources(options)
    results = _collect_all(sources, options)
    if options.status:
        return 0

    runs = options.output / "runs"
    if not runs.resolve().is_relative_to(options.output):
        raise ValueError(f"结果目录超出输出根目录 {runs}")
    runs.mkdir(parents=True, exist_ok=True)
    output = Path(
        tempfile.mkdtemp(prefix=datetime.now().strftime("%Y%m%d-%H%M%S-"), dir=runs)
    )
    _LOG.info("本轮结果 %s", output)
    counts = {
        provider: {
            "total": progress.total,
            "cached": progress.cached,
            "fetched": progress.fetched,
            "remaining": progress.total - len(progress.ready),
            "errors": progress.errors,
            "unavailable": progress.unavailable,
        }
        for provider, progress in results.items()
    }
    report: dict[str, object] = {"database": str(options.database), "downloads": counts}
    with read_catalog(options.database) as db:
        inputs = [(s, results[s.provider].ready) for s in sources]
        changes, totals = export_catalog(db, inputs, output)
        report["details"] = totals
        if options.bangumi:
            album_count, track_count = export_bangumi(db, archive, output)
            report["bangumi"] = {"albums": album_count, "tracks": track_count}
    report["proposed_rows"] = len(changes)
    report["apply_requested"] = options.apply
    if options.apply:
        apply_catalog(options.database, output, changes)
        _LOG.info("实际填充 %d 条记录", len(changes))
    else:
        _LOG.info("可填充 %d 条记录，未改库", len(changes))
    report["applied_rows"] = len(changes) if options.apply else 0
    (output / "summary.json").write_text(
        json.dumps(report, ensure_ascii=False, indent=2, sort_keys=True) + "\n",
        encoding="utf-8",
    )
    errors = sum(len(p.errors) for p in results.values())
    skipped = sum(len(p.unavailable) for p in results.values())
    _LOG.info(
        "已导出，%d 张不可用，%d 张请求或解析失败。详见 %s",
        skipped,
        errors,
        output / "summary.json",
    )
    return 1 if errors else 0


def main(argv: Sequence[str] | None = None) -> int:
    """Return 0 for success, 1 for failures, or 130 for interruption."""
    logging.basicConfig(
        level=logging.INFO, format="%(asctime)s %(levelname)s %(message)s"
    )
    try:
        return _run(_options(argv))
    except KeyboardInterrupt:
        _LOG.warning("已中断，完整缓存已保留。重跑相同命令即可继续。")
        return 130
    except (ValueError, OSError, EOFError, zlib.error, BadZipFile, sqlite3.Error):
        _LOG.exception("补录失败，已缓存的专辑保留。查看错误并修复后重跑。")
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
