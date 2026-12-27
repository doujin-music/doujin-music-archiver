import { motion, useReducedMotion } from "motion/react";
import { useCallback, useEffect, useRef, useState } from "react";
import {
  CATALOG_ONLY,
  executeApply,
  fetchAliasesPage,
  fetchCatalogPage,
  fetchUiState,
  rebuildPlan,
  saveCircleAlias,
  searchDataChanged,
  triggerIncrementalSync,
  updateServerConfig,
} from "./api";
import { AliasesView } from "./views/AliasesView";
import { ArchiveTracksView } from "./views/ArchiveTracksView";
import { CatalogView } from "./views/CatalogView";
import { CheckpointsView } from "./views/CheckpointsView";
import { Icon } from "./components/Icon";
import type { ViewOptions } from "./components/LibraryControls";
import { ActionButton } from "./components/MotionControls";
import {
  Sidebar,
  ThemeToggle,
  useDisplayFlag,
  useMobileLayout,
} from "./components/Navigation";
import { RightDrawer } from "./details/RightDrawer";
import { textLanguage } from "./language";
import type {
  ActiveTab,
  CatalogAlbumRow,
  CatalogSort,
  CircleAliasEntry,
  CreditFilters,
  DrawerSelection,
  PagedResponse,
  UiStatePayload,
} from "./types";

const EMPTY_CREDITS: CreditFilters = { circle: "", artist: "" };
const SEARCH_DELAY_MS = 180;
const STATE_REFRESH_MS = 5000;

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

const SEARCH_HINTS: Record<ActiveTab, string> = {
  archive: "搜索专辑、曲目、原曲、社团、盘号…",
  catalog: "搜索专辑、曲目、作者或厂牌",
  aliases: "搜索社团标准名、别名…",
  settings: "搜索断点、任务或目录…",
};

/** Archive console with persistent navigation and detail views. */
export function App() {
  const reduceMotion = useReducedMotion();
  const mobile = useMobileLayout();
  const [sidebarHidden, setSidebarHidden] = useDisplayFlag("sidebar-hidden");
  const [tableView, setTableView] = useDisplayFlag("table-view");
  const mainRef = useRef<HTMLElement>(null);
  const [state, setState] = useState<UiStatePayload | null>(null);
  const [selectedTab, setActiveTab] = useState<ActiveTab>("archive");
  const activeTab = CATALOG_ONLY ? "catalog" : selectedTab;
  const [keyword, setKeyword] = useState("");
  const [debouncedKw, setDebouncedKw] = useState("");
  const [isComposing, setIsComposing] = useState(false);
  const [autoRefresh, setAutoRefresh] = useState(true);
  const stateRequest = useRef<AbortController | null>(null);
  const previousState = useRef<UiStatePayload | null>(null);
  const refreshPage = useRef<(() => void) | null>(null);
  const [pageLoading, setPageLoading] = useState(false);
  const [pageError, setPageError] = useState("");

  const [archiveCredits, setArchiveCredits] = useState(EMPTY_CREDITS);
  const [catalogCredits, setCatalogCredits] = useState(EMPTY_CREDITS);
  const [appliedCredits, setAppliedCredits] = useState(EMPTY_CREDITS);
  const [catProvider, setCatProvider] = useState("");
  const [catSort, setCatSort] = useState<CatalogSort>("");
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
    mainRef.current?.scrollTo({ top: 0 });
  }, [
    activeTab,
    catOffset,
    aliasOffset,
    debouncedKw,
    appliedCredits,
    archiveCredits,
    catProvider,
    catSort,
    aliasProvider,
  ]);

  const search = useCallback((value: string, credits: CreditFilters) => {
    setDebouncedKw(value);
    setAppliedCredits(credits);
    setCatOffset(0);
    setAliasOffset(0);
  }, []);

  useEffect(() => {
    if (isComposing) return;
    if (keyword === debouncedKw && catalogCredits === appliedCredits) return;
    const timer = window.setTimeout(
      () => search(keyword, catalogCredits),
      SEARCH_DELAY_MS,
    );
    return () => window.clearTimeout(timer);
  }, [
    keyword,
    debouncedKw,
    catalogCredits,
    appliedCredits,
    isComposing,
    search,
  ]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.isComposing) return;
      const target = e.target;
      const inInput =
        target instanceof HTMLElement &&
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
          target.blur();
        } else if (drawer) {
          setDrawer(null);
        }
        return;
      }
      if (!inInput && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
        const delta = e.key === "ArrowDown" ? 1 : -1;
        if (
          activeTab === "archive" &&
          drawer?.kind === "track" &&
          state?.plan
        ) {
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

  const refreshState = useCallback(
    async (msg?: string, { aliasesChanged = false } = {}) => {
      stateRequest.current?.abort();
      const request = new AbortController();
      stateRequest.current = request;
      try {
        const next = await fetchUiState(request.signal);
        if (request.signal.aborted) return;
        const previous = previousState.current;
        previousState.current = next;
        setState(next);
        if (aliasesChanged || (previous && searchDataChanged(previous, next))) {
          refreshPage.current?.();
        }
        if (msg) setBanner({ text: msg });
      } catch (err) {
        if (request.signal.aborted) return;
        setBanner({
          text: `读取状态失败: ${err instanceof Error ? err.message : String(err)}`,
          isError: true,
        });
      } finally {
        if (stateRequest.current === request) stateRequest.current = null;
      }
    },
    [],
  );

  useEffect(() => {
    if (CATALOG_ONLY) return;
    void refreshState();
    return () => stateRequest.current?.abort();
  }, [refreshState]);

  useEffect(() => {
    if (CATALOG_ONLY || !autoRefresh || busyAction) return;
    const id = window.setInterval(() => {
      if (!stateRequest.current) void refreshState();
    }, STATE_REFRESH_MS);
    return () => window.clearInterval(id);
  }, [autoRefresh, busyAction, refreshState]);

  useEffect(() => {
    if (activeTab !== "catalog" && activeTab !== "aliases") return;
    const request = new AbortController();
    const { signal } = request;
    let running = false;
    let needsRefresh = false;

    async function fetchPage(): Promise<void> {
      if (activeTab === "catalog") {
        const page = await fetchCatalogPage(
          {
            ...appliedCredits,
            provider: catProvider,
            sort: catSort,
            q: debouncedKw,
            limit: EMPTY_CATALOG.limit,
            offset: catOffset,
          },
          signal,
        );
        if (!signal.aborted) setCatPage(page);
        return;
      }
      const page = await fetchAliasesPage(
        {
          provider: aliasProvider,
          q: debouncedKw,
          limit: EMPTY_ALIASES.limit,
          offset: aliasOffset,
        },
        signal,
      );
      if (!signal.aborted) setAliasPage(page);
    }

    async function loadPage(): Promise<void> {
      // Finish the current request before applying any sync updates.
      if (running) {
        needsRefresh = true;
        return;
      }
      running = true;
      do {
        needsRefresh = false;
        try {
          await fetchPage();
          if (!signal.aborted) setPageError("");
        } catch (err) {
          if (signal.aborted) return;
          const label = activeTab === "catalog" ? "曲库" : "社团别名";
          setPageError(
            `读取${label}失败，${err instanceof Error ? err.message : String(err)}`,
          );
        }
        if (!signal.aborted) setPageLoading(false);
      } while (needsRefresh && !signal.aborted);
      running = false;
    }

    if (activeTab === "catalog") {
      setDrawer((current) => (current?.kind === "catalog" ? null : current));
      setCatPage(EMPTY_CATALOG);
    } else {
      setAliasPage(EMPTY_ALIASES);
    }
    refreshPage.current = () => void loadPage();
    setPageError("");
    setPageLoading(true);
    void loadPage();
    return () => {
      refreshPage.current = null;
      request.abort();
    };
  }, [
    activeTab,
    catProvider,
    catSort,
    aliasProvider,
    catOffset,
    aliasOffset,
    debouncedKw,
    appliedCredits,
  ]);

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

  const totalPlannedTracks = state?.plan?.summary.total_tracks ?? 0;
  const archivedTracks = state?.archived_track_count ?? 0;

  const selectedTrackKey =
    drawer?.kind === "track" ? `${drawer.albumIdx}:${drawer.trackIdx}` : null;
  const selectedCatalogKey =
    drawer?.kind === "catalog"
      ? `${drawer.album.provider}:${drawer.album.album_id}`
      : null;

  const sidebarLabel = sidebarHidden ? "展开侧边栏" : "收起侧边栏";
  const loadError = pageError ? (
    <div className="task-bar" role="alert">
      <span>{pageError}</span>
      <ActionButton
        type="button"
        onClick={() => {
          setPageError("");
          setPageLoading(true);
          refreshPage.current?.();
        }}
      >
        重试
      </ActionButton>
    </div>
  ) : null;
  const viewOptions: ViewOptions = {
    viewMode: tableView ? "table" : "grid",
    onViewModeChange: (mode) => setTableView(mode === "table"),
  };

  function selectTrack(albumIdx: number, trackIdx: number) {
    setDrawer({ kind: "track", albumIdx, trackIdx });
  }

  function switchTab(next: ActiveTab) {
    setActiveTab(next);
    setIsComposing(false);
    setDrawer(null);
  }

  function submitSearch(): void {
    const firstPage =
      activeTab === "catalog" ? catOffset === 0 : aliasOffset === 0;
    const unchanged =
      keyword === debouncedKw && catalogCredits === appliedCredits;
    if (firstPage && unchanged && !pageLoading) refreshPage.current?.();
    search(keyword, catalogCredits);
    setDrawer(null);
  }

  function clearCatalogFilters(): void {
    setKeyword("");
    setCatalogCredits(EMPTY_CREDITS);
    setCatProvider("");
    search("", EMPTY_CREDITS);
    setDrawer(null);
  }

  function showCredit(field: keyof CreditFilters, name: string): void {
    const inCatalog = activeTab === "catalog";
    const credits = {
      ...(inCatalog ? catalogCredits : EMPTY_CREDITS),
      [field]: name.trim(),
    };
    const nextKeyword = inCatalog ? keyword : "";
    switchTab("catalog");
    if (!inCatalog) setCatProvider("");
    setCatalogCredits(credits);
    setKeyword(nextKeyword);
    search(nextKeyword, credits);
  }

  return (
    <div
      className="layout"
      onClick={(event) => {
        const target = event.target;
        if (
          drawer &&
          target instanceof Element &&
          !target.closest(
            ".drawer, .search-box, button, input, select, a, label, summary, tr",
          )
        ) {
          setDrawer(null);
        }
      }}
    >
      {!CATALOG_ONLY && (
        <Sidebar
          activeTab={activeTab}
          hidden={sidebarHidden}
          onNavigate={switchTab}
        />
      )}
      <div className="workspace">
        <main
          ref={mainRef}
          className="main-pane"
          onCompositionStart={() => setIsComposing(true)}
          onCompositionEnd={() => setIsComposing(false)}
        >
          <header className="topbar">
            {!CATALOG_ONLY && (
              <ActionButton
                type="button"
                className="icon-button topbar-menu"
                aria-label={sidebarLabel}
                title={sidebarLabel}
                aria-controls="library-sidebar"
                aria-expanded={!sidebarHidden}
                onClick={() => setSidebarHidden(!sidebarHidden)}
              >
                <Icon name="menu" />
              </ActionButton>
            )}
            <form
              className="search-box"
              role="search"
              onSubmit={(event) => {
                event.preventDefault();
                if (!isComposing) submitSearch();
              }}
            >
              <Icon name="search" />
              <input
                ref={searchRef}
                lang={textLanguage(keyword)}
                value={keyword}
                onChange={(event) => setKeyword(event.target.value)}
                placeholder={
                  mobile && activeTab === "catalog"
                    ? "专辑、曲目、原曲…"
                    : SEARCH_HINTS[activeTab]
                }
                aria-label="搜索"
                autoComplete="off"
                aria-keyshortcuts="/ Control+k Meta+k"
              />
              {keyword && (
                <ActionButton
                  type="button"
                  className="icon-button"
                  title="清除搜索"
                  aria-label="清除搜索"
                  onClick={() => {
                    setKeyword("");
                    search("", catalogCredits);
                    searchRef.current?.focus();
                  }}
                >
                  <Icon name="close" />
                </ActionButton>
              )}
              <ActionButton type="submit" className="search-submit">
                搜索
              </ActionButton>
            </form>
            <div className="topbar-actions">
              {!CATALOG_ONLY && (
                <>
                  <ActionButton
                    type="button"
                    className="tool"
                    aria-label="增量同步"
                    title="增量同步"
                    disabled={busyAction !== null || state?.sync_running}
                    onClick={handleIncrementalSync}
                  >
                    <Icon name="sync" />
                    <span>{state?.sync_running ? "同步中…" : "增量同步"}</span>
                  </ActionButton>
                  <ActionButton
                    type="button"
                    className="tool"
                    aria-label="刷新计划"
                    title="刷新计划"
                    disabled={busyAction !== null}
                    onClick={handleRebuildPlan}
                  >
                    <Icon name="refresh" />
                    <span>
                      {busyAction === "plan" ? "扫描中…" : "刷新计划"}
                    </span>
                  </ActionButton>
                  <ActionButton
                    type="button"
                    className="primary tool"
                    aria-label="执行归档"
                    title="执行归档"
                    disabled={busyAction !== null || totalPlannedTracks === 0}
                    onClick={handleApply}
                  >
                    <Icon name="archive" />
                    <span>
                      {busyAction === "apply" ? "执行中…" : "执行归档"}
                    </span>
                  </ActionButton>
                  <ActionButton
                    type="button"
                    className="icon-button"
                    aria-pressed={autoRefresh}
                    title="自动刷新（每 5 秒）"
                    aria-label="自动刷新"
                    onClick={() => setAutoRefresh(!autoRefresh)}
                  >
                    <Icon name="timer" />
                  </ActionButton>
                </>
              )}
              <ThemeToggle />
            </div>
          </header>
          {banner && (
            <div
              className="task-bar"
              role={banner.isError ? "alert" : "status"}
            >
              <span>{banner.text}</span>
              <ActionButton
                type="button"
                className="icon-button"
                aria-label="关闭提示"
                onClick={() => setBanner(null)}
              >
                <Icon name="close" />
              </ActionButton>
            </div>
          )}
          <motion.div
            className="page-content"
            initial={reduceMotion ? false : { opacity: 0.5, y: 6 }}
            animate={{ opacity: 1, y: 0 }}
            key={activeTab}
            onKeyDown={(event) => {
              if (
                activeTab !== "catalog" ||
                event.key !== "Enter" ||
                isComposing ||
                event.nativeEvent.isComposing
              ) {
                return;
              }
              const target = event.target;
              if (
                target instanceof HTMLInputElement &&
                target.closest(".credit-inputs")
              ) {
                event.preventDefault();
                submitSearch();
              }
            }}
          >
            {activeTab === "archive" && (
              <ArchiveTracksView
                {...viewOptions}
                credits={archiveCredits}
                onCreditsChange={setArchiveCredits}
                archivedCount={archivedTracks}
                plan={state?.plan ?? null}
                trackExists={state?.track_exists ?? {}}
                coverExists={state?.cover_exists ?? {}}
                keyword={debouncedKw}
                selectedKey={selectedTrackKey}
                onSelectTrack={selectTrack}
                onGoSettings={() => switchTab("settings")}
              />
            )}

            {activeTab === "catalog" && (
              <CatalogView
                {...viewOptions}
                credits={catalogCredits}
                onCreditsChange={setCatalogCredits}
                keyword={debouncedKw}
                summary={state?.catalog_summary}
                syncCursors={state?.sync_cursors ?? []}
                page={catPage}
                loading={pageLoading}
                loadError={loadError}
                provider={catProvider}
                sort={catSort}
                selectedAlbumKey={selectedCatalogKey}
                onSortChange={(sort) => {
                  setCatSort(sort);
                  setCatOffset(0);
                }}
                onProviderChange={(p) => {
                  setCatProvider(p);
                  setCatOffset(0);
                }}
                onPageChange={setCatOffset}
                onClearFilters={clearCatalogFilters}
                onSelectAlbum={(album, origin) =>
                  setDrawer({ kind: "catalog", album, origin })
                }
                onSelectTimeline={(source) =>
                  setDrawer({ kind: "timeline", source })
                }
              />
            )}

            {activeTab === "aliases" && (
              <AliasesView
                page={aliasPage}
                loading={pageLoading}
                loadError={loadError}
                provider={aliasProvider}
                onProviderChange={(p) => {
                  setAliasProvider(p);
                  setAliasOffset(0);
                }}
                onPageChange={setAliasOffset}
                onPinAlias={async (canonical, aliases) => {
                  await saveCircleAlias(canonical, aliases);
                  await refreshState(`已钉选社团标准名: ${canonical}`, {
                    aliasesChanged: true,
                  });
                }}
              />
            )}

            {activeTab === "settings" && (
              <CheckpointsView
                state={state}
                keyword={debouncedKw}
                onTriggerSync={handleIncrementalSync}
                onSaveConfig={async (cfg) => {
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
          </motion.div>
        </main>

        <RightDrawer
          selection={drawer}
          state={state}
          onClose={() => setDrawer(null)}
          onSelectTrack={selectTrack}
          onPinAliasAndReplan={async (canonical, alias) => {
            await saveCircleAlias(canonical, [alias]);
            await rebuildPlan();
            await refreshState(
              `已将「${alias}」归一至「${canonical}」并更新计划`,
              { aliasesChanged: true },
            );
          }}
          onFilterByCircle={(circle) => showCredit("circle", circle)}
          onFilterByArtist={(artist) => showCredit("artist", artist)}
        />
      </div>
    </div>
  );
}
