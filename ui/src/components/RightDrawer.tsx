import {
  AnimatePresence,
  motion,
  useIsPresent,
  useReducedMotion,
} from "motion/react";
import { useEffect, useRef, useState } from "react";
import type { FormEvent, ReactElement, ReactNode } from "react";
import { fetchCatalogTracks, formatCueSec, formatDurationSec } from "../api";
import type {
  AlbumPlan,
  CatalogAlbumRow,
  CatalogTrackRow,
  DrawerSelection,
  PlannedTrack,
  UiStatePayload,
} from "../types";
import { Icon } from "./Icon";
import { ActionButton } from "./MotionControls";
import { StreamingLinks } from "./StreamingLinks";
import "./drawer.css";

interface CreditFilters {
  onFilterByCircle: (circle: string) => void;
  onFilterByArtist: (artist: string) => void;
}

interface Props extends CreditFilters {
  selection: DrawerSelection;
  state: UiStatePayload | null;
  onClose: () => void;
  onSelectTrack: (albumIdx: number, trackIdx: number) => void;
  onPinAliasAndReplan: (canonical: string, alias: string) => Promise<void>;
}

interface HeaderProps extends CreditFilters {
  title: string;
  cover?: string | null;
  circle?: string | null;
  artist?: string | null;
  event?: string | null;
  date?: string | null;
  sourceUrl?: string | null;
  children: ReactNode;
}

function CreditRow({
  label,
  name,
  onFilter,
}: {
  label: "社团" | "专辑艺术家" | "歌手";
  name?: string | null;
  onFilter: (name: string) => void;
}): ReactElement | null {
  if (!name) return null;
  // Keep the original credit line while making featured singers selectable.
  const credits =
    label === "社团" ? [name] : name.split(/(,\s+|、|\s+feat\.\s*)/i);

  return (
    <div>
      <dt>{label}</dt>
      <dd>
        {credits.map((credit, index) =>
          index % 2 || !credit.trim() ? (
            credit
          ) : (
            <button
              key={index}
              type="button"
              className="credit-link"
              title={`按${label}筛选`}
              aria-label={`按${label}筛选 ${credit}`}
              onClick={() => onFilter(credit)}
            >
              {credit}
            </button>
          ),
        )}
      </dd>
    </div>
  );
}

function AlbumHeader({
  title,
  cover,
  circle,
  artist,
  event,
  date,
  sourceUrl,
  onFilterByCircle,
  onFilterByArtist,
  children,
}: HeaderProps): ReactElement {
  return (
    <header className="drawer-header">
      <div className="drawer-hero">
        <div className="drawer-cover">
          <Icon name="headphones" />
          {cover && (
            <img
              key={cover}
              src={cover}
              referrerPolicy="no-referrer"
              alt=""
              onError={(e) => {
                e.currentTarget.hidden = true;
              }}
            />
          )}
        </div>
        <div>
          <h2 className="drawer-title">{title}</h2>
          <dl className="drawer-meta">
            <CreditRow label="社团" name={circle} onFilter={onFilterByCircle} />
            <CreditRow
              label="专辑艺术家"
              name={artist}
              onFilter={onFilterByArtist}
            />
            {date && (
              <div>
                <dt>发售</dt>
                <dd>{date}</dd>
              </div>
            )}
            {event && (
              <div>
                <dt>展会</dt>
                <dd>{event}</dd>
              </div>
            )}
          </dl>
        </div>
      </div>
      <dl className="drawer-stats">{children}</dl>
      {sourceUrl && (
        <a
          className="drawer-source"
          href={sourceUrl}
          target="_blank"
          rel="noreferrer"
        >
          源站条目
          <Icon name="external" />
        </a>
      )}
    </header>
  );
}

function CatalogDetails({
  album,
  offline,
  onFilterByCircle,
  onFilterByArtist,
}: CreditFilters & {
  album: CatalogAlbumRow;
  offline: boolean;
}): ReactElement {
  const [tracks, setTracks] = useState<CatalogTrackRow[] | null>(null);
  const [error, setError] = useState("");
  const { provider, album_id: albumId } = album;
  const match = album.search_match?.track;
  const trackList = useRef<HTMLElement>(null);

  useEffect(() => {
    let cancelled = false;
    async function loadTracks(): Promise<void> {
      try {
        const rows = await fetchCatalogTracks(provider, albumId);
        if (!cancelled) setTracks(rows);
      } catch (err) {
        if (!cancelled) {
          setError(err instanceof Error ? err.message : String(err));
        }
      }
    }
    void loadTracks();
    return () => {
      cancelled = true;
    };
  }, [provider, albumId]);

  useEffect(() => {
    if (!match || !tracks) return;
    const row = trackList.current?.querySelector<HTMLElement>(
      '[aria-current="true"]',
    );
    const panel = row?.offsetParent;
    if (!row || !(panel instanceof HTMLElement)) return;
    // Only scroll the drawer, even while it slides across the workspace.
    panel.scrollTop =
      row.offsetTop - (panel.clientHeight - row.offsetHeight) / 2;
  }, [match, tracks]);

  const count = tracks?.length || album.track_count;

  return (
    <>
      <AlbumHeader
        title={album.title}
        cover={album.cover_url}
        circle={album.circle}
        artist={album.album_artist}
        event={album.event_name}
        date={album.release_date}
        sourceUrl={album.source_url}
        onFilterByCircle={onFilterByCircle}
        onFilterByArtist={onFilterByArtist}
      >
        <div>
          <dt>盘号</dt>
          <dd>{album.catalog_number || "—"}</dd>
        </div>
        <div>
          <dt>音轨</dt>
          <dd>{count}</dd>
        </div>
      </AlbumHeader>
      <StreamingLinks
        album={album.title}
        artist={album.album_artist}
        circle={album.circle}
        offline={offline}
      />
      <section className="drawer-section" ref={trackList}>
        <h3>分轨与原曲溯源 ({count})</h3>
        {error && <p role="alert">读取分轨失败，{error}</p>}
        {!error && !tracks && <p className="muted">正在读取分轨明细…</p>}
        {tracks?.length === 0 && <p className="muted">暂无分轨明细</p>}
        {tracks?.map((track) => (
          <div
            key={`${track.disc_number}-${track.track_number}`}
            className="tree-track"
            aria-current={
              match?.disc_number === track.disc_number &&
              match.track_number === track.track_number
            }
          >
            <div className="tree-track-row">
              <span className="tree-track-name" title={track.title}>
                <span className="mono muted">
                  {track.disc_number}-
                  {String(track.track_number).padStart(2, "0")}{" "}
                </span>
                {track.title}
              </span>
              <span className="mono muted">
                {formatDurationSec(track.duration_seconds)}
              </span>
            </div>
            {track.artist && (
              <dl className="drawer-meta">
                <CreditRow
                  label="歌手"
                  name={track.artist}
                  onFilter={onFilterByArtist}
                />
              </dl>
            )}
            {track.original_title && (
              <div className="tree-track-sub">
                原曲{" "}
                {track.original_url ? (
                  <a href={track.original_url} target="_blank" rel="noreferrer">
                    {track.original_title}
                  </a>
                ) : (
                  track.original_title
                )}
                {track.original_artist && ` · ${track.original_artist}`}
                {track.original_work && ` (${track.original_work})`}
              </div>
            )}
            <div className="drawer-track-links">
              <StreamingLinks
                title={track.title}
                album={album.title}
                artist={track.artist || album.album_artist}
                circle={album.circle}
                offline={offline}
              />
            </div>
          </div>
        ))}
      </section>
    </>
  );
}

function AliasForm({
  canonical,
  alias,
  onPin,
}: {
  canonical: string;
  alias: string;
  onPin: Props["onPinAliasAndReplan"];
}): ReactElement {
  const [name, setName] = useState(canonical);
  const [variant, setVariant] = useState(alias);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");

  async function saveAlias(event: FormEvent<HTMLFormElement>): Promise<void> {
    event.preventDefault();
    setSaving(true);
    setError("");
    try {
      await onPin(name.trim(), variant.trim());
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSaving(false);
    }
  }

  return (
    <section className="drawer-section">
      <h3>社团标准名钉选</h3>
      <form className="drawer-form" onSubmit={saveAlias}>
        <input
          aria-label="归一标准主名"
          placeholder="归一标准主名"
          value={name}
          onChange={(e) => setName(e.target.value)}
        />
        <input
          aria-label="当前异体名"
          placeholder="当前异体名"
          value={variant}
          onChange={(e) => setVariant(e.target.value)}
        />
        <ActionButton
          type="submit"
          className="primary"
          disabled={saving || !name.trim() || !variant.trim()}
        >
          {saving ? "保存中…" : "保存"}
        </ActionButton>
      </form>
      {error && <p role="alert">保存或更新计划失败，{error}</p>}
    </section>
  );
}

function TrackMetadata({
  album,
  track,
  offline,
  onFilterByArtist,
}: {
  album: AlbumPlan;
  track: PlannedTrack;
  offline: boolean;
  onFilterByArtist: CreditFilters["onFilterByArtist"];
}): ReactElement {
  const { tags, action } = track;
  const split =
    action.mode === "split_from_cue"
      ? `CUE 采样切分 (${formatCueSec(action.start_sec)} → ${formatCueSec(action.end_sec)})`
      : `单曲转封装 (${track.output_format.toUpperCase()})`;

  return (
    <section className="drawer-section">
      <h3>
        当前分轨 #{String(track.track_number).padStart(2, "0")} · {tags.title}
      </h3>
      <dl className="drawer-meta">
        <CreditRow
          label="歌手"
          name={tags.artist}
          onFilter={onFilterByArtist}
        />
        <div>
          <dt>原曲标题</dt>
          <dd>{tags.original_title || "—"}</dd>
        </div>
        <div>
          <dt>原作者</dt>
          <dd>{tags.original_artist || "—"}</dd>
        </div>
        <div>
          <dt>原作 / 出处</dt>
          <dd>{tags.original_work || "—"}</dd>
        </div>
        <div>
          <dt>原曲链接</dt>
          <dd>
            {tags.original_url ? (
              <a href={tags.original_url} target="_blank" rel="noreferrer">
                {tags.original_url}
              </a>
            ) : (
              "—"
            )}
          </dd>
        </div>
        <div>
          <dt>切分动作</dt>
          <dd>{split}</dd>
        </div>
        <div>
          <dt>原目录名</dt>
          <dd className="mono">{album.folder_hint.raw_folder_name}</dd>
        </div>
        <div>
          <dt>目标路径</dt>
          <dd className="mono">{track.output_file}</dd>
        </div>
        <div>
          <dt>源 SHA-256</dt>
          <dd className="mono" title={track.source_sha256}>
            {track.source_sha256.slice(0, 24)}…
          </dd>
        </div>
      </dl>
      <div className="drawer-track-links">
        <StreamingLinks
          title={tags.title}
          album={tags.album}
          artist={tags.artist || tags.album_artist}
          circle={tags.circle}
          offline={offline}
        />
      </div>
    </section>
  );
}

function ArchiveStatus({ archived }: { archived: boolean }): ReactElement {
  return (
    <span className={`tag ${archived ? "tag-ok" : "tag-muted"}`}>
      {archived ? "已归档" : "待执行"}
    </span>
  );
}

/** 展示当前专辑或归档分轨，关闭动画期间保留内容并禁用交互。 */
export function RightDrawer({ selection, ...props }: Props): ReactElement {
  return (
    <AnimatePresence>
      {selection && (
        <DrawerPanel key="details" {...props} selection={selection} />
      )}
    </AnimatePresence>
  );
}

function DrawerPanel({
  selection: item,
  state,
  onClose,
  onSelectTrack,
  onPinAliasAndReplan,
  onFilterByCircle,
  onFilterByArtist,
}: Props & { selection: NonNullable<DrawerSelection> }): ReactElement {
  const present = useIsPresent();
  const reduceMotion = useReducedMotion();
  const drawer = useRef<HTMLElement>(null);
  const catalog = item.kind === "catalog" ? item.album : null;
  const album =
    item.kind === "track" ? state?.plan?.albums[item.albumIdx] : null;
  const track = item.kind === "track" ? album?.tracks[item.trackIdx] : null;
  const albumKey = catalog
    ? `${catalog.provider}:${catalog.album_id}`
    : album?.album_key;

  useEffect(() => {
    drawer.current?.scrollTo(0, 0);
  }, [albumKey]);

  return (
    <motion.aside
      ref={drawer}
      className="drawer"
      aria-label={catalog ? "专辑详情" : "归档分轨详情"}
      aria-hidden={!present}
      inert={!present}
      initial={reduceMotion ? false : { x: "100%", opacity: 0 }}
      animate={{ x: "0%", opacity: 1 }}
      exit={{ x: reduceMotion ? "0%" : "100%", opacity: 0 }}
      transition={
        reduceMotion
          ? { duration: 0 }
          : {
              duration: present ? 0.28 : 0.22,
              ease: present ? [0.22, 1, 0.36, 1] : [0.42, 0, 0.58, 1],
            }
      }
    >
      <div className="drawer-toolbar">
        <div className="drawer-labels mono">
          {catalog && (
            <>
              #{catalog.album_id}
              <span className="tag tag-info">{catalog.provider}</span>
            </>
          )}
          {item.kind === "track" && album && track && state && (
            <>
              {track.tags.catalog_number || album.album_key.slice(0, 12)}
              <ArchiveStatus
                archived={
                  state.track_exists[`${item.albumIdx}:${item.trackIdx}`] ===
                  true
                }
              />
              {album.cue_detected_encoding &&
                album.cue_detected_encoding.toUpperCase() !== "UTF-8" && (
                  <span className="tag tag-warn">
                    {album.cue_detected_encoding}
                  </span>
                )}
            </>
          )}
        </div>
        <ActionButton
          type="button"
          className="icon-button"
          onClick={onClose}
          aria-label="关闭详情"
          title="关闭 (Esc)"
        >
          <Icon name="close" />
        </ActionButton>
      </div>

      {catalog && (
        <CatalogDetails
          key={albumKey}
          album={catalog}
          offline={state?.offline === true}
          onFilterByCircle={onFilterByCircle}
          onFilterByArtist={onFilterByArtist}
        />
      )}

      {item.kind === "track" && state && album && track && (
        <>
          <AlbumHeader
            title={track.tags.album}
            cover={
              state.cover_exists[String(item.albumIdx)]
                ? `/api/cover?album=${item.albumIdx}`
                : album.matched_metadata?.cover_url
            }
            circle={track.tags.circle}
            artist={track.tags.album_artist}
            event={track.tags.event}
            date={track.tags.date}
            sourceUrl={track.tags.metadata_url}
            onFilterByCircle={onFilterByCircle}
            onFilterByArtist={onFilterByArtist}
          >
            <div>
              <dt>音轨</dt>
              <dd>{album.tracks.length}</dd>
            </div>
            <div>
              <dt>来源</dt>
              <dd>{track.tags.metadata_source || "本地 CUE / 目录推断"}</dd>
            </div>
            {album.matched_metadata && (
              <div>
                <dt>匹配度</dt>
                <dd>{Math.round(album.matched_metadata.confidence * 100)}%</dd>
              </div>
            )}
          </AlbumHeader>

          <TrackMetadata
            key={`${album.album_key}:${item.trackIdx}`}
            album={album}
            track={track}
            offline={state.offline === true}
            onFilterByArtist={onFilterByArtist}
          />
          <AliasForm
            key={`${album.album_key}:${item.trackIdx}:${track.tags.circle}`}
            canonical={track.tags.circle ?? ""}
            alias={album.folder_hint.circle || track.tags.circle || ""}
            onPin={onPinAliasAndReplan}
          />

          <section className="drawer-section">
            <h3>本碟分轨列表 ({album.tracks.length})</h3>
            {album.tracks.map((entry, index) => (
              <button
                key={`${entry.disc_number}-${entry.track_number}`}
                type="button"
                className="tree-track"
                aria-current={index === item.trackIdx}
                onClick={() => onSelectTrack(item.albumIdx, index)}
              >
                <span className="tree-track-row">
                  <span className="tree-track-name" title={entry.tags.title}>
                    <span className="mono muted">
                      {String(entry.track_number).padStart(2, "0")}.{" "}
                    </span>
                    {entry.tags.title}
                  </span>
                  <ArchiveStatus
                    archived={
                      state.track_exists[`${item.albumIdx}:${index}`] === true
                    }
                  />
                </span>
                {entry.tags.original_title && (
                  <span className="tree-track-sub">
                    原曲 {entry.tags.original_title}
                    {entry.tags.original_artist &&
                      ` · ${entry.tags.original_artist}`}
                  </span>
                )}
              </button>
            ))}
          </section>
        </>
      )}

      {item.kind === "track" && !track && (
        <p className="muted">计划已更新，请重新选择分轨。</p>
      )}
    </motion.aside>
  );
}
