import { useMemo, useState } from "react";
import { formatCueSec } from "../api";
import { textLanguage } from "../language";
import {
  archiveChoices,
  createArchiveMatcher,
  indexArchiveAlbum,
} from "../search";
import type { AlbumPlan, ArchivePlan, PlannedTrack } from "../types";
import {
  AlbumCard,
  type CreditFilterProps,
  CreditInputs,
  EmptyState,
  PageHeading,
  type ViewOptions,
} from "../components/LibraryControls";
import { ActionButton } from "../components/MotionControls";

interface Props extends ViewOptions, CreditFilterProps {
  archivedCount: number;
  plan: ArchivePlan | null;
  trackExists: Record<string, boolean>;
  coverExists: Record<string, boolean>;
  keyword: string;
  selectedKey: string | null;
  onSelectTrack: (albumIdx: number, trackIdx: number) => void;
  onGoSettings: () => void;
}

/** Lists matching tracks, grouped by album in cover view. */
export function ArchiveTracksView({
  plan,
  archivedCount,
  viewMode,
  onViewModeChange,
  trackExists,
  coverExists,
  keyword,
  credits,
  onCreditsChange,
  selectedKey,
  onSelectTrack,
  onGoSettings,
}: Props) {
  const [albumFilter, setAlbumFilter] = useState<string>("all");
  const [statusFilter, setStatusFilter] = useState("all");
  const indexedAlbums = useMemo(
    () => plan?.albums.map(indexArchiveAlbum) ?? [],
    [plan],
  );
  const choices = useMemo(() => archiveChoices(plan?.albums ?? []), [plan]);

  const rows = useMemo(() => {
    let matches = createArchiveMatcher(keyword, credits);
    const list: Array<{
      album: AlbumPlan;
      track: PlannedTrack;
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

    const collectAlbum = (
      { album: alb, tracks }: (typeof indexedAlbums)[number],
      aIdx: number,
    ) => {
      if (albumFilter !== "all" && String(aIdx) !== albumFilter) return;
      const cueRepaired = Boolean(
        alb.cue_detected_encoding &&
          alb.cue_detected_encoding.toUpperCase() !== "UTF-8",
      );
      const folderRepaired = Boolean(alb.folder_hint?.mojibake_repaired);

      tracks.forEach((entry, tIdx) => {
        if (!matches(entry)) return;
        const trk = entry.track;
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
          album: alb,
          track: trk,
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
    };

    indexedAlbums.forEach(collectAlbum);
    if (!list.length) {
      matches = createArchiveMatcher(keyword, credits, "approximate");
      indexedAlbums.forEach(collectAlbum);
    }
    return list;
  }, [indexedAlbums, trackExists, keyword, credits, albumFilter, statusFilter]);

  // Rows are in plan order, so the first match opens each album.
  const albums = rows.filter(
    (row, index) => row.aIdx !== rows[index - 1]?.aIdx,
  );
  const heading = (
    <PageHeading
      title="抓轨归档"
      view={{ viewMode, onViewModeChange }}
      count={
        albums.length.toLocaleString() +
        " 张专辑 · " +
        rows.length.toLocaleString() +
        " 轨"
      }
    />
  );

  if (!plan || plan.albums.length === 0) {
    return (
      <>
        {heading}
        <EmptyState
          title="暂无归档计划"
          hint="在设置中选择抓轨源目录和归档目录，扫描后即可查看曲目。"
        >
          <ActionButton
            type="button"
            className="primary"
            onClick={onGoSettings}
          >
            打开设置
          </ActionButton>
        </EmptyState>
      </>
    );
  }

  const s = plan.summary;
  return (
    <>
      {heading}
      <div className="filter-strip">
        <select
          aria-label="抓轨专辑"
          value={albumFilter}
          onChange={(e) => setAlbumFilter(e.target.value)}
          className="album-filter"
        >
          <option value="all">全部抓轨专辑 ({plan.albums.length})</option>
          {plan.albums.map((alb, idx) => {
            const cat = alb.tracks[0]?.tags.catalog_number;
            const name =
              alb.tracks[0]?.tags.album || alb.folder_hint.album_title;
            return (
              <option key={alb.album_key} value={String(idx)}>
                {cat ? `[${cat}] ` : ""}
                {name} ({alb.tracks.length})
              </option>
            );
          })}
        </select>

        <select
          aria-label="曲目状态"
          value={statusFilter}
          onChange={(e) => setStatusFilter(e.target.value)}
        >
          <option value="all">全部曲目 ({s.total_tracks})</option>
          <option value="pending">待执行</option>
          <option value="archived">已归档</option>
          <option value="lineage">
            含原曲溯源 ({s.original_lineage_tracks})
          </option>
          <option value="mojibake">
            编码修复 ({s.mojibake_repaired_items})
          </option>
        </select>

        <CreditInputs
          credits={credits}
          choices={choices}
          onCreditsChange={onCreditsChange}
        />

        <div className="kpis">
          <span className="kpi">
            已归档{" "}
            <b>
              {archivedCount}/{s.total_tracks}
            </b>
          </span>
          <span className="kpi ok">
            命中曲库{" "}
            <b>
              {s.metadata_matched_albums}/{s.total_albums}
            </b>
          </span>
          <span className="kpi">
            CUE 切分 <b>{s.cue_split_tracks}</b>
          </span>
          <span className="kpi">
            原曲溯源 <b>{s.original_lineage_tracks}</b>
          </span>
          <span className="kpi">
            乱码修复 <b>{s.mojibake_repaired_items}</b>
          </span>
        </div>
      </div>

      {rows.length === 0 ? (
        <EmptyState
          title="暂无匹配曲目"
          hint="试试其他关键词或调整筛选条件。"
        />
      ) : viewMode === "table" ? (
        <div className="table-wrap">
          <table className="compact-table archive-table">
            <thead>
              <tr>
                <th style={{ width: 60 }}>轨号</th>
                <th>曲目名称</th>
                <th style={{ width: "26%" }}>原曲溯源</th>
                <th style={{ width: "17%" }}>社团 / 专辑艺术家</th>
                <th style={{ width: "18%" }}>专辑 / 盘号</th>
                <th style={{ width: 140 }}>切分模式</th>
                <th style={{ width: 76 }}>状态</th>
              </tr>
            </thead>
            <tbody>
              {rows.map((r) => {
                const { album: alb, track: trk } = r;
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
                      <button
                        type="button"
                        className="item-title"
                        lang={textLanguage(tags.title)}
                      >
                        {tags.title}
                      </button>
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
                      lang={textLanguage(r.origText)}
                      className={r.origText ? undefined : "muted"}
                    >
                      {r.origText || "—"}
                    </td>
                    <td
                      title={r.circleTip}
                      lang={textLanguage(tags.circle || tags.album_artist)}
                    >
                      {tags.circle || tags.album_artist || "—"}
                    </td>
                    <td title={r.albumTip} lang={textLanguage(r.albumDisplay)}>
                      {r.albumDisplay}
                    </td>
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
              })}
            </tbody>
          </table>
        </div>
      ) : (
        <div className="card-grid">
          {albums.map(({ aIdx, tIdx, album, track }) => {
            const tags = track.tags;
            const isArchived = album.tracks.every(
              (_, index) => trackExists[aIdx + ":" + index],
            );
            const cover = coverExists[aIdx]
              ? "/api/cover?album=" + aIdx
              : album.matched_metadata?.cover_url;

            return (
              <AlbumCard
                key={album.album_key}
                title={tags.album || album.folder_hint.album_title}
                number={tags.catalog_number || album.folder_hint.catalog_number}
                creator={
                  tags.circle || album.folder_hint.circle || tags.album_artist
                }
                cover={cover}
                badge={
                  <span className={isArchived ? "tag tag-ok" : "tag tag-muted"}>
                    {isArchived ? "已归档" : "待执行"}
                  </span>
                }
                coverBadge={album.tracks.length + " 首"}
                date={tags.date}
                tags={[album.tracks.length + " 轨", tags.event, tags.date]}
                selected={selectedKey?.startsWith(aIdx + ":") ?? false}
                onOpen={() => onSelectTrack(aIdx, tIdx)}
              />
            );
          })}
        </div>
      )}
    </>
  );
}
