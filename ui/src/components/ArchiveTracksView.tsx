import { useMemo, useState } from "react";
import { formatCueSec } from "../api";
import type { ArchivePlan, ViewMode } from "../types";

interface Props {
  plan: ArchivePlan | null;
  trackExists: Record<string, boolean>;
  coverExists: Record<string, boolean>;
  keyword: string;
  selectedKey: string | null;
  onSelectTrack: (albumIdx: number, trackIdx: number) => void;
  onGoSettings: () => void;
}

type StatusFilter = "all" | "pending" | "archived" | "lineage" | "mojibake";

export function ArchiveTracksView({
  plan,
  trackExists,
  coverExists,
  keyword,
  selectedKey,
  onSelectTrack,
  onGoSettings,
}: Props) {
  const [albumFilter, setAlbumFilter] = useState<string>("all");
  const [statusFilter, setStatusFilter] = useState<StatusFilter>("all");
  const [viewMode, setViewMode] = useState<ViewMode>("table");

  const rows = useMemo(() => {
    if (!plan) return [];
    const q = keyword.trim().toLowerCase();
    const list: Array<{
      aIdx: number;
      tIdx: number;
      key: string;
      archived: boolean;
      cueRepaired: boolean;
      folderRepaired: boolean;
      origText: string;
      origTip: string;
      albumDisplay: string;
      albumTip: string;
      circleTip: string;
      splitText: string;
    }> = [];

    plan.albums.forEach((alb, aIdx) => {
      if (albumFilter !== "all" && String(aIdx) !== albumFilter) return;
      const cueRepaired = Boolean(
        alb.cue_detected_encoding &&
          alb.cue_detected_encoding.toUpperCase() !== "UTF-8",
      );
      const folderRepaired = Boolean(alb.folder_hint?.mojibake_repaired);

      alb.tracks.forEach((trk, tIdx) => {
        const key = `${aIdx}:${tIdx}`;
        const archived = trackExists[key] === true;
        const tags = trk.tags;
        const hasLineage = Boolean(tags.original_title);

        if (statusFilter === "pending" && archived) return;
        if (statusFilter === "archived" && !archived) return;
        if (statusFilter === "lineage" && !hasLineage) return;
        if (statusFilter === "mojibake" && !cueRepaired && !folderRepaired) {
          return;
        }

        const origText = tags.original_title
          ? `${tags.original_title}${tags.original_artist ? ` · ${tags.original_artist}` : ""}${tags.original_work ? ` (${tags.original_work})` : ""}`
          : "";

        if (q) {
          const hay = [
            tags.title,
            origText,
            tags.circle,
            tags.album_artist,
            tags.album,
            tags.catalog_number,
            alb.folder_hint.raw_folder_name,
          ]
            .filter(Boolean)
            .join(" ")
            .toLowerCase();
          if (!hay.includes(q)) return;
        }

        const origTip = [
          tags.original_title ? `原曲: ${tags.original_title}` : "",
          tags.original_artist ? `原作者: ${tags.original_artist}` : "",
          tags.original_work ? `出处: ${tags.original_work}` : "",
          tags.original_url ? `链接: ${tags.original_url}` : "",
        ]
          .filter(Boolean)
          .join(" | ");

        const albumDisplay = tags.catalog_number
          ? `[${tags.catalog_number}] ${tags.album}`
          : tags.album;

        const conf = alb.matched_metadata
          ? `${Math.round(alb.matched_metadata.confidence * 100)}%`
          : "";
        const albumTip = [
          `源目录: ${alb.source_dir}`,
          `目标目录: ${alb.target_dir}`,
          tags.event ? `展会: ${tags.event}` : "",
          tags.date ? `日期: ${tags.date}` : "",
          tags.metadata_source ? `来源: ${tags.metadata_source} (${conf})` : "",
        ]
          .filter(Boolean)
          .join(" | ");

        const rawCircle = alb.folder_hint.circle;
        const circleTip =
          rawCircle && rawCircle !== tags.circle
            ? `原目录社团名: ${rawCircle} → 归一为: ${tags.circle ?? "—"}`
            : tags.circle || tags.album_artist || "";

        const splitText =
          trk.action.mode === "split_from_cue"
            ? `CUE ${formatCueSec(trk.action.start_sec)}→${formatCueSec(trk.action.end_sec)}`
            : `单曲 · ${trk.output_format.toUpperCase()}`;

        list.push({
          aIdx,
          tIdx,
          key,
          archived,
          cueRepaired,
          folderRepaired,
          origText,
          origTip,
          albumDisplay,
          albumTip,
          circleTip,
          splitText,
        });
      });
    });

    return list;
  }, [plan, trackExists, keyword, albumFilter, statusFilter]);

  if (!plan || plan.albums.length === 0) {
    return (
      <div className="panel-box pane-fade" style={{ padding: "18px 16px" }}>
        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            gap: 12,
          }}
        >
          <span className="muted">
            暂无待整理抓轨计划（请前往「设置与断点」配置源抓轨目录并扫描生成计划）
          </span>
          <button type="button" className="btn primary" onClick={onGoSettings}>
            前往设置与目录扫描
          </button>
        </div>
      </div>
    );
  }

  const s = plan.summary;

  return (
    <div className="pane-fade">
      <div className="filter-strip">
        <select
          className="ctrl-select"
          value={albumFilter}
          onChange={(e) => setAlbumFilter(e.target.value)}
          style={{ maxWidth: 240 }}
        >
          <option value="all">全部抓轨专辑 ({plan.albums.length})</option>
          {plan.albums.map((alb, idx) => {
            const cat = alb.tracks[0]?.tags.catalog_number;
            const name = alb.tracks[0]?.tags.album || alb.folder_hint.album_title;
            return (
              <option key={alb.album_key} value={String(idx)}>
                {cat ? `[${cat}] ` : ""}
                {name} ({alb.tracks.length})
              </option>
            );
          })}
        </select>

        <select
          className="ctrl-select"
          value={statusFilter}
          onChange={(e) => setStatusFilter(e.target.value as StatusFilter)}
        >
          <option value="all">全部曲目 ({s.total_tracks})</option>
          <option value="pending">待执行</option>
          <option value="archived">已归档</option>
          <option value="lineage">含原曲溯源 ({s.original_lineage_tracks})</option>
          <option value="mojibake">编码修复 ({s.mojibake_repaired_items})</option>
        </select>

        <div className="kpis">
          <span className="kpi ok">
            命中曲库{" "}
            <b>
              {s.metadata_matched_albums}/{s.total_albums}
            </b>
          </span>
          <span className="kpi">
            CUE切分 <b>{s.cue_split_tracks}</b>
          </span>
          <span className="kpi">
            原曲溯源 <b>{s.original_lineage_tracks}</b>
          </span>
          <span className="kpi">
            乱码修复 <b>{s.mojibake_repaired_items}</b>
          </span>
        </div>

        <div className="filter-right">
          <span className="muted">共 {rows.length} 轨</span>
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

      {viewMode === "table" ? (
        <div className="table-wrap">
          <table className="compact-table archive-table">
            <thead>
              <tr>
                <th style={{ width: 46 }}>轨号</th>
                <th>曲目名称</th>
                <th style={{ width: "26%" }}>原曲溯源</th>
                <th style={{ width: "17%" }}>社团</th>
                <th style={{ width: "18%" }}>专辑 / 盘号</th>
                <th style={{ width: 122 }}>切分模式</th>
                <th style={{ width: 66 }}>状态</th>
              </tr>
            </thead>
            <tbody>
              {rows.length === 0 ? (
                <tr>
                  <td
                    colSpan={7}
                    className="muted"
                    style={{ textAlign: "center", padding: "22px 0" }}
                  >
                    当前筛选条件下无匹配曲目
                  </td>
                </tr>
              ) : (
                rows.map((r) => {
                  const alb = plan.albums[r.aIdx];
                  const trk = alb.tracks[r.tIdx];
                  const tags = trk.tags;
                  const isSelected = selectedKey === r.key;

                  return (
                    <tr
                      key={r.key}
                      className={isSelected ? "selected" : undefined}
                      onClick={() => onSelectTrack(r.aIdx, r.tIdx)}
                    >
                      <td className="mono muted">
                        {trk.disc_number}-
                        {String(trk.track_number).padStart(2, "0")}
                      </td>
                      <td
                        title={`${tags.title}${tags.artist ? ` — ${tags.artist}` : ""}`}
                      >
                        <span className="item-title">{tags.title}</span>
                        {(r.cueRepaired || r.folderRepaired) && (
                          <span
                            className="tag tag-warn tag-gap"
                            title={`原目录: ${alb.folder_hint.raw_folder_name} | CUE编码: ${alb.cue_detected_encoding || "UTF-8"}`}
                          >
                            {alb.cue_detected_encoding &&
                            alb.cue_detected_encoding.toUpperCase() !== "UTF-8"
                              ? alb.cue_detected_encoding
                              : "乱码修复"}
                          </span>
                        )}
                      </td>
                      <td
                        title={r.origTip}
                        className={r.origText ? undefined : "muted"}
                      >
                        {r.origText || "—"}
                      </td>
                      <td title={r.circleTip}>
                        {tags.circle || tags.album_artist || "—"}
                      </td>
                      <td title={r.albumTip}>{r.albumDisplay}</td>
                      <td className="mono muted" title={trk.source_file}>
                        {r.splitText}
                      </td>
                      <td>
                        <span
                          className={`tag ${r.archived ? "tag-ok" : "tag-muted"}`}
                        >
                          {r.archived ? "已归档" : "待执行"}
                        </span>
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
          {plan.albums.map((alb, aIdx) => {
            const first = alb.tracks[0];
            const title = first?.tags.album || alb.folder_hint.album_title;
            const cat = first?.tags.catalog_number || alb.folder_hint.catalog_number;
            const circle = first?.tags.circle || alb.folder_hint.circle || "—";
            const hasLocalCov = coverExists[String(aIdx)] === true;
            const remoteCov = alb.matched_metadata?.cover_url;
            const allDone =
              alb.tracks.length > 0 &&
              alb.tracks.every((_, tIdx) => trackExists[`${aIdx}:${tIdx}`]);
            const isSelected = selectedKey?.startsWith(`${aIdx}:`) ?? false;

            return (
              <div
                key={alb.album_key}
                className={`work-card ${isSelected ? "selected" : ""}`}
                onClick={() => onSelectTrack(aIdx, 0)}
                title={`${title} | 源目录: ${alb.source_dir}`}
              >
                {hasLocalCov ? (
                  <img
                    className="work-card-cover"
                    src={`/api/cover?album=${aIdx}`}
                    loading="lazy"
                    alt={title}
                  />
                ) : remoteCov ? (
                  <img
                    className="work-card-cover"
                    src={remoteCov}
                    loading="lazy"
                    referrerPolicy="no-referrer"
                    alt={title}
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
                    <span className="mono muted">{cat || "无盘号"}</span>
                    <span className={`tag ${allDone ? "tag-ok" : "tag-muted"}`}>
                      {allDone ? "已归档" : `${alb.tracks.length}轨`}
                    </span>
                  </div>
                  <div className="work-card-title">{title}</div>
                  <div className="work-card-sub">{circle}</div>
                </div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
