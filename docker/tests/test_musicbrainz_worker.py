"""Exercise the Docker schedule without connecting to the feed or a catalog."""

import unittest
from datetime import UTC, date, datetime
from pathlib import Path
from tempfile import TemporaryDirectory
from threading import Event
from unittest.mock import call, patch

import musicbrainz_worker as worker


class MusicBrainzWorkerTests(unittest.TestCase):
    """Keep each test's schedule in its own temporary directory."""

    def setUp(self) -> None:
        """Stand in for a mounted credential and the worker clock."""
        self.root = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.state = self.root / "data" / "musicbrainz" / "worker.last"
        self.token = self.root / "token"
        self.token.write_text("placeholder", encoding="ascii")
        self.stop = Event()
        self.sync = self.enterContext(patch.object(worker, "_sync", return_value=0))

    def test_beijing_day_turns_at_0435(self) -> None:
        """Use the previous schedule slot up to the exact local deadline."""
        before = datetime(2026, 12, 19, 20, 34, 59, tzinfo=UTC)
        due = datetime(2026, 12, 19, 20, 35, tzinfo=UTC)
        self.assertEqual(worker._latest_slot(before), date(2026, 12, 19))
        self.assertEqual(worker._latest_slot(due), date(2026, 12, 20))

    def test_restarts_coalesce_missed_slots(self) -> None:
        """Only a completed slot suppresses a catch-up on restart."""
        self.state.parent.mkdir(parents=True)
        self.state.write_text("2020-01-01", encoding="ascii")
        with patch.object(self.stop, "wait", side_effect=lambda _: self.stop.set()):
            worker.run(self.root, self.token, self.stop)
            self.stop.clear()
            worker.run(self.root, self.token, self.stop)
        self.sync.assert_called_once()

    def test_missing_or_rejected_token_waits_for_rotation(self) -> None:
        """Poll for the mount but never resubmit a rejected credential."""
        self.sync.side_effect = [78, 0]
        versions = [None, 1, 1, 2]

        def wait(seconds: float) -> None:
            self.assertEqual(seconds, 60)
            if self.state.is_file():
                self.stop.set()

        with (
            patch.object(worker, "_credential_version", side_effect=versions) as checks,
            patch.object(self.stop, "wait", side_effect=wait),
        ):
            worker.run(self.root, self.token, self.stop)
        self.assertEqual(checks.call_count, 4)
        self.assertEqual(self.sync.call_count, 2)
        self.assertTrue(self.state.is_file())

    def test_snapshot_completion_forces_immediate_catch_up(self) -> None:
        """An already completed daily slot must not delay the first new packet."""
        self.state.parent.mkdir(parents=True)
        self.state.write_text("2099-01-01", encoding="ascii")
        (self.state.parent / "reconcile.request").touch()
        with (
            patch.object(worker, "_execute", return_value=0) as restore,
            patch.object(self.stop, "wait", side_effect=lambda _: self.stop.set()),
        ):
            worker.run(self.root, self.token, self.stop)
        restore.assert_called_once()
        self.sync.assert_called_once()

    def test_failed_reconciliation_never_runs_the_hourly_import(self) -> None:
        """The request stays pending for inspection and retry on restart."""
        self.state.parent.mkdir(parents=True)
        (self.state.parent / "reconcile.request").touch()
        with (
            patch.object(worker, "_execute", return_value=1),
            patch.object(self.stop, "wait", side_effect=self.stop.set),
        ):
            worker.run(self.root, self.token, self.stop)
        self.sync.assert_not_called()
        self.assertFalse(self.state.exists())

    def test_temporary_failure_exhausts_daily_budget(self) -> None:
        """Space three attempts 15 minutes apart and then wait for tomorrow."""
        self.sync.return_value = 1

        def wait(seconds: float) -> None:
            if seconds == worker._RECHECK_SECONDS:
                self.stop.set()

        with patch.object(self.stop, "wait", side_effect=wait) as pause:
            worker.run(self.root, self.token, self.stop)
        self.assertEqual(self.sync.call_count, 3)
        self.assertEqual(pause.call_args_list, [call(900), call(900), call(60)])
        self.assertTrue(self.state.is_file())

    def test_interruption_leaves_sync_due(self) -> None:
        """A terminated child cannot mark the current day complete."""
        self.sync.side_effect = lambda *_: self.stop.set()
        worker.run(self.root, self.token, self.stop)
        self.assertFalse(self.state.exists())
