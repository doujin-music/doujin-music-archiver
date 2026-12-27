import { motion, useReducedMotion } from "motion/react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { CSSProperties, ReactElement } from "react";
import { providerLabel, roleLabel } from "../credits";
import { textLanguage } from "../language";
import { fetchTimelineReleases } from "../timeline";
import type { CatalogAlbumRow, TimelineSource } from "../types";
import { Icon } from "../components/Icon";
import { ActionButton } from "../components/MotionControls";
import "./timeline.css";

interface Props {
  source: TimelineSource;
  onOpenAlbum: (album: CatalogAlbumRow, origin: HTMLElement) => void;
  onClose: () => void;
}

const STAGGER_SECONDS = 0.135;
const INTRO_COUNT = 9;

function Release({
  album,
  index,
  onOpenAlbum,
}: Pick<Props, "onOpenAlbum"> & {
  album: CatalogAlbumRow;
  index: number;
}): ReactElement {
  const cover = useRef<HTMLSpanElement>(null);
  const reduced = useReducedMotion();
  const above = index % 2 === 0;
  const delay = index < INTRO_COUNT ? index * STAGGER_SECONDS : 0;
  const style: CSSProperties & { "--tick": string } = { "--tick": delay + "s" };
  const date = album.release_date?.trim() || "日期未知";
  return (
    <motion.li
      className="release"
      style={style}
      initial={reduced ? false : "waiting"}
      whileInView="shown"
      viewport={{ once: true, amount: 0.1 }}
    >
      <motion.span
        aria-hidden="true"
        className="release-point"
        variants={{ waiting: { scale: 0 }, shown: { scale: 1 } }}
        transition={{ delay, type: "spring", stiffness: 340, damping: 18 }}
      />
      <motion.button
        type="button"
        aria-label={`查看 ${album.title} · ${date}`}
        title={album.title}
        className="release-button"
        variants={{
          waiting: { opacity: 0, scale: 0.82, y: above ? 30 : -30 },
          shown: { opacity: 1, scale: 1, y: 0 },
        }}
        transition={{ delay, duration: 0.62, ease: [0.2, 0.85, 0.23, 1] }}
        onClick={() => {
          if (cover.current) onOpenAlbum(album, cover.current);
        }}
      >
        <span className="release-jacket">
          <span className="release-cover" ref={cover}>
            <Icon name="headphones" />
            {album.cover_url && (
              <img
                src={album.cover_url}
                alt=""
                loading="lazy"
                referrerPolicy="no-referrer"
                onLoad={(event) => {
                  event.currentTarget.dataset.loaded = "true";
                }}
                onError={(event) => {
                  event.currentTarget.hidden = true;
                }}
              />
            )}
          </span>
        </span>
        <span className="release-name">
          <strong lang={textLanguage(album.title)}>{album.title}</strong>
          <span>{album.track_count} 轨</span>
        </span>
        <span className="release-date">{date.replaceAll("-", ".")}</span>
      </motion.button>
    </motion.li>
  );
}

function ReleaseRail({
  albums,
  onOpenAlbum,
}: Pick<Props, "onOpenAlbum"> & {
  albums: readonly CatalogAlbumRow[];
}): ReactElement {
  const rail = useRef<HTMLOListElement>(null);
  const slider = useRef<HTMLInputElement>(null);
  const reduced = useReducedMotion();
  const [edges, setEdges] = useState({ start: true, end: false });
  const years = albums.flatMap(({ release_date }) => {
    const year = release_date?.match(/^\d{4}/)?.[0];
    return year ? [year] : [];
  });

  useLayoutEffect(() => {
    const list = rail.current;
    const progress = slider.current;
    if (!list || !progress) return;
    const update = (): void => {
      const max = list.scrollWidth - list.clientWidth;
      const position = list.scrollLeft;
      progress.max = String(max);
      progress.value = String(position);
      progress.style.setProperty(
        "--progress",
        (max ? position / max : 0) * 100 + "%",
      );
      const start = position <= 1;
      const end = position >= max - 1;
      setEdges((prev) =>
        prev.start === start && prev.end === end ? prev : { start, end },
      );
    };
    const resize = new ResizeObserver(update);
    resize.observe(list);
    list.addEventListener("scroll", update);
    update();
    return () => {
      resize.disconnect();
      list.removeEventListener("scroll", update);
    };
  }, [albums.length]);

  function step(direction: -1 | 1): void {
    const list = rail.current;
    if (!list) return;
    list.scrollBy({
      left: direction * list.clientWidth * 0.78,
      behavior: reduced ? "instant" : "smooth",
    });
  }

  return (
    <>
      <ol
        className="release-rail"
        aria-label="按发行时间排列的专辑"
        ref={rail}
        onKeyDown={(event) => {
          const list = event.currentTarget;
          const item = document.activeElement?.closest("li");
          if (!item) return;
          const next = {
            Home: list.firstElementChild,
            End: list.lastElementChild,
            ArrowLeft: item.previousElementSibling,
            ArrowRight: item.nextElementSibling,
          }[event.key];
          if (!next) return;
          event.preventDefault();
          next.querySelector("button")?.focus({ preventScroll: true });
          next.scrollIntoView({
            block: "nearest",
            inline: "center",
            behavior: reduced ? "instant" : "smooth",
          });
        }}
      >
        {albums.map((album, index) => (
          <Release
            key={album.album_id}
            index={index}
            album={album}
            onOpenAlbum={onOpenAlbum}
          />
        ))}
      </ol>
      <div className="release-navigation" hidden={edges.start && edges.end}>
        <ActionButton
          className="icon-button"
          aria-label="向前浏览"
          disabled={edges.start}
          onClick={() => step(-1)}
        >
          <Icon name="left" />
        </ActionButton>
        <span>{years[0]}</span>
        <input
          ref={slider}
          type="range"
          aria-label="时间线位置"
          disabled={edges.start && edges.end}
          onChange={(event) => {
            if (rail.current)
              rail.current.scrollLeft = event.currentTarget.valueAsNumber;
          }}
        />
        <span>{years.at(-1)}</span>
        <ActionButton
          className="icon-button"
          aria-label="向后浏览"
          disabled={edges.end}
          onClick={() => step(1)}
        >
          <Icon name="right" />
        </ActionButton>
      </div>
    </>
  );
}

/** Browse releases for one credit without changing the underlying search. */
export function ReleaseTimeline({
  source,
  onOpenAlbum,
  onClose,
}: Props): ReactElement {
  const dialog = useRef<HTMLDialogElement>(null);
  const [albums, setAlbums] = useState<CatalogAlbumRow[]>([]);
  const [offset, setOffset] = useState(0);
  const [next, setNext] = useState<number | null>(null);
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(true);
  const [retry, setRetry] = useState(0);
  const [replay, setReplay] = useState(0);
  const title =
    source.role === "circle" ? "专辑时间线" : roleLabel(source.role) + "时间线";

  useLayoutEffect(() => {
    const element = dialog.current;
    element?.showModal();
    return () => element?.close();
  }, []);

  useEffect(() => {
    const request = new AbortController();
    setLoading(true);
    setError("");
    fetchTimelineReleases(source, offset, request.signal)
      .then((page) => {
        if (request.signal.aborted) return;
        setAlbums((previous) => [...previous, ...page.albums]);
        setNext(page.nextOffset);
      })
      .catch((err: unknown) => {
        if (!request.signal.aborted)
          setError(err instanceof Error ? err.message : String(err));
      })
      .finally(() => {
        if (!request.signal.aborted) setLoading(false);
      });
    return () => request.abort();
  }, [source, offset, retry]);

  return (
    <dialog
      className="release-timeline"
      ref={dialog}
      aria-label={`${source.name} 的${title}`}
      onKeyDown={(event) => event.stopPropagation()}
      onClick={(event) => {
        event.stopPropagation();
        if (event.target === event.currentTarget) onClose();
      }}
      onCancel={onClose}
    >
      <div className="timeline-body">
        <header className="timeline-header">
          <div>
            <div className="timeline-caption">
              <Icon name="timeline" /> {title}
              <span>{providerLabel(source.provider)}</span>
            </div>
            <h2 lang={textLanguage(source.name)}>{source.name}</h2>
          </div>
          {!!albums.length && (
            <>
              <span className="timeline-count">{albums.length} 张专辑</span>
              <ActionButton
                className="icon-button"
                title="重播时间线"
                aria-label="重播时间线"
                onClick={() => setReplay(replay + 1)}
              >
                <Icon name="refresh" />
              </ActionButton>
            </>
          )}
          <ActionButton
            className="icon-button"
            aria-label="关闭时间线"
            onClick={onClose}
          >
            <Icon name="close" />
          </ActionButton>
        </header>
        {!!albums.length && (
          <ReleaseRail key={replay} albums={albums} onOpenAlbum={onOpenAlbum} />
        )}
        {loading ? (
          <p className="timeline-status" role="status">
            少女加载中<span aria-hidden="true">。。。</span>
          </p>
        ) : error ? (
          <p className="timeline-status" role="alert">
            {error} <button onClick={() => setRetry(retry + 1)}>重试</button>
          </p>
        ) : next !== null ? (
          <p className="timeline-status">
            <button onClick={() => setOffset(next)}>加载更多专辑</button>
          </p>
        ) : (
          !albums.length && <p className="timeline-status">暂无该署名的专辑</p>
        )}
      </div>
    </dialog>
  );
}
