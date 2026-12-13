import { useState } from "react";
import { formatEta } from "../api";
import type {
  CatalogAlbumRow,
  CatalogSummary,
  PagedResponse,
  SyncCursorRecord,
  ViewMode,
} from "../types";

interface Props {
  summary: CatalogSummary;
  syncCursors: SyncCursorRecord[];
  page: PagedResponse<CatalogAlbumRow>;
  provider: string;
  selectedAlbumKey: string | null;
  onProviderChange: (provider: string) => void;
  onPageChange: (nextOffset: number) => void;
  onSelectAlbum: (album: CatalogAlbumRow) => void;
}

export function CatalogView({
  summary,
  syncCursors,
  page,
  provider,
  selectedAlbumKey,
  onProviderChange,
  onPageChange,
  onSelectAlbum,
}: Props) {
  const hasRunningCursor = syncCursors.some(
    (c) => c.status === "running" || c.status === "downloading_archive",
  );
  const [showSync, setShowSync] = useState<boolean>(false);
  const [viewMode, setViewMode] = useState<ViewMode>("table");

  const currentPage = Math.floor(page.offset / page.limit) + 1;
  const totalPages = Math.max(1, Math.ceil(page.total / page.limit));

  return (
    <div className="pane-fade">
      <div className="filter-strip">
        <select
          className="ctrl-select"
          value={provider}
          onChange={(e) => onProviderChange(e.target.value)}
          style={{ width: 122 }}
        >
          <option value="">全部数据源</option>
          <option value="touhoudb">TouhouDB</option>
          <option value="vocadb">VocaDB</option>
          <option value="utaitedb">UtaiteDB</option>
          <option value="bangumi">Bangumi</option>
        </select>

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
            均轨/碟 <b>{summary.avg_tracks_per_album}</b>
          </span>
          <span className="kpi">
            原曲溯源{" "}
            <b>
              {summary.tracks_with_lineage.toLocaleString()} (
              {summary.lineage_pct}%)
            </b>
          </span>
        </div>

        <div className="filter-right">
          <button
            type="button"
            className={`btn ${showSync || hasRunningCursor ? "active" : ""}`}
            onClick={() => setShowSync((v) => !v)}
          >
            采集分片 ({syncCursors.length}){hasRunningCursor ? " · 同步中" : ""}
          </button>
          <span className="muted">共 {page.total.toLocaleString()} 张</span>
          <button
            type="button"
            className={`btn ${viewMode === "table" ? "active" : ""}`}
            onClick={() => setViewMode("table")}
          >
            紧凑表格
          </button>
          <button
            type="button"
            className={`btn ${viewMode === "grid" ? "active" : ""}`}
            onClick={() => setViewMode("grid")}
          >
            封面网格
          </button>
        </div>
      </div>

      {(showSync || hasRunningCursor) && syncCursors.length > 0 && (
        <div className="table-wrap">
          <table className="compact-table">
            <thead>
              <tr>
                <th style={{ width: "20%" }}>采集分片任务</th>
                <th style={{ width: 92 }}>状态</th>
                <th style={{ width: "22%" }}>当前进度 (游标 / 总数)</th>
                <th style={{ width: "11%" }}>已入库</th>
                <th style={{ width: "11%" }}>重复跳过</th>
                <th style={{ width: 72 }}>失败页</th>
                <th style={{ width: 88 }}>速度</th>
                <th style={{ width: 96 }}>预计剩余 (ETA)</th>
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

      {viewMode === "table" ? (
        <div className="table-wrap">
          <table className="compact-table catalog-table">
            <thead>
              <tr>
                <th style={{ width: 78 }}>数据源</th>
                <th style={{ width: 108 }}>盘号</th>
                <th>专辑名称</th>
                <th style={{ width: "22%" }}>社团 / 厂牌</th>
                <th style={{ width: 58 }}>音轨</th>
                <th style={{ width: 92 }}>发售日期</th>
                <th style={{ width: "14%" }}>展会</th>
              </tr>
            </thead>
            <tbody>
              {page.items.length === 0 ? (
                <tr>
                  <td
                    colSpan={7}
                    className="muted"
                    style={{ textAlign: "center", padding: "22px 0" }}
                  >
                    当前筛选无结果
                  </td>
                </tr>
              ) : (
                page.items.map((alb) => {
                  const rowKey = `${alb.provider}:${alb.album_id}`;
                  const isSelected = selectedAlbumKey === rowKey;
                  return (
                    <tr
                      key={rowKey}
                      className={isSelected ? "selected" : undefined}
                      onClick={() => onSelectAlbum(alb)}
                    >
                      <td>
                        <span className="tag tag-info">{alb.provider}</span>
                      </td>
                      <td className="mono muted">
                        {alb.catalog_number || "—"}
                      </td>
                      <td title={alb.title}>
                        <span className="item-title">{alb.title}</span>
                      </td>
                      <td title={alb.album_artist || alb.circle || ""}>
                        {alb.circle || alb.album_artist || "—"}
                      </td>
                      <td className="mono">{alb.track_count}</td>
                      <td className="mono muted">{alb.release_date || "—"}</td>
                      <td className="muted" title={alb.event_name || ""}>
                        {alb.event_name || "—"}
                      </td>
                    </tr>
                  );
                })
              )}
            </tbody>
          </table>
        </div>
      ) : (
        <div className="card-grid">
          {page.items.map((alb) => {
            const rowKey = `${alb.provider}:${alb.album_id}`;
            const isSelected = selectedAlbumKey === rowKey;
            return (
              <div
                key={rowKey}
                className={`work-card ${isSelected ? "selected" : ""}`}
                onClick={() => onSelectAlbum(alb)}
                title={`${alb.title} | ${alb.circle || alb.album_artist || ""}`}
              >
                {alb.cover_url ? (
                  <img
                    className="work-card-cover"
                    src={alb.cover_url}
                    loading="lazy"
                    referrerPolicy="no-referrer"
                    alt={alb.title}
                  />
                ) : (
                  <div className="work-card-cover">无封面</div>
                )}
                <div className="work-card-body">
                  <div
                    style={{
                      display: "flex",
                      alignItems: "center",
                      justifyContent: "space-between",
                      gap: 4,
                    }}
                  >
                    <span className="tag tag-info">{alb.provider}</span>
                    <span className="mono muted">
                      {alb.catalog_number || `${alb.track_count}轨`}
                    </span>
                  </div>
                  <div className="work-card-title">{alb.title}</div>
                  <div className="work-card-sub">
                    {alb.circle || alb.album_artist || "—"}
                  </div>
                </div>
              </div>
            );
          })}
        </div>
      )}

      <div className="pagination">
        <button
          type="button"
          className="btn"
          disabled={page.offset <= 0}
          onClick={() => onPageChange(Math.max(0, page.offset - page.limit))}
        >
          上一页
        </button>
        <span className="muted">
          第 {currentPage} / {totalPages.toLocaleString()} 页
        </span>
        <button
          type="button"
          className="btn"
          disabled={page.offset + page.limit >= page.total}
          onClick={() => onPageChange(page.offset + page.limit)}
        >
          下一页
        </button>
      </div>
    </div>
  );
}
