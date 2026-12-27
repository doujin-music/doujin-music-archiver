"""Offline tests for the daily container scheduler."""

import fcntl
import json
import sqlite3
import sys
import unittest
from contextlib import closing
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from tempfile import TemporaryDirectory
from threading import Event
from time import monotonic
from unittest.mock import patch

import scheduler


class SchedulerTests(unittest.TestCase):
    """Keep fixture state separate from the real catalog."""

    def setUp(self) -> None:
        """Keep the fixture WAL open as it would be during a live sync."""
        self.root = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.directory = self.root / "data"
        self.directory.mkdir()
        self.state = self.directory / "scheduler.last"
        self.db = self.enterContext(
            closing(sqlite3.connect(self.directory / "cache.db", isolation_level=None))
        )
        self.db.executescript("""
            PRAGMA journal_mode=WAL;
            CREATE TABLE catalog_albums(provider TEXT, album_id TEXT);
            CREATE TABLE catalog_backfill_progress(
                task_key TEXT PRIMARY KEY, next_offset INTEGER NOT NULL
            );
            INSERT INTO catalog_albums VALUES ('vocadb','10'), ('vocadb','2'),
                ('utaitedb','3'), ('touhoudb','4'), ('bangumi','other');
        """)
        self.ids = self.directory / "enrichment" / "ids"
        self.stop = Event()
        self.scheduled = datetime.now(UTC) + timedelta(hours=6)

    def test_startup_and_partial_sync_publish_sorted_ids(self) -> None:
        """Publish a snapshot before the catch-up cycle and refresh afterward."""
        self.state.write_text("2025-01-01\n")
        target = self.ids / "vocadb.json"

        def partial_sync(root: Path, stop: Event) -> bool:
            self.assertEqual(json.loads(target.read_text()), ["2", "10"])
            self.db.execute("INSERT INTO catalog_albums VALUES ('vocadb','1')")
            return False

        with (
            patch.object(scheduler, "_run_cycle", side_effect=partial_sync),
            patch.object(scheduler, "_backfill_releases"),
            patch.object(self.stop, "wait", return_value=True),
        ):
            scheduler.run(self.root, self.stop)
        self.assertEqual(json.loads(target.read_text()), ["1", "2", "10"])
        self.assertEqual(
            {path.name for path in self.ids.iterdir()},
            {"vocadb.json", "touhoudb.json", "utaitedb.json"},
        )

    def test_missing_database_or_invalid_id_preserves_good_snapshots(self) -> None:
        """A failed refresh must neither create a catalog nor partially publish."""
        scheduler._publish_ids(self.directory)
        self.db.executescript("""
            INSERT INTO catalog_albums VALUES ('touhoudb','1'), ('vocadb','02');
        """)
        with self.assertRaises(ValueError):
            scheduler._publish_ids(self.directory)
        self.db.close()
        database = self.directory / "cache.db"
        database.rename(self.directory / "previous.db")
        with self.assertRaises(sqlite3.OperationalError):
            scheduler._publish_ids(self.directory)
        self.assertFalse(database.exists())
        self.assertEqual(json.loads((self.ids / "touhoudb.json").read_text()), ["4"])

    def test_noon_boundary_and_first_install_do_not_duplicate_sync(self) -> None:
        """An existing schedule owns the most recent slot at cutover."""
        before = datetime(2026, 12, 17, 3, 59, tzinfo=UTC)
        noon = datetime(2026, 12, 17, 4, tzinfo=UTC)
        self.assertEqual(scheduler._latest_slot(before), date(2026, 12, 16))
        self.assertEqual(scheduler._last_slot(self.state, noon), date(2026, 12, 17))
        self.assertEqual(self.state.read_text().strip(), "2026-12-17")

    def test_downtime_coalesces_and_restart_does_not_repeat(self) -> None:
        """Only the latest missed cycle runs, including after partial failure."""
        self.state.write_text("2025-01-01\n")
        with (
            patch.object(scheduler, "_run_cycle", return_value=False) as cycle,
            patch.object(scheduler, "_backfill_releases") as backfill,
            patch.object(self.stop, "wait", return_value=True),
        ):
            scheduler.run(self.root, self.stop)
            scheduler.run(self.root, self.stop)
        cycle.assert_called_once_with(self.root, self.stop)
        self.assertEqual(backfill.call_count, 2)

    def test_interrupt_leaves_the_cycle_due(self) -> None:
        """Do not checkpoint a terminated job as finished."""
        original = "2025-01-01\n"
        self.state.write_text(original)
        with patch.object(
            scheduler, "_run_step", side_effect=lambda *_: self.stop.set()
        ):
            scheduler.run(self.root, self.stop)
        self.assertEqual(self.state.read_text(), original)

    def test_second_instance_cannot_use_the_same_state(self) -> None:
        """Lock the shared directory even across distinct containers."""
        with (self.directory / "scheduler.lock").open("a") as other:
            fcntl.flock(other, fcntl.LOCK_EX)
            self.stop.set()
            with self.assertRaises(BlockingIOError):
                scheduler.run(self.root, self.stop)

    def test_failed_provider_does_not_skip_others_or_maintenance(self) -> None:
        """Maintenance gets its own timeout even if sync failed."""
        with patch.object(
            scheduler,
            "_run_step",
            side_effect=lambda name, *_: name != "utaitedb",
        ) as step:
            self.assertFalse(scheduler._run_cycle(self.root, self.stop))
        self.assertEqual(
            [entry.args[0] for entry in step.call_args_list],
            [
                "touhoudb",
                "utaitedb",
                "vocadb",
                "bangumi",
                "maintenance",
            ],
        )

    def test_release_batches_resume_short_pages_until_no_progress(self) -> None:
        """Continue even if the provider returns fewer than 500 albums."""
        self.db.execute(
            "INSERT INTO catalog_backfill_progress VALUES ('vocadb:releases:v1',10000)"
        )
        offsets: list[int] = []

        def collect(root: Path, provider: str, stop: Event) -> bool:
            with (self.directory / "catalog-sync.lock").open("a") as other:
                fcntl.flock(other, fcntl.LOCK_EX | fcntl.LOCK_NB)
            if provider == "vocadb":
                offsets.append(
                    scheduler._release_offset(self.directory / "cache.db", provider)
                )
                if len(offsets) <= 2:
                    self.db.execute(
                        "UPDATE catalog_backfill_progress SET next_offset=next_offset+100"
                    )
            return True

        with (
            patch.object(scheduler, "_release_batch", side_effect=collect) as batches,
            patch.object(scheduler, "_RELEASE_PAUSE", 0),
        ):
            scheduler._backfill_releases(self.root, self.stop, self.scheduled)
        self.assertEqual(offsets, [10000, 10100, 10200])
        self.assertEqual(batches.call_count, 5)

    def test_release_failure_preserves_each_sites_page_and_time_budget(self) -> None:
        """Retry only the failed site, after the other sites finish."""
        now = 100.0

        def advance(delay: float) -> bool:
            nonlocal now
            now += delay
            return False

        def run_step(
            name: str, command: list[str], deadline: float, stop: Event
        ) -> bool:
            self.assertEqual(deadline - now, 300)
            return name != "releases-touhoudb" or now >= 700

        with (
            patch.object(scheduler, "monotonic", side_effect=lambda: now),
            patch.object(self.stop, "wait", side_effect=advance),
            patch.object(scheduler, "_run_step", side_effect=run_step) as step,
        ):
            scheduler._backfill_releases(self.root, self.stop, self.scheduled)
        self.assertEqual(now, 700)
        for call, provider in zip(
            step.call_args_list,
            ("touhoudb", "utaitedb", "vocadb", "touhoudb"),
            strict=True,
        ):
            self.assertEqual(
                call.args[1],
                [
                    str(self.root / "doujin-music-archiver"),
                    "--cache-db",
                    str(self.directory / "cache.db"),
                    "sync-releases",
                    "--provider",
                    provider,
                    "--pages",
                    "5",
                ],
            )

    def test_no_batch_before_noon_or_after_stop(self) -> None:
        """Do not occupy the next scheduled maintenance window."""
        with patch.object(scheduler, "_release_batch") as batch:
            scheduler._backfill_releases(
                self.root, self.stop, datetime.now(UTC) + timedelta(minutes=4)
            )
            self.stop.set()
            scheduler._backfill_releases(self.root, self.stop, self.scheduled)
        batch.assert_not_called()

    def test_repeated_failure_is_bounded(self) -> None:
        """Never spin on a provider outage."""
        with (
            patch.object(scheduler, "_DETAIL_PROVIDERS", ("vocadb",)),
            patch.object(scheduler, "_RELEASE_RETRIES", (0, 0, 0)),
            patch.object(scheduler, "_release_batch", return_value=False) as batch,
            self.assertLogs(level="ERROR"),
        ):
            scheduler._backfill_releases(self.root, self.stop, self.scheduled)
        self.assertEqual(batch.call_count, 4)

    def test_warning_from_successful_command_is_a_failure(self) -> None:
        """The archiver can warn and exit zero."""
        command = [sys.executable, "-B", "-c", "print('[WARN] provider')"]
        with self.assertLogs(level="ERROR"):
            result = scheduler._run_step("fixture", command, monotonic() + 5, self.stop)
        self.assertFalse(result)


if __name__ == "__main__":
    unittest.main()
