import {
  AnimatePresence,
  motion,
  useIsPresent,
  useReducedMotion,
} from "motion/react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { FormEvent, ReactElement, ReactNode } from "react";
import {
  CATALOG_ONLY,
  fetchCatalogTracks,
  formatCueSec,
  formatDurationSec,
} from "../api";
import { extraCompany, providerLabel } from "../credits";
import { textLanguage } from "../language";
import { albumCircle, timelineKey } from "../timeline";
import type {
  AlbumPlan,
  CatalogAlbumRow,
  CatalogCredit,
  CatalogSelection,
  CatalogTrackRow,
  TimelineSource,
  DrawerSelection,
  PlannedTrack,
  UiStatePayload,
} from "../types";
import { ArtistDetail } from "./ArtistDetail";
import { animateAlbum } from "./albumMotion";
import { AlbumCredits, TrackCredits } from "./CatalogCredits";
import { ReleaseTimeline } from "./ReleaseTimeline";
import { Icon } from "../components/Icon";
import { TimelineLink } from "../components/LibraryControls";
import { ActionButton } from "../components/MotionControls";
import { RelatedAlbums } from "./RelatedAlbums";
import { StreamingLinks } from "./StreamingLinks";
import "./drawer.css";

interface CreditFilters {
  onFilterByCircle: (circle: string) => void;
  onFilterByArtist: (artist: string) => void;
}

type OpenAlbum = (album: CatalogAlbumRow, origin: HTMLElement) => void;

interface Props extends CreditFilters {
  selection: DrawerSelection;
  state: UiStatePayload | null;
  onClose: () => void;
  onSelectTrack: (albumIdx: number, trackIdx: number) => void;
  onPinAliasAndReplan: (canonical: string, alias: string) => Promise<void>;
}

interface TrackDrawerProps extends Props {
  selection: Extract<DrawerSelection, { kind: "track" }>;
}

interface HeaderProps extends CreditFilters {
  title: string;
  cover?: string | null;
  circle?: string | null;
  onOpenCircle?: () => void;
  onCircleProfile?: () => void;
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
  label: "社团" | "专辑艺术家" | "歌手" | "作者";
  name?: string | null;
  onFilter: (name: string) => void;
}): ReactElement | null {
  if (!name?.trim()) return null;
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
              aria-label={`按${label}筛选 ${credit.trim()}`}
              lang={textLanguage(credit)}
              onClick={() => onFilter(credit.trim())}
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
  onOpenCircle,
  onCircleProfile,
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
          <h2 className="drawer-title" lang={textLanguage(title)}>
            {title}
          </h2>
          <dl className="drawer-meta">
            {circle && onOpenCircle ? (
              <div>
                <dt>社团</dt>
                <dd className="drawer-circle">
                  <TimelineLink name={circle} onOpen={onOpenCircle} />
                  {onCircleProfile && (
                    <button
                      type="button"
                      className="icon-button"
                      aria-label={`查看社团资料 ${circle}`}
                      title="查看社团资料"
                      onClick={onCircleProfile}
                    >
                      <Icon name="users" />
                    </button>
                  )}
                  <button
                    type="button"
                    className="icon-button"
                    title="按社团筛选"
                    aria-label={`按社团筛选 ${circle}`}
                    onClick={() => onFilterByCircle(circle)}
                  >
                    <Icon name="search" />
                  </button>
                </dd>
              </div>
            ) : (
              <CreditRow
                label="社团"
                name={circle}
                onFilter={onFilterByCircle}
              />
            )}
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
                <dd lang={textLanguage(event)}>{event}</dd>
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
  onCredit,
  onOpenRelated,
  onOpenTimeline,
  onFilterByCircle,
  onFilterByArtist,
}: CreditFilters & {
  album: CatalogAlbumRow;
  offline: boolean;
  onCredit: (credit: CatalogCredit) => void;
  onOpenRelated: OpenAlbum;
  onOpenTimeline: (source: TimelineSource) => void;
}): ReactElement {
  const [tracks, setTracks] = useState<CatalogTrackRow[] | null>(null);
  const [error, setError] = useState("");
  const { provider, album_id: albumId } = album;
  const circle = albumCircle(album);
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

  const count = tracks?.length || album.track_count;
  const label = extraCompany(album, "label");
  const publisher = extraCompany(album, "publisher");
  const duration =
    album.duration_seconds && album.duration_seconds > 0
      ? formatDurationSec(album.duration_seconds)
      : album.duration_raw?.trim();
  const hasMatch =
    match &&
    tracks?.some(
      (track) =>
        track.disc_number === match.disc_number &&
        track.track_number === match.track_number,
    );

  return (
    <>
      <AlbumHeader
        title={album.title}
        cover={album.cover_url}
        circle={circle?.name}
        onOpenCircle={circle ? () => onOpenTimeline(circle) : undefined}
        onCircleProfile={
          circle?.artistId
            ? () =>
                onCredit({
                  role: "circle",
                  name: circle.name,
                  artist_id: circle.artistId,
                })
            : undefined
        }
        event={album.event_name}
        date={album.release_date}
        sourceUrl={album.source_url}
        onFilterByCircle={onFilterByCircle}
        onFilterByArtist={onFilterByArtist}
      >
        {album.catalog_number?.trim() && (
          <div>
            <dt>盘号</dt>
            <dd>{album.catalog_number}</dd>
          </div>
        )}
        <div>
          <dt>音轨</dt>
          <dd>
            {count}
            {album.disc_count && album.disc_count > 1
              ? ` · ${album.disc_count} 碟`
              : ""}
          </dd>
        </div>
        {duration && (
          <div>
            <dt>总时长</dt>
            <dd>{duration}</dd>
          </div>
        )}
        {label && (
          <div className="album-company">
            <dt>厂牌</dt>
            <dd lang={textLanguage(label)}>{label}</dd>
          </div>
        )}
        {publisher && (
          <div className="album-company">
            <dt>发行商</dt>
            <dd lang={textLanguage(publisher)}>{publisher}</dd>
          </div>
        )}
      </AlbumHeader>
      <RelatedAlbums album={album} onOpenAlbum={onOpenRelated} />
      <AlbumCredits
        album={album}
        onCredit={onCredit}
        onOpenTimeline={onOpenTimeline}
        onFilterByArtist={onFilterByArtist}
      />
      <StreamingLinks
        album={album.title}
        artist={album.album_artist}
        circle={album.circle}
        offline={offline}
      />
      <section className="drawer-section" ref={trackList}>
        <div className="track-heading">
          <h3>曲目列表 ({count})</h3>
          {hasMatch && (
            <button
              className="credit-link"
              type="button"
              onClick={() =>
                trackList.current
                  ?.querySelector('[aria-current="true"]')
                  ?.scrollIntoView({ block: "center" })
              }
            >
              定位匹配曲目
            </button>
          )}
        </div>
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
                <span lang={textLanguage(track.title)}>{track.title}</span>
              </span>
              {track.duration_seconds && track.duration_seconds > 0 ? (
                <span className="mono muted">
                  {formatDurationSec(track.duration_seconds)}
                </span>
              ) : null}
            </div>
            {track.artist &&
              !track.credits?.some(({ name }) => name === track.artist) && (
                <dl className="drawer-meta">
                  <CreditRow
                    label="作者"
                    name={track.artist}
                    onFilter={onFilterByArtist}
                  />
                </dl>
              )}
            <TrackCredits
              provider={provider}
              credits={track.credits ?? []}
              onCredit={onCredit}
              onOpenTimeline={onOpenTimeline}
            />
            {track.original_title && (
              <div className="tree-track-sub">
                原曲{" "}
                {track.original_url ? (
                  <a
                    href={track.original_url}
                    target="_blank"
                    rel="noreferrer"
                    lang={textLanguage(track.original_title)}
                  >
                    {track.original_title}
                  </a>
                ) : (
                  <span lang={textLanguage(track.original_title)}>
                    {track.original_title}
                  </span>
                )}
              </div>
            )}
            {(track.original_artist || track.original_work) && (
              <div
                className="tree-track-sub"
                lang={
                  textLanguage(track.original_artist) ??
                  textLanguage(track.original_work)
                }
              >
                {[track.original_artist, track.original_work]
                  .filter(Boolean)
                  .join(" · ")}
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

function DetailToolbar({
  children,
  onClose,
}: {
  children: ReactNode;
  onClose: () => void;
}): ReactElement {
  return (
    <div className="drawer-toolbar">
      <div className="drawer-labels mono">{children}</div>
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
  );
}

type DetailPanel =
  | { kind: "album"; album: CatalogAlbumRow }
  | {
      kind: "artist";
      provider: string;
      artistId: string;
      creditedName: string;
    };

function AlbumDialog({
  album,
  offline,
  onClose,
  origin,
  parent,
  onOpenRelated,
  onOpenTimeline,
  ...filters
}: CreditFilters & {
  album: CatalogAlbumRow;
  offline: boolean;
  onClose: () => void;
  origin?: HTMLElement;
  parent?: CatalogSelection;
  onOpenRelated: OpenAlbum;
  onOpenTimeline: (source: TimelineSource) => void;
}): ReactElement {
  const dialog = useRef<HTMLDialogElement>(null);
  const reduced = useReducedMotion();
  const animation = useRef<Animation | undefined>(undefined);
  const [panels, setPanels] = useState<DetailPanel[]>([
    { kind: "album", album },
  ]);
  const previousFocus = useRef<Element[]>([]);
  const nested = panels.length > 1;

  function openTimeline(source: TimelineSource): void {
    if (
      parent?.kind === "timeline" &&
      timelineKey(parent.source) === timelineKey(source)
    ) {
      dismiss();
      return;
    }
    onOpenTimeline(source);
  }

  function dismiss(): void {
    const element = dialog.current;
    if (!element || !origin || reduced || nested) return onClose();
    if (element.dataset.closing) return;
    element.dataset.closing = "true";
    const entry = animation.current;
    if (entry?.playState === "running") {
      entry.reverse();
      entry.onfinish = onClose;
      return;
    }
    const exit = animateAlbum(element, origin, "close");
    if (!exit) return onClose();
    animation.current = exit;
    exit.onfinish = onClose;
  }

  function push(panel: DetailPanel): void {
    previousFocus.current.push(document.activeElement ?? document.body);
    setPanels((history) => [...history, panel]);
  }

  function back(): void {
    setPanels((history) => history.slice(0, -1));
  }

  function openCredit(provider: string, credit: CatalogCredit): void {
    const artistId = credit.artist_id?.trim();
    if (!artistId) {
      filters.onFilterByArtist(credit.name);
      return;
    }
    push({ kind: "artist", provider, artistId, creditedName: credit.name });
  }

  useLayoutEffect(() => {
    const panel = dialog.current;
    if (!panel) return;
    panel.showModal();
    if (origin && !reduced)
      animation.current = animateAlbum(panel, origin, "open");
    // Close before unmount so the browser restores the opener's focus.
    return () => {
      animation.current?.cancel();
      panel.close();
    };
  }, [origin, reduced]);

  useLayoutEffect(() => {
    const history = previousFocus.current;
    if (history.length === panels.length) {
      const target = history.pop();
      if (target instanceof HTMLElement && target.isConnected) {
        target.focus({ preventScroll: true });
        return;
      }
    }
    if (nested)
      dialog.current
        ?.querySelector<HTMLButtonElement>(".drawer:not([hidden]) .detail-back")
        ?.focus({ preventScroll: true });
  }, [panels, nested]);

  return (
    <dialog
      ref={dialog}
      className="album-dialog"
      data-from-cover={origin ? "true" : undefined}
      aria-label={panels.at(-1)?.kind === "artist" ? "署名资料" : "专辑详情"}
      onKeyDown={(event) => {
        if (nested || parent || event.key === "Escape") event.stopPropagation();
      }}
      onCancel={(event) => {
        event.preventDefault();
        if (nested) back();
        else dismiss();
      }}
      onClick={(event) => {
        event.stopPropagation();
        if (event.target === event.currentTarget) dismiss();
      }}
    >
      {panels.map((panel, depth) => (
        <div
          className="drawer"
          hidden={depth !== panels.length - 1}
          key={depth}
        >
          <DetailToolbar onClose={dismiss}>
            {!depth && parent && (
              <button type="button" className="detail-back" onClick={dismiss}>
                <Icon name="left" />
                {parent.kind === "timeline" ? "返回时间线" : "返回相关专辑"}
              </button>
            )}
            {depth > 0 && (
              <button type="button" className="detail-back" onClick={back}>
                <Icon name="left" /> 返回
              </button>
            )}
            {panel.kind === "album" ? (
              <>
                #{panel.album.album_id}
                <span className="tag tag-info">
                  {providerLabel(panel.album.provider)}
                </span>
              </>
            ) : (
              "署名资料"
            )}
          </DetailToolbar>
          {panel.kind === "album" ? (
            <CatalogDetails
              album={panel.album}
              offline={offline}
              onOpenRelated={onOpenRelated}
              onOpenTimeline={openTimeline}
              onCredit={(credit) => openCredit(panel.album.provider, credit)}
              {...filters}
            />
          ) : (
            <ArtistDetail
              provider={panel.provider}
              artistId={panel.artistId}
              creditedName={panel.creditedName}
              onOpenAlbum={(work) => push({ kind: "album", album: work })}
              onSearch={filters.onFilterByArtist}
              onOpenTimeline={openTimeline}
            />
          )}
        </div>
      ))}
    </dialog>
  );
}

function CatalogDialogs({
  selection,
  onClose,
  ...props
}: CreditFilters & {
  selection: CatalogSelection;
  offline: boolean;
  onClose: () => void;
}): ReactElement {
  const [stack, setStack] = useState<CatalogSelection[]>([]);
  const layers = [selection, ...stack];
  const push = (next: CatalogSelection): void =>
    setStack((history) => [...history, next]);
  const openAlbum: OpenAlbum = (album, origin) =>
    push({ kind: "catalog", album, origin });
  const pop = (): void => setStack((history) => history.slice(0, -1));

  // Keep each underlying native dialog mounted for scroll and focus restoration.
  return (
    <>
      {layers.map((item, depth) => {
        const close = depth ? pop : onClose;
        if (item.kind === "timeline") {
          return (
            <ReleaseTimeline
              key={depth}
              source={item.source}
              onClose={close}
              onOpenAlbum={openAlbum}
            />
          );
        }
        const parent = layers[depth - 1];
        return (
          <AlbumDialog
            key={depth}
            {...props}
            album={item.album}
            origin={item.origin}
            onClose={close}
            parent={parent}
            onOpenRelated={openAlbum}
            onOpenTimeline={(source) => push({ kind: "timeline", source })}
          />
        );
      })}
    </>
  );
}

/** 曲库专辑在模态框内展示，归档分轨在侧栏内展示。 */
export function RightDrawer({ selection, ...props }: Props): ReactElement {
  if (selection && selection.kind !== "track") {
    const key =
      selection.kind === "timeline"
        ? timelineKey(selection.source)
        : selection.album.provider + ":" + selection.album.album_id;
    return (
      <CatalogDialogs
        key={selection.kind + ":" + key}
        selection={selection}
        offline={CATALOG_ONLY || props.state?.offline === true}
        onClose={props.onClose}
        onFilterByCircle={props.onFilterByCircle}
        onFilterByArtist={props.onFilterByArtist}
      />
    );
  }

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
}: TrackDrawerProps): ReactElement {
  const present = useIsPresent();
  const reduceMotion = useReducedMotion();
  const drawer = useRef<HTMLElement>(null);
  const album = state?.plan?.albums[item.albumIdx];
  const track = album?.tracks[item.trackIdx];

  useEffect(() => {
    drawer.current?.scrollTo(0, 0);
  }, [album?.album_key]);

  return (
    <motion.aside
      ref={drawer}
      className="drawer"
      aria-label="归档分轨详情"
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
      <DetailToolbar onClose={onClose}>
        {album && track && state && (
          <>
            {track.tags.catalog_number || album.album_key.slice(0, 12)}
            <ArchiveStatus
              archived={
                state.track_exists[`${item.albumIdx}:${item.trackIdx}`] === true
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
      </DetailToolbar>

      {state && album && track && (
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

      {!track && <p className="muted">计划已更新，请重新选择分轨。</p>}
    </motion.aside>
  );
}
