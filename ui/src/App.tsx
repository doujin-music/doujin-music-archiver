import { useCallback, useEffect, useRef, useState } from "react";
import {
  executeApply,
  fetchAliasesPage,
  fetchCatalogPage,
  fetchUiState,
  rebuildPlan,
  saveCircleAlias,
  triggerIncrementalSync,
  updateServerConfig,
} from "./api";
import { AliasesView } from "./components/AliasesView";
import { ArchiveTracksView } from "./components/ArchiveTracksView";
import { CatalogView } from "./components/CatalogView";
import { CheckpointsView } from "./components/CheckpointsView";
import { RightDrawer } from "./components/RightDrawer";
import type {
  ActiveTab,
  CatalogAlbumRow,
  CircleAliasEntry,
  DrawerSelection,
  OutputAudioFormat,
  PagedResponse,
  ProviderKind,
  UiStatePayload,
} from "./types";

const EMPTY_CATALOG: PagedResponse<CatalogAlbumRow> = {
  total: 0,
  limit: 50,
  offset: 0,
  items: [],
};

const EMPTY_ALIASES: PagedResponse<CircleAliasEntry> = {
  total: 0,
  limit: 50,
  offset: 0,
  items: [],
};

export function App() {
  const [state, setState] = useState<UiStatePayload | null>(null);
  const [activeTab, setActiveTab] = useState<ActiveTab>("archive");
  const [keyword, setKeyword] = useState("");
  const [debouncedKw, setDebouncedKw] = useState("");
  const [autoRefresh, setAutoRefresh] = useState(true);

  const [catProvider, setCatProvider] = useState("");
  const [catOffset, setCatOffset] = useState(0);
  const [catPage, setCatPage] =
    useState<PagedResponse<CatalogAlbumRow>>(EMPTY_CATALOG);

  const [aliasProvider, setAliasProvider] = useState("");
  const [aliasOffset, setAliasOffset] = useState(0);
  const [aliasPage, setAliasPage] =
    useState<PagedResponse<CircleAliasEntry>>(EMPTY_ALIASES);

  const [drawer, setDrawer] = useState<DrawerSelection>(null);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [banner, setBanner] = useState<{
    text: string;
    isError?: boolean;
  } | null>(null);

  const searchRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    const timer = window.setTimeout(() => {
      setDebouncedKw(keyword);
      setCatOffset(0);
      setAliasOffset(0);
    }, 180);
    return () => window.clearTimeout(timer);
  }, [keyword]);

  // Global keyboard shortcuts: `/` or `Ctrl+K` focuses search, `Esc` closes drawer
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      const inInput =
        target &&
        (target.tagName === "INPUT" ||
          target.tagName === "TEXTAREA" ||
          target.tagName === "SELECT");

      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        searchRef.current?.focus();
        return;
      }
      if (!inInput && e.key === "/") {
        e.preventDefault();
        searchRef.current?.focus();
        return;
      }
      if (e.key === "Escape") {
        if (inInput) {
          (target as HTMLElement).blur();
        } else if (drawer) {
          setDrawer(null);
        }
        return;
      }
      if (!inInput && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
        const delta = e.key === "ArrowDown" ? 1 : -1;
        if (activeTab === "archive" && drawer?.kind === "track" && state?.plan) {
          e.preventDefault();
          const flat: Array<[number, number]> = [];
          state.plan.albums.forEach((alb, aIdx) => {
            alb.tracks.forEach((_, tIdx) => flat.push([aIdx, tIdx]));
          });
          const cur = flat.findIndex(
            ([a, t]) => a === drawer.albumIdx && t === drawer.trackIdx,
          );
          const next = flat[cur + delta];
          if (next) {
            setDrawer({ kind: "track", albumIdx: next[0], trackIdx: next[1] });
          }
        } else if (
          activeTab === "catalog" &&
          drawer?.kind === "catalog" &&
          catPage.items.length > 0
        ) {
          e.preventDefault();
          const cur = catPage.items.findIndex(
            (x) =>
              x.provider === drawer.album.provider &&
              x.album_id === drawer.album.album_id,
          );
          const next = catPage.items[cur + delta];
          if (next) {
            setDrawer({ kind: "catalog", album: next });
          }
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [drawer, activeTab, state?.plan, catPage.items]);

  const refreshState = useCallback(async (msg?: string) => {
    try {
      const next = await fetchUiState();
      setState(next);
      if (msg) setBanner({ text: msg });
    } catch (err) {
      setBanner({
        text: `读取状态失败: ${err instanceof Error ? err.message : String(err)}`,
        isError: true,
      });
    }
  }, []);

  const refreshCatalog = useCallback(async () => {
    try {
      const res = await fetchCatalogPage({
        provider: catProvider,
        q: debouncedKw,
        limit: 50,
        offset: catOffset,
      });
      setCatPage(res);
    } catch {
      // Preserve current rows smoothly on transient error
    }
  }, [catProvider, debouncedKw, catOffset]);

  const refreshAliases = useCallback(async () => {
    try {
      const res = await fetchAliasesPage({
        provider: aliasProvider,
        q: debouncedKw,
        limit: 50,
        offset: aliasOffset,
      });
      setAliasPage(res);
    } catch {
      if (state?.circle_aliases) {
        setAliasPage({
          total: state.circle_aliases.length,
          limit: 50,
          offset: 0,
          items: state.circle_aliases,
        });
      }
    }
  }, [aliasProvider, debouncedKw, aliasOffset, state?.circle_aliases]);

  useEffect(() => {
    void refreshState();
  }, [refreshState]);

  useEffect(() => {
    if (activeTab === "catalog") {
      void refreshCatalog();
    } else if (activeTab === "aliases") {
      void refreshAliases();
    }
  }, [activeTab, refreshCatalog, refreshAliases]);

  useEffect(() => {
    if (!autoRefresh || busyAction) return;
    const id = window.setInterval(() => {
      void refreshState();
      if (activeTab === "catalog") void refreshCatalog();
    }, 5000);
    return () => window.clearInterval(id);
  }, [autoRefresh, busyAction, activeTab, refreshState, refreshCatalog]);

  async function handleRebuildPlan() {
    setBusyAction("plan");
    setBanner({ text: "正在扫描抓轨目录并匹配曲库元数据..." });
    try {
      const p = await rebuildPlan();
      await refreshState(
        `计划已更新: ${p.summary.total_albums} 碟 / ${p.summary.total_tracks} 轨 · 原曲命中 ${p.summary.original_lineage_tracks} 首`,
      );
    } catch (err) {
      setBanner({
        text: `刷新计划失败: ${err instanceof Error ? err.message : String(err)}`,
        isError: true,
      });
    } finally {
      setBusyAction(null);
    }
  }

  async function handleApply() {
    setBusyAction("apply");
    setBanner({ text: "正在执行 ffmpeg 无损切分与原曲标签写入..." });
    try {
      const rep = await executeApply();
      await refreshState(
        `归档完成: 新写入 ${rep.written_tracks} 轨 · 重复跳过 ${rep.duplicates} 轨 · 断点恢复 ${rep.resumed_from_checkpoint} 碟`,
      );
    } catch (err) {
      setBanner({
        text: `归档失败: ${err instanceof Error ? err.message : String(err)}`,
        isError: true,
      });
    } finally {
      setBusyAction(null);
    }
  }

  async function handleIncrementalSync() {
    setBusyAction("sync");
    try {
      const res = await triggerIncrementalSync();
      const msg =
        res.status === "already_running"
          ? "后台增量同步正在运行中"
          : "已启动后台水位线增量同步";
      await refreshState(msg);
    } catch (err) {
      setBanner({
        text: `启动增量同步失败: ${err instanceof Error ? err.message : String(err)}`,
        isError: true,
      });
    } finally {
      setBusyAction(null);
    }
  }

  const cs = state?.catalog_summary ?? {
    total_albums: 0,
    total_tracks: 0,
    total_original_songs: 0,
    total_circle_aliases: 0,
    circle_non_empty_pct: 0,
    catalog_no_non_empty_pct: 0,
    release_date_non_empty_pct: 0,
    cover_non_empty_pct: 0,
    avg_tracks_per_album: 0,
    tracks_with_lineage: 0,
    lineage_pct: 0,
  };
  const totalPlannedTracks = state?.plan?.summary.total_tracks ?? 0;
  const archivedTracks = state?.archived_track_count ?? 0;

  const selectedTrackKey =
    drawer?.kind === "track" ? `${drawer.albumIdx}:${drawer.trackIdx}` : null;
  const selectedCatalogKey =
    drawer?.kind === "catalog"
      ? `${drawer.album.provider}:${drawer.album.album_id}`
      : null;

  function switchTab(next: ActiveTab) {
    setActiveTab(next);
    if (
      (next === "aliases" || next === "settings") &&
      drawer !== null
    ) {
      setDrawer(null);
    }
  }

  return (
    <div className="layout">
      <header className="topbar">
        <div className="brand">
          doujin-music-archiver<span>同人音軌</span>
        </div>

        <nav className="nav-tabs">
          <button
            type="button"
            className={`nav-btn ${activeTab === "archive" ? "active" : ""}`}
            onClick={() => switchTab("archive")}
          >
            抓轨归档 ({archivedTracks}/{totalPlannedTracks})
          </button>
          <button
            type="button"
            className={`nav-btn ${activeTab === "catalog" ? "active" : ""}`}
            onClick={() => switchTab("catalog")}
          >
            全量曲库 ({cs.total_albums.toLocaleString()})
          </button>
          <button
            type="button"
            className={`nav-btn ${activeTab === "aliases" ? "active" : ""}`}
            onClick={() => switchTab("aliases")}
          >
            社团别名 ({cs.total_circle_aliases.toLocaleString()})
          </button>
          <button
            type="button"
            className={`nav-btn ${activeTab === "settings" ? "active" : ""}`}
            onClick={() => switchTab("settings")}
          >
            设置与断点
          </button>
        </nav>

        <div className="search-box">
          <input
            ref={searchRef}
            value={keyword}
            onChange={(e) => setKeyword(e.target.value)}
            placeholder="检索专辑 / 曲目 / 原曲 / 社团 / 盘号..."
          />
          {keyword ? (
            <button
              type="button"
              className="search-clear"
              onClick={() => setKeyword("")}
              title="清空检索"
            >
              ✕
            </button>
          ) : (
            <span className="search-kbd">/</span>
          )}
        </div>

        <div className="topbar-right">
          <label
            className="muted auto-refresh-toggle"
            style={{
              display: "inline-flex",
              alignItems: "center",
              gap: 4,
              cursor: "pointer",
            }}
          >
            <input
              type="checkbox"
              checked={autoRefresh}
              onChange={(e) => setAutoRefresh(e.target.checked)}
            />
            自动刷新
          </label>

          <button
            type="button"
            className="btn"
            disabled={busyAction !== null || state?.sync_running === true}
            onClick={handleIncrementalSync}
          >
            {state?.sync_running ? "同步中..." : "增量同步"}
          </button>

          <button
            type="button"
            className="btn"
            disabled={busyAction !== null}
            onClick={handleRebuildPlan}
          >
            {busyAction === "plan" ? "扫描中..." : "刷新计划"}
          </button>

          <button
            type="button"
            className="btn primary"
            disabled={busyAction !== null || totalPlannedTracks === 0}
            onClick={handleApply}
          >
            {busyAction === "apply" ? "执行中..." : "执行归档"}
          </button>
        </div>
      </header>

      {banner && (
        <div className={`task-bar ${banner.isError ? "error" : ""}`}>
          <span>{banner.text}</span>
          <button
            type="button"
            className="btn-xs"
            onClick={() => setBanner(null)}
          >
            关闭
          </button>
        </div>
      )}

      <div className="workspace">
        <main className="main-pane">
          {activeTab === "archive" && (
            <ArchiveTracksView
              plan={state?.plan ?? null}
              trackExists={state?.track_exists ?? {}}
              coverExists={state?.cover_exists ?? {}}
              keyword={debouncedKw}
              selectedKey={selectedTrackKey}
              onSelectTrack={(albumIdx, trackIdx) =>
                setDrawer({ kind: "track", albumIdx, trackIdx })
              }
              onGoSettings={() => switchTab("settings")}
            />
          )}

          {activeTab === "catalog" && (
            <CatalogView
              summary={cs}
              syncCursors={state?.sync_cursors ?? []}
              page={catPage}
              provider={catProvider}
              selectedAlbumKey={selectedCatalogKey}
              onProviderChange={(p) => {
                setCatProvider(p);
                setCatOffset(0);
              }}
              onPageChange={(off) => setCatOffset(off)}
              onSelectAlbum={(album) => setDrawer({ kind: "catalog", album })}
            />
          )}

          {activeTab === "aliases" && (
            <AliasesView
              page={aliasPage}
              provider={aliasProvider}
              onProviderChange={(p) => {
                setAliasProvider(p);
                setAliasOffset(0);
              }}
              onPageChange={(off) => setAliasOffset(off)}
              onPinAlias={async (canonical, aliases) => {
                await saveCircleAlias(canonical, aliases);
                await refreshAliases();
                await refreshState(`已钉选社团标准名: ${canonical}`);
              }}
            />
          )}

          {activeTab === "settings" && (
            <CheckpointsView
              state={state}
              keyword={debouncedKw}
              onTriggerSync={handleIncrementalSync}
              onSaveConfig={async (cfg: {
                source_root: string;
                target_root: string;
                output_format: OutputAudioFormat;
                providers: ProviderKind[];
                offline: boolean;
                rebuild_plan: boolean;
              }) => {
                try {
                  const res = await updateServerConfig(cfg);
                  await refreshState(
                    res.plan
                      ? `配置已保存并生成计划 (${res.plan.summary.total_albums} 碟 / ${res.plan.summary.total_tracks} 轨)`
                      : "配置已保存",
                  );
                } catch (err) {
                  setBanner({
                    text: `配置保存失败: ${err instanceof Error ? err.message : String(err)}`,
                    isError: true,
                  });
                }
              }}
            />
          )}
        </main>

        <RightDrawer
          selection={drawer}
          state={state}
          onClose={() => setDrawer(null)}
          onSelectTrack={(albumIdx, trackIdx) =>
            setDrawer({ kind: "track", albumIdx, trackIdx })
          }
          onPinAliasAndReplan={async (canonical, alias) => {
            await saveCircleAlias(canonical, [alias]);
            await rebuildPlan();
            await refreshState(`已将「${alias}」归一至「${canonical}」并更新计划`);
          }}
          onFilterByCircle={(circle) => {
            setActiveTab("catalog");
            setKeyword(circle);
          }}
        />
      </div>
    </div>
  );
}
