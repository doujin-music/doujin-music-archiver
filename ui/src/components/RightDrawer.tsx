import { useEffect, useState } from "react";
import {
  fetchCatalogTracks,
  formatCueSec,
  formatDurationSec,
} from "../api";
import type {
  CatalogTrackRow,
  DrawerSelection,
  UiStatePayload,
} from "../types";

interface Props {
  selection: DrawerSelection;
  state: UiStatePayload | null;
  onClose: () => void;
  onSelectTrack: (albumIdx: number, trackIdx: number) => void;
  onPinAliasAndReplan: (canonical: string, alias: string) => Promise<void>;
  onFilterByCircle: (circle: string) => void;
}

export function RightDrawer({
  selection,
  state,
  onClose,
  onSelectTrack,
  onPinAliasAndReplan,
  onFilterByCircle,
}: Props) {
  const [catTracks, setCatTracks] = useState<CatalogTrackRow[]>([]);
  const [loadingTracks, setLoadingTracks] = useState(false);

  const [pinCanon, setPinCanon] = useState("");
  const [pinAlias, setPinAlias] = useState("");
  const [pinBusy, setPinBusy] = useState(false);

  useEffect(() => {
    if (!selection) return;

    if (selection.kind === "catalog") {
      setLoadingTracks(true);
      fetchCatalogTracks(selection.album.provider, selection.album.album_id)
        .then((rows) => setCatTracks(rows))
        .catch(() => setCatTracks([]))
        .finally(() => setLoadingTracks(false));
    } else if (selection.kind === "track" && state?.plan) {
      const alb = state.plan.albums[selection.albumIdx];
      const trk = alb?.tracks[selection.trackIdx];
      if (alb && trk) {
        setPinCanon(trk.tags.circle || "");
        setPinAlias(alb.folder_hint.circle || trk.tags.circle || "");
      }
    }
  }, [selection, state]);

  const isOpen = selection !== null;

  return (
    <div className={`drawer-shell ${isOpen ? "open" : ""}`}>
      <aside className="drawer">
        {selection?.kind === "track" &&
          state?.plan &&
          (() => {
            const alb = state.plan.albums[selection.albumIdx];
            const trk = alb?.tracks[selection.trackIdx];
            if (!alb || !trk) return null;

            const key = `${selection.albumIdx}:${selection.trackIdx}`;
            const archived = state.track_exists[key] === true;
            const hasLocalCover =
              state.cover_exists[String(selection.albumIdx)] === true;
            const remoteCover = alb.matched_metadata?.cover_url;
            const conf = alb.matched_metadata
              ? `${Math.round(alb.matched_metadata.confidence * 100)}%`
              : null;

            const splitDesc =
              trk.action.mode === "split_from_cue"
                ? `CUE 采样切分 (${formatCueSec(trk.action.start_sec)} → ${formatCueSec(trk.action.end_sec)})`
                : `单曲转封装 (${trk.output_format.toUpperCase()})`;

            return (
              <>
                <div className="drawer-top">
                  <span className="mono">
                    {trk.tags.catalog_number || alb.album_key.slice(0, 12)}{" "}
                    <span
                      className={`tag ${archived ? "tag-ok" : "tag-muted"}`}
                    >
                      {archived ? "已归档" : "待执行"}
                    </span>
                    {alb.cue_detected_encoding &&
                      alb.cue_detected_encoding.toUpperCase() !== "UTF-8" && (
                        <span className="tag tag-warn tag-gap">
                          {alb.cue_detected_encoding}
                        </span>
                      )}
                  </span>
                  <button type="button" className="btn-xs" onClick={onClose}>
                    ✕
                  </button>
                </div>

                <div className="drawer-scroll">
                  <div className="drawer-header">
                    {hasLocalCover ? (
                      <img
                        className="drawer-cover"
                        src={`/api/cover?album=${selection.albumIdx}`}
                        alt={trk.tags.album}
                      />
                    ) : remoteCover ? (
                      <img
                        className="drawer-cover"
                        src={remoteCover}
                        referrerPolicy="no-referrer"
                        alt={trk.tags.album}
                      />
                    ) : (
                      <div className="drawer-cover">无封面</div>
                    )}

                    <div style={{ minWidth: 0, flex: 1 }}>
                      <div className="drawer-title" title={trk.tags.album}>
                        {trk.tags.album}
                      </div>
                      <div className="muted" style={{ marginBottom: 3 }}>
                        社团：
                        {trk.tags.circle ? (
                          <a
                            href="#circle"
                            onClick={(e) => {
                              e.preventDefault();
                              onFilterByCircle(trk.tags.circle!);
                            }}
                          >
                            {trk.tags.circle}
                          </a>
                        ) : (
                          "—"
                        )}
                      </div>
                      <div className="muted" style={{ fontSize: 11 }}>
                        {[trk.tags.event, trk.tags.date]
                          .filter(Boolean)
                          .join(" · ") || "未知展会/日期"}
                      </div>
                      <div
                        className="muted"
                        style={{ fontSize: 11, marginTop: 2 }}
                      >
                        来源：
                        {trk.tags.metadata_url ? (
                          <a
                            href={trk.tags.metadata_url}
                            target="_blank"
                            rel="noreferrer"
                          >
                            {trk.tags.metadata_source}
                            {conf ? ` (${conf})` : ""} ↗
                          </a>
                        ) : (
                          trk.tags.metadata_source || "本地 CUE / 目录推断"
                        )}
                      </div>
                    </div>
                  </div>

                  <div className="drawer-section">
                    <div className="drawer-section-title">
                      <span>
                        当前分轨 #{String(trk.track_number).padStart(2, "0")} ·{" "}
                        {trk.tags.title}
                      </span>
                    </div>
                    <div className="kv-grid">
                      <div className="kv-row">
                        <div className="kv-k">原曲标题</div>
                        <div className="kv-v">
                          {trk.tags.original_title || (
                            <span className="muted">—</span>
                          )}
                        </div>
                      </div>
                      <div className="kv-row">
                        <div className="kv-k">原作者</div>
                        <div className="kv-v">
                          {trk.tags.original_artist || (
                            <span className="muted">—</span>
                          )}
                        </div>
                      </div>
                      <div className="kv-row">
                        <div className="kv-k">原作 / 出处</div>
                        <div className="kv-v">
                          {trk.tags.original_work || (
                            <span className="muted">—</span>
                          )}
                        </div>
                      </div>
                      <div className="kv-row">
                        <div className="kv-k">原曲链接</div>
                        <div className="kv-v">
                          {trk.tags.original_url ? (
                            <a
                              href={trk.tags.original_url}
                              target="_blank"
                              rel="noreferrer"
                            >
                              {trk.tags.original_url} ↗
                            </a>
                          ) : (
                            <span className="muted">—</span>
                          )}
                        </div>
                      </div>
                      <div className="kv-row">
                        <div className="kv-k">切分动作</div>
                        <div className="kv-v">{splitDesc}</div>
                      </div>
                      <div className="kv-row">
                        <div className="kv-k">原目录名</div>
                        <div className="kv-v mono">
                          {alb.folder_hint.raw_folder_name}
                        </div>
                      </div>
                      <div className="kv-row">
                        <div className="kv-k">目标路径</div>
                        <div className="kv-v mono">{trk.output_file}</div>
                      </div>
                      <div className="kv-row">
                        <div className="kv-k">源 SHA-256</div>
                        <div className="kv-v mono">
                          {trk.source_sha256.slice(0, 24)}…
                        </div>
                      </div>
                    </div>
                  </div>

                  <div className="drawer-section">
                    <div className="drawer-section-title">
                      <span>社团标准名钉选</span>
                    </div>
                    <div style={{ display: "flex", gap: 6 }}>
                      <input
                        className="ctrl-input"
                        style={{ flex: 1, minWidth: 0 }}
                        placeholder="归一标准主名"
                        value={pinCanon}
                        onChange={(e) => setPinCanon(e.target.value)}
                      />
                      <input
                        className="ctrl-input"
                        style={{ flex: 1, minWidth: 0 }}
                        placeholder="当前异体名"
                        value={pinAlias}
                        onChange={(e) => setPinAlias(e.target.value)}
                      />
                      <button
                        type="button"
                        className="btn primary"
                        disabled={pinBusy}
                        onClick={async () => {
                          if (!pinCanon.trim() || !pinAlias.trim()) return;
                          setPinBusy(true);
                          try {
                            await onPinAliasAndReplan(
                              pinCanon.trim(),
                              pinAlias.trim(),
                            );
                          } finally {
                            setPinBusy(false);
                          }
                        }}
                      >
                        保存
                      </button>
                    </div>
                  </div>

                  <div className="drawer-section">
                    <div className="drawer-section-title">
                      <span>本碟分轨列表 ({alb.tracks.length})</span>
                      <span style={{ fontWeight: 400 }}>点击切换查看</span>
                    </div>
                    {alb.tracks.map((item, idx) => {
                      const active = idx === selection.trackIdx;
                      const done =
                        state.track_exists[`${selection.albumIdx}:${idx}`] ===
                        true;
                      return (
                        <div
                          key={`${item.disc_number}-${item.track_number}`}
                          className={`tree-track ${active ? "playing" : ""}`}
                          onClick={() =>
                            onSelectTrack(selection.albumIdx, idx)
                          }
                        >
                          <div className="tree-track-row">
                            <span className="tree-track-name">
                              <span className="mono muted">
                                {String(item.track_number).padStart(2, "0")}.{" "}
                              </span>
                              {item.tags.title}
                            </span>
                            <span
                              className={`tag ${done ? "tag-ok" : "tag-muted"}`}
                            >
                              {done ? "已归档" : "待执行"}
                            </span>
                          </div>
                          {item.tags.original_title && (
                            <div className="tree-track-sub">
                              ↳ 原曲: {item.tags.original_title}
                              {item.tags.original_artist
                                ? ` · ${item.tags.original_artist}`
                                : ""}
                            </div>
                          )}
                        </div>
                      );
                    })}
                  </div>
                </div>
              </>
            );
          })()}

        {selection?.kind === "catalog" &&
          (() => {
            const alb = selection.album;
            return (
              <>
                <div className="drawer-top">
                  <span className="mono">
                    <span className="tag tag-info">{alb.provider}</span>{" "}
                    {alb.catalog_number || `#${alb.album_id}`}
                  </span>
                  <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
                    {alb.source_url && (
                      <a
                        href={alb.source_url}
                        target="_blank"
                        rel="noreferrer"
                        style={{ fontSize: 11 }}
                      >
                        源站条目 ↗
                      </a>
                    )}
                    <button type="button" className="btn-xs" onClick={onClose}>
                      ✕
                    </button>
                  </div>
                </div>

                <div className="drawer-scroll">
                  <div className="drawer-header">
                    {alb.cover_url ? (
                      <img
                        className="drawer-cover"
                        src={alb.cover_url}
                        referrerPolicy="no-referrer"
                        alt={alb.title}
                      />
                    ) : (
                      <div className="drawer-cover">无封面</div>
                    )}

                    <div style={{ minWidth: 0, flex: 1 }}>
                      <div className="drawer-title" title={alb.title}>
                        {alb.title}
                      </div>
                      <div className="muted" style={{ marginBottom: 3 }}>
                        社团：
                        {alb.circle ? (
                          <a
                            href="#filter-circle"
                            onClick={(e) => {
                              e.preventDefault();
                              onFilterByCircle(alb.circle!);
                            }}
                          >
                            {alb.circle}
                          </a>
                        ) : (
                          alb.album_artist || "—"
                        )}
                      </div>
                      <div className="muted" style={{ fontSize: 11 }}>
                        {[alb.release_date, alb.event_name]
                          .filter(Boolean)
                          .join(" · ") || "未知发售日期"}
                      </div>
                      <div
                        className="muted"
                        style={{ fontSize: 11, marginTop: 2 }}
                      >
                        盘号：{alb.catalog_number || "—"} · 共{" "}
                        {catTracks.length || alb.track_count} 轨
                      </div>
                    </div>
                  </div>

                  <div className="drawer-section">
                    <div className="drawer-section-title">
                      <span>
                        分轨与原曲溯源 ({catTracks.length || alb.track_count})
                      </span>
                    </div>
                    {loadingTracks ? (
                      <div className="muted">正在读取分轨明细...</div>
                    ) : catTracks.length === 0 ? (
                      <div className="muted">暂无分轨明细</div>
                    ) : (
                      catTracks.map((t) => (
                        <div
                          key={`${t.disc_number}-${t.track_number}`}
                          className="tree-track"
                          style={{ cursor: "default" }}
                        >
                          <div className="tree-track-row">
                            <span
                              className="tree-track-name"
                              title={t.title}
                            >
                              <span className="mono muted">
                                {t.disc_number}-
                                {String(t.track_number).padStart(2, "0")}{" "}
                              </span>
                              {t.title}
                            </span>
                            <span className="mono muted">
                              {formatDurationSec(t.duration_seconds)}
                            </span>
                          </div>
                          {t.original_title && (
                            <div className="tree-track-sub">
                              ↳ 原曲:{" "}
                              {t.original_url ? (
                                <a
                                  href={t.original_url}
                                  target="_blank"
                                  rel="noreferrer"
                                >
                                  {t.original_title}
                                </a>
                              ) : (
                                t.original_title
                              )}
                              {t.original_artist
                                ? ` · ${t.original_artist}`
                                : ""}
                              {t.original_work ? ` (${t.original_work})` : ""}
                            </div>
                          )}
                        </div>
                      ))
                    )}
                  </div>
                </div>
              </>
            );
          })()}
      </aside>
    </div>
  );
}
