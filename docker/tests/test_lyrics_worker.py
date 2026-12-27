"""Exercise the persistent scheduler with a fake clock and no HTTP calls."""

import fcntl
import sqlite3
import unittest
from contextlib import closing
from pathlib import Path
from tempfile import TemporaryDirectory
from typing import Final
from unittest.mock import call, patch

import lyrics_worker as worker
from lyric_page import FetchError, Page, Song, SongFailure

_DOCKER_DIR: Final = Path(__file__).resolve().parents[1]


class LyricsWorkerTests(unittest.TestCase):
    """Keep worker state between individual ticks in a temporary directory."""

    def setUp(self) -> None:
        """Use a real file for restart and lock checks."""
        self.directory = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.path = self.directory / "progress.db"
        self.state = self.enterContext(closing(sqlite3.connect(self.path)))
        self.catalog = self.enterContext(closing(sqlite3.connect(":memory:")))
        self.now = 1_800_000_000
        worker._initialize(self.state, self.now)
        self.enterContext(patch("lyrics_worker.time", side_effect=lambda: self.now))
        self.fetch = self.enterContext(patch("lyrics_worker.fetch_page"))
        self.fetch.return_value = Page(
            10, (Song("4", ()), Song("3", ()), Song("2", ()))
        )
        self.publish = self.enterContext(
            patch("lyrics_worker.publish_page", return_value=0)
        )
        self.replay = self.enterContext(
            patch("lyrics_worker.replay_missing", return_value=0)
        )

    def _tick(self, seconds: int = 0) -> int:
        self.now += seconds
        return worker._tick(self.state, self.catalog, self.directory)

    def test_upgrade_resumes_language_error_only_at_saved_offset(self) -> None:
        """A parser fix must not release a provider's HTTP cooldown."""
        with closing(sqlite3.connect(":memory:")) as state:
            for name in ("lyrics_v1.sql", "lyrics_v2.sql"):
                state.executescript((_DOCKER_DIR / name).read_text(encoding="utf-8"))
            with state:
                state.executemany(
                    """INSERT INTO progress(
                           provider,next_start,failures,retry_at,last_error,last_attempt
                       ) VALUES (?,891,4,?,?,?)""",
                    [
                        ("vocadb", self.now + 21600, "歌词语言标签无效", self.now - 20),
                        ("utaitedb", self.now + 3600, "HTTP 429", self.now - 200),
                    ],
                )
            worker._initialize(state, self.now)
            self.assertEqual(
                state.execute(
                    """SELECT provider,next_start,failures,retry_at,last_error
                       FROM progress WHERE provider <> 'touhoudb' ORDER BY provider"""
                ).fetchall(),
                [
                    ("utaitedb", 891, 4, self.now + 3600, "HTTP 429"),
                    ("vocadb", 891, 0, 0, None),
                ],
            )
            self.assertEqual(worker._next_job(state, self.now), (None, 100))

    def test_restart_keeps_rate_limit_and_page_overlap(self) -> None:
        """Reserve each request across restarts and reuse the last song."""
        self.fetch.return_value = Page(
            300, tuple(Song(str(i), ()) for i in range(1, 101))
        )
        self._tick()
        self.assertEqual(self._tick(1), 60)
        self._tick(119)
        self._tick(120)
        self.state.close()
        self.state = self.enterContext(closing(sqlite3.connect(self.path)))
        worker._initialize(self.state, self.now)
        self.assertEqual(self._tick(119), 1)
        self._tick(1)
        self.assertEqual(
            self.fetch.call_args_list,
            [
                call("vocadb", 0),
                call("touhoudb", 0),
                call("utaitedb", 0),
                call("vocadb", 99),
            ],
        )

    def test_failed_song_survives_restart_and_repair_leaves_scan_intact(self) -> None:
        """Use upstream page length even when a single song needs repair."""
        self.fetch.return_value = Page(
            10, (Song("4", ()), Song("2", ())), (SongFailure("3", "invalid"),)
        )
        with self.assertLogs("lyrics_worker", level="WARNING"):
            self._tick()
        self.assertEqual(
            self.state.execute("SELECT song_id FROM songs ORDER BY song_id").fetchall(),
            [("2",), ("4",)],
        )
        self.state.close()
        self.state = self.enterContext(closing(sqlite3.connect(self.path)))
        worker._initialize(self.state, self.now)
        with patch("lyrics_worker.fetch_song", return_value=Song("3", ())) as repair:
            self._tick(600)
            repair.assert_called_once_with("vocadb", "3")
        self.assertEqual(self._tick(119), 1)
        self.assertEqual(
            self.state.execute(
                "SELECT next_start,pages FROM progress WHERE provider='vocadb'"
            ).fetchone(),
            (2, 1),
        )
        self.assertEqual(
            self.state.execute("SELECT count(*) FROM song_retries").fetchone(), (0,)
        )
        self.assertEqual(
            self.state.execute("SELECT count(*) FROM songs").fetchone(), (3,)
        )

    def test_repair_errors_are_isolated_but_obey_provider_throttling(self) -> None:
        """Broken metadata backs off separately, while 429 pauses the site."""
        with self.state:
            self.state.execute(
                """INSERT INTO song_retries(provider,song_id,retry_at,last_error)
                   VALUES ('vocadb','3',?,'invalid')""",
                (self.now,),
            )
        with (
            patch(
                "lyrics_worker.fetch_song",
                side_effect=[
                    FetchError("invalid"),
                    FetchError("HTTP 429", status=429, retry_after=7200),
                ],
            ),
            self.assertLogs("lyrics_worker", level="WARNING"),
        ):
            self._tick()
            self.assertEqual(
                self.state.execute(
                    "SELECT retry_at FROM progress WHERE provider='vocadb'"
                ).fetchone(),
                (0,),
            )
            self._tick(600)
        for query in (
            "SELECT failures,retry_at FROM song_retries",
            "SELECT failures,retry_at FROM progress WHERE provider='vocadb'",
        ):
            row = self.state.execute(query).fetchone()
            self.assertGreater(row[0], 0)
            self.assertEqual(row[1], self.now + 7200)
        self._tick(120)
        self.fetch.assert_called_once_with("touhoudb", 0)

    def test_migrate_legacy_offsets_only_once_and_keep_lyrics(self) -> None:
        """Keep the old catalog, cooldown and offsets across a filtered restart."""
        path = self.directory / "old.db"
        script = _DOCKER_DIR / "lyrics_v1.sql"
        with closing(sqlite3.connect(path)) as state:
            state.executescript(script.read_text(encoding="utf-8"))
            with state:
                state.execute(
                    """INSERT INTO progress(
                           provider,next_start,head_start,head_due,pages,last_attempt,
                           failures,retry_at
                       ) VALUES ('vocadb',490,50,1,10,?,1,?)""",
                    (self.now - 10, self.now + 600),
                )
                state.execute("INSERT INTO songs VALUES ('vocadb','4',1)")
                state.execute(
                    """INSERT INTO versions VALUES
                       ('vocadb','4','1','ja','original','test','text')"""
                )
            worker._initialize(state, self.now)
            self.assertEqual(
                state.execute(
                    """SELECT next_start,head_start,head_due,pages,failures,retry_at
                       FROM progress WHERE provider='vocadb'"""
                ).fetchone(),
                (0, 0, 0, 0, 1, self.now + 600),
            )
            self.assertEqual(worker._next_job(state, self.now), (None, 110))
            self.assertEqual(
                state.execute("SELECT filtered FROM songs").fetchone(), (0,)
            )
            self.now += 110
            worker._tick(state, self.catalog, self.directory)
            self.fetch.assert_called_once_with("touhoudb", 0)
        with closing(sqlite3.connect(path)) as state:
            worker._initialize(state, self.now)
            self.assertEqual(
                state.execute(
                    "SELECT next_start,head_start,pages FROM unfiltered_progress"
                ).fetchall(),
                [(490, 50, 10)],
            )
            self.assertEqual(
                state.execute(
                    "SELECT next_start,pages FROM progress WHERE provider='touhoudb'"
                ).fetchone(),
                (2, 1),
            )
            self.assertEqual(
                state.execute("SELECT body FROM versions").fetchone(), ("text",)
            )

    def test_cooldown_is_per_site_and_survives_restart(self) -> None:
        """HTTP limits and transport errors keep the original offset."""
        self.fetch.side_effect = [
            FetchError("HTTP 403", status=403),
            FetchError("HTTP 429", status=429, retry_after=30000),
            FetchError("timeout"),
            self.fetch.return_value,
        ]
        with self.assertLogs("lyrics_worker", level="WARNING"):
            self._tick()
            self._tick(120)
            self._tick(120)
        worker._initialize(self.state, self.now)
        self.assertEqual(
            self.state.execute(
                "SELECT retry_at-?, next_start FROM progress ORDER BY rowid",
                (self.now - 240,),
            ).fetchall(),
            [(21600, 0), (30120, 0), (840, 0)],
        )
        self._tick(599)
        self.assertEqual(self.fetch.call_count, 3)
        self._tick(1)
        self.fetch.assert_called_with("utaitedb", 0)
        self.assertEqual(
            self.state.execute(
                "SELECT retry_at, failures, last_error FROM progress WHERE provider='utaitedb'"
            ).fetchone(),
            (0, 0, None),
        )

    def test_failed_archive_commit_preserves_cursor_and_reservation(self) -> None:
        """A failed second write may repeat a page but may never skip it."""
        with (
            patch("lyrics_worker.archive_page", side_effect=sqlite3.OperationalError),
            self.assertRaises(sqlite3.OperationalError),
        ):
            self._tick()
        self.publish.assert_called_once()
        self.assertEqual(
            self.state.execute(
                "SELECT next_start, last_attempt, pages, head_due FROM progress WHERE provider='vocadb'"
            ).fetchone(),
            (0, self.now, 0, 0),
        )

    def test_daily_head_walk_preserves_backfill_then_rescans(self) -> None:
        """Catch up a multi-page burst without jumping the main cursor."""
        with self.state:
            self.state.execute(
                "UPDATE progress SET retry_at=? WHERE provider <> 'vocadb'",
                (self.now + 100 * worker._DAY,),
            )
        self._tick()
        self.fetch.return_value = Page(6, (Song("7", ()), Song("6", ())))
        self._tick(worker._DAY)
        self.fetch.return_value = Page(6, (Song("5", ()), Song("4", ())))
        self.state.close()
        self.state = self.enterContext(closing(sqlite3.connect(self.path)))
        worker._initialize(self.state, self.now)
        self._tick(120)
        self.fetch.return_value = Page(4, (Song("2", ()), Song("1", ())))
        self._tick(120)
        self._tick(120)
        self.replay.assert_called_once()
        self.assertEqual(
            self.fetch.call_args_list,
            [call("vocadb", offset) for offset in (0, 0, 2, 2)],
        )
        self.assertEqual(
            self.state.execute(
                "SELECT rounds, next_start, head_start FROM progress WHERE provider='vocadb'"
            ).fetchone(),
            (1, 0, 0),
        )
        self._tick(worker._RESCAN)
        self.fetch.assert_called_with("vocadb", 0)
        self.assertEqual(self.fetch.call_count, 5)

    def test_catalog_maintenance_blocks_both_replay_and_network(self) -> None:
        """A busy scheduler leaves work due and charges no requests."""
        with (self.directory / "catalog-sync.lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            self.assertGreater(self._tick(worker._DAY), 0)
            self.fetch.assert_not_called()
            self.replay.assert_not_called()
        self._tick()
        self.fetch.assert_called_once_with("vocadb", 0)
        self.replay.assert_called_once()
