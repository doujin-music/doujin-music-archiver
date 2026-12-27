import { useEffect, useMemo, useState } from "react";
import type { ReactElement } from "react";
import { createPortal } from "react-dom";
import { CATALOG_ONLY, fetchCatalogPage, formatEta } from "../api";
import { creditLabel, providerLabel } from "../credits";
import { textLanguage } from "../language";
import { catalogChoices } from "../search";
import { albumTimeline } from "../timeline";
import type { CreditChoices } from "../search";
import type {
  CatalogAlbumRow,
  CatalogSearchMatch,
  CatalogSort,
  CatalogSummary,
  TimelineSource,
  PagedResponse,
  SyncCursorRecord,
} from "../types";
import {
  AlbumCard,
  TimelineLink,
  type CreditFilterProps,
  CreditInputs,
  EmptyState,
  PageHeading,
  Pagination,
  SourceFilter,
  type ViewOptions,
} from "../components/LibraryControls";
import { ActionButton } from "../components/MotionControls";

interface Props extends ViewOptions, CreditFilterProps {
  keyword: string;
  loading?: boolean;
  loadError?: ReactElement | null;
  summary?: CatalogSummary;
  syncCursors: SyncCursorRecord[];
  page: PagedResponse<CatalogAlbumRow>;
  provider: string;
  sort: CatalogSort;
  selectedAlbumKey: string | null;
  onProviderChange: (provider: string) => void;
  onSortChange: (sort: CatalogSort) => void;
  onPageChange: (nextOffset: number) => void;
  onSelectAlbum: (album: CatalogAlbumRow, origin?: HTMLElement) => void;
  onSelectTimeline: (source: TimelineSource) => void;
  /** Clear keyword, credits, and provider together (phone filter chips). */
  onClearFilters: () => void;
}

const SORT_OPTIONS: readonly { value: CatalogSort; label: string }[] = [
  { value: "", label: "默认排序" },
  { value: "release_desc", label: "最新发行" },
  { value: "release_asc", label: "最早发行" },
];

const MATCH_LABELS: Record<CatalogSearchMatch["field"], string> = {
  title: "专辑",
  catalog_number: "盘号",
  circle: "社团",
  album_artist: "专辑艺术家",
  event: "展会",
  track: "曲目",
  artist: "作者",
  original_title: "原曲",
  original_artist: "原作者",
  original_work: "原作",
};

const SEARCH_HINT_DELAY_MS = 1500;
const PRESET_TIMEOUT_MS = 10000;

function SearchHint(): ReactElement | null {
  const [visible, setVisible] = useState(false);
  useEffect(() => {
    const timer = window.setTimeout(
      () => setVisible(true),
      SEARCH_HINT_DELAY_MS,
    );
    return () => window.clearTimeout(timer);
  }, []);
  if (!visible) return null;
  return createPortal(
    <p className="search-hint" role="status">
      少女加载中<span aria-hidden="true">。。。</span>
    </p>,
    document.body,
  );
}

// Recent imports can fill a whole page without a single circle. Sample
// TouhouDB once on demand, using the cheap unfiltered browse endpoint.
function useCreditPresets(enabled: boolean): CreditChoices | null {
  const [presets, setPresets] = useState<CreditChoices | null>(null);
  useEffect(() => {
    if (!enabled) return;
    const request = new AbortController();
    const params = {
      provider: "touhoudb",
      q: "",
      circle: "",
      artist: "",
      limit: 50,
      offset: 0,
    };
    const timer = window.setTimeout(() => {
      request.abort();
      console.warn("补充曲库候选超时");
    }, PRESET_TIMEOUT_MS);
    fetchCatalogPage(params, request.signal)
      .then((page) => setPresets(catalogChoices(page.items)))
      .catch((error: unknown) => {
        if (!request.signal.aborted) console.warn("无法补充曲库候选", error);
      })
      .finally(() => window.clearTimeout(timer));
    return () => {
      window.clearTimeout(timer);
      request.abort();
    };
  }, [enabled]);
  return presets;
}

function matchPreview(album: CatalogAlbumRow): ReactElement | null {
  const match = album.search_match;
  if (!match) return null;
  const { field, value, track, track_count: count, approximate } = match;
  const creator = album.circle || album.album_artist;
  const visible = [album.title, album.catalog_number, creator];
  if (!approximate && !track && visible.includes(value)) return null;

  const roles =
    field === "album_artist"
      ? album.credits
          ?.filter((credit) => credit.name === value)
          .map(creditLabel)
      : undefined;
  const reason =
    (roles?.length ? [...new Set(roles)].join(" / ") : MATCH_LABELS[field]) +
    " " +
    value;
  const summary = track
    ? `${track.disc_number}-${String(track.track_number).padStart(2, "0")} · ${track.title}`
    : reason;
  const showDetail =
    track && (field !== "track" || (approximate && track.title !== value));
  return (
    <span className="catalog-match">
      {approximate && <span className="catalog-match-label">近似匹配</span>}
      <span className="catalog-match-line">
        <span title={summary} lang={textLanguage(summary)}>
          {summary}
        </span>
        {count > 1 && <span>另有 {count - 1} 首</span>}
      </span>
      {showDetail && (
        <span
          className="catalog-match-detail"
          title={reason}
          lang={textLanguage(value)}
        >
          {reason}
        </span>
      )}
    </span>
  );
}

/** Displays the local catalog alongside optional sync statistics. */
export function CatalogView({
  viewMode,
  onViewModeChange,
  keyword,
  loading,
  loadError,
  credits,
  onCreditsChange,
  summary,
  syncCursors,
  page,
  provider,
  sort,
  selectedAlbumKey,
  onProviderChange,
  onSortChange,
  onPageChange,
  onSelectAlbum,
  onSelectTimeline,
  onClearFilters,
}: Props) {
  const hasRunningCursor = syncCursors.some(
    (c) => c.status === "running" || c.status === "downloading_archive",
  );
  const [showSync, setShowSync] = useState<boolean | null>(null);
  const expanded = showSync ?? hasRunningCursor;
  const failed = Boolean(loadError) && page.items.length === 0;
  const count = loading ? "搜索中…" : page.total.toLocaleString() + " 张专辑";
  const scoped = Boolean(keyword.trim() || provider);
  const hasCircle = Boolean(credits.circle.trim());
  const hasArtist = Boolean(credits.artist.trim());
  const filtered = scoped || hasCircle || hasArtist;
  const [requestedPresets, setRequestedPresets] = useState(false);
  const presets = useCreditPresets(requestedPresets);
  const choices = useMemo(() => {
    const current = catalogChoices(page.items);
    if (scoped || !presets) return current;
    return {
      circle: hasArtist
        ? current.circle
        : [...current.circle, ...presets.circle],
      artist: hasCircle
        ? current.artist
        : [...current.artist, ...presets.artist],
    };
  }, [page.items, scoped, presets, hasCircle, hasArtist]);
  const mobileCount = loading
    ? "搜索中…"
    : "共 " +
      page.total.toLocaleString() +
      " 张 · " +
      (provider ? providerLabel(provider) : "全部");
  const activeFilters: { label: string; clear: () => void }[] = [];
  if (provider) {
    activeFilters.push({
      label: "来源: " + providerLabel(provider),
      clear: () => onProviderChange(""),
    });
  }
  if (hasCircle) {
    activeFilters.push({
      label: "社团: " + credits.circle.trim(),
      clear: () => onCreditsChange({ ...credits, circle: "" }),
    });
  }
  if (hasArtist) {
    activeFilters.push({
      label: "作者: " + credits.artist.trim(),
      clear: () => onCreditsChange({ ...credits, artist: "" }),
    });
  }
  const sortSelect = (className: string) => (
    <select
      aria-label="作品排序"
      className={className}
      value={sort}
      onChange={(event) => {
        const selected = SORT_OPTIONS[event.currentTarget.selectedIndex];
        if (selected) onSortChange(selected.value);
      }}
    >
      {SORT_OPTIONS.map(({ value, label }) => (
        <option key={value} value={value}>
          {label}
        </option>
      ))}
    </select>
  );

  return (
    <div className="catalog-layout">
      <PageHeading
        title="全量曲库"
        count={failed ? "" : count}
        mobileCount={failed ? "" : mobileCount}
        view={{ viewMode, onViewModeChange }}
      >
        {sortSelect("sort-select sort-select-mobile")}
      </PageHeading>
      <div className="filter-strip">
        <SourceFilter value={provider} onChange={onProviderChange} />
        {sortSelect("sort-select sort-select-desktop")}
        <CreditInputs
          credits={credits}
          artistLabel="作者"
          choices={choices}
          loading={loading}
          onFocus={() => {
            if (!filtered) setRequestedPresets(true);
          }}
          onCreditsChange={onCreditsChange}
        />
        <ActionButton
          type="button"
          className="filter-clear"
          onClick={onClearFilters}
        >
          清空
        </ActionButton>
        {!CATALOG_ONLY && (
          <ActionButton
            type="button"
            disabled={!summary}
            aria-expanded={expanded}
            className={
              expanded ? "catalog-stats-toggle active" : "catalog-stats-toggle"
            }
            onClick={() => setShowSync(!expanded)}
          >
            曲库统计与同步{hasRunningCursor ? " · 同步中" : ""}
          </ActionButton>
        )}
      </div>
      {activeFilters.length > 0 && (
        <div className="active-filters">
          {activeFilters.map(({ label, clear }) => (
            <button
              type="button"
              key={label}
              className="active-filter-tag"
              aria-label={"移除筛选 " + label}
              onClick={clear}
            >
              {label} <span aria-hidden="true">×</span>
            </button>
          ))}
        </div>
      )}
      {expanded && summary && (
        <div className="catalog-stats">
          <div className="kpis">
            <span className="kpi ok">
              全库 <b>{summary.total_albums.toLocaleString()}</b> 碟
            </span>
            <span className="kpi">
              社团率 <b>{summary.circle_non_empty_pct}%</b>
            </span>
            <span className="kpi">
              盘号率 <b>{summary.catalog_no_non_empty_pct}%</b>
            </span>
            <span className="kpi">
              日期率 <b>{summary.release_date_non_empty_pct}%</b>
            </span>
            <span className="kpi">
              封面率 <b>{summary.cover_non_empty_pct}%</b>
            </span>
            <span className="kpi">
              平均轨数 <b>{summary.avg_tracks_per_album}</b>
            </span>
            <span className="kpi">
              原曲溯源{" "}
              <b>
                {summary.tracks_with_lineage.toLocaleString()} (
                {summary.lineage_pct}%)
              </b>
            </span>
          </div>

          {syncCursors.length > 0 && (
            <div className="table-wrap">
              <table className="compact-table sync-table">
                <thead>
                  <tr>
                    <th style={{ width: "20%" }}>采集分片任务</th>
                    <th style={{ width: 92 }}>状态</th>
                    <th style={{ width: "22%" }}>当前进度 (游标 / 总数)</th>
                    <th style={{ width: "11%" }}>已入库</th>
                    <th style={{ width: "11%" }}>重复跳过</th>
                    <th style={{ width: 72 }}>失败页</th>
                    <th style={{ width: 88 }}>速度</th>
                    <th style={{ width: 116 }}>预计剩余 (ETA)</th>
                  </tr>
                </thead>
                <tbody>
                  {syncCursors.map((c) => {
                    const tot = c.total_count ?? 0;
                    const pct =
                      tot > 0
                        ? `${Math.min(100, (c.next_offset / tot) * 100).toFixed(1)}%`
                        : "—";
                    const badgeCls =
                      c.status === "completed"
                        ? "tag-ok"
                        : c.status === "running" ||
                            c.status === "downloading_archive"
                          ? "tag-info"
                          : "tag-warn";
                    return (
                      <tr
                        key={c.task_key}
                        title={c.last_error ? `最近异常: ${c.last_error}` : ""}
                        style={{ cursor: "default" }}
                      >
                        <td className="mono" style={{ fontWeight: 600 }}>
                          {c.task_key}
                        </td>
                        <td>
                          <span className={`tag ${badgeCls}`}>{c.status}</span>
                        </td>
                        <td className="mono">
                          {c.next_offset.toLocaleString()} /{" "}
                          {tot ? tot.toLocaleString() : "?"} ({pct})
                        </td>
                        <td>{c.inserted_items.toLocaleString()}</td>
                        <td>{c.duplicate_items.toLocaleString()}</td>
                        <td>{c.failed_pages}</td>
                        <td className="mono">
                          {c.speed_per_sec ? `${c.speed_per_sec}/s` : "—"}
                        </td>
                        <td className="mono">{formatEta(c.eta_seconds)}</td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}
        </div>
      )}

      {loadError}
      {loading && filtered && <SearchHint />}
      {loading || failed ? null : page.items.length === 0 ? (
        <EmptyState
          title={filtered ? "暂无匹配专辑" : "曲库为空"}
          hint={
            filtered
              ? "试试其他关键词，或调整数据源、社团和作者筛选。"
              : "可通过顶部的增量同步更新本地曲库。"
          }
        />
      ) : viewMode === "table" ? (
        <div className="table-wrap">
          <table
            className="compact-table catalog-table"
            data-sort={sort || undefined}
          >
            <thead>
              <tr>
                <th style={{ width: 104 }}>数据源</th>
                <th style={{ width: 108 }}>盘号</th>
                <th>专辑名称</th>
                <th style={{ width: "22%" }}>社团 / 专辑艺术家</th>
                <th style={{ width: 58 }}>音轨</th>
                <th style={{ width: 108 }}>发售日期</th>
                <th style={{ width: "14%" }}>展会</th>
              </tr>
            </thead>
            <tbody>
              {page.items.map((alb) => {
                const rowKey = `${alb.provider}:${alb.album_id}`;
                const isSelected = selectedAlbumKey === rowKey;
                const timeline = albumTimeline(alb);
                const creator =
                  alb.circle || alb.album_artist || providerLabel(alb.provider);
                return (
                  <tr
                    key={rowKey}
                    className={isSelected ? "selected" : undefined}
                    onClick={() => onSelectAlbum(alb)}
                  >
                    <td>
                      <span className="tag tag-info">
                        {providerLabel(alb.provider)}
                      </span>
                    </td>
                    <td className="mono muted">{alb.catalog_number || "—"}</td>
                    <td title={alb.title}>
                      <button type="button" className="item-title">
                        <span lang={textLanguage(alb.title)}>{alb.title}</span>
                        {matchPreview(alb)}
                      </button>
                    </td>
                    <td title={creator} lang={textLanguage(creator)}>
                      {timeline ? (
                        <TimelineLink
                          name={timeline.name}
                          onOpen={() => onSelectTimeline(timeline)}
                        />
                      ) : (
                        creator
                      )}
                    </td>
                    <td className="mono">{alb.track_count}</td>
                    <td className="mono muted">{alb.release_date || "—"}</td>
                    <td
                      className="muted"
                      title={alb.event_name || ""}
                      lang={textLanguage(alb.event_name)}
                    >
                      {alb.event_name || "—"}
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      ) : (
        <div className="card-grid" data-sort={sort || undefined}>
          {page.items.map((album) => {
            const key = album.provider + ":" + album.album_id;
            const timeline = albumTimeline(album);
            return (
              <AlbumCard
                key={key}
                title={album.title}
                cover={album.cover_url}
                number={album.catalog_number}
                creator={
                  album.circle ||
                  album.album_artist ||
                  providerLabel(album.provider)
                }
                badge={
                  <span className="tag tag-info">
                    {providerLabel(album.provider)}
                  </span>
                }
                coverBadge={album.track_count + " 首"}
                date={album.release_date || (sort ? "日期未知" : null)}
                tags={[
                  album.track_count + " 轨",
                  album.event_name,
                  album.release_date || (sort ? "日期未知" : null),
                ]}
                selected={selectedAlbumKey === key}
                onOpen={(origin) => onSelectAlbum(album, origin)}
                onOpenTimeline={
                  timeline ? () => onSelectTimeline(timeline) : undefined
                }
              >
                {matchPreview(album)}
              </AlbumCard>
            );
          })}
        </div>
      )}
      {!loading && <Pagination page={page} onPageChange={onPageChange} />}
    </div>
  );
}
