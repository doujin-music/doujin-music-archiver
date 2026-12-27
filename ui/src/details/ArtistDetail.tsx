import { useEffect, useRef, useState } from "react";
import type { ReactElement } from "react";
import { fetchArtistPage } from "../api";
import { providerLabel, roleLabel } from "../credits";
import { textLanguage } from "../language";
import { performerTimeline } from "../timeline";
import type {
  ArtistPage,
  CatalogAlbumRow,
  CatalogSort,
  TimelineSource,
} from "../types";
import { Icon } from "../components/Icon";
import { Pagination } from "../components/LibraryControls";
import "./artist.css";

interface Props {
  provider: string;
  artistId: string;
  creditedName: string;
  onOpenAlbum: (album: CatalogAlbumRow) => void;
  onOpenTimeline: (source: TimelineSource) => void;
  onSearch: (name: string) => void;
}

interface Query {
  role: string;
  offset: number;
  sort: Exclude<CatalogSort, "">;
}

const PAGE_SIZE = 24;

// An artist's identity can differ from the role on a particular work.
const ARTIST_TYPES = new Map([
  ["person", "个人"],
  ["otherindividual", "其他个人"],
  ["company", "公司"],
  ["group", "组合"],
  ["othergroup", "其他组合"],
  ["band", "乐队"],
  ["circle", "社团"],
  ["label", "厂牌"],
  ["producer", "制作人"],
  ["lyricist", "作词人"],
  ["instrumentalist", "演奏者"],
  ["vocalist", "歌手"],
  ["othervocalist", "其他歌手"],
  ["utaite", "唱见"],
  ["coverartist", "翻唱制作人"],
  ["illustrator", "插画师"],
  ["animator", "动画师"],
  ["designer", "设计师"],
  ["character", "角色"],
  ["othervoicesynthesizer", "其他合成音源"],
  ["vocaloid", "VOCALOID 音源"],
  ["synthesizerv", "Synthesizer V 音源"],
  ["acevirtualsinger", "ACE 虚拟歌手"],
  ["aivoice", "A.I.VOICE 音源"],
  ["voiceroid", "VOICEROID 音源"],
  ["unknown", "类型未标注"],
]);

function artistType(value: string): string {
  if (/^(utau|voisona|cevio|voicevox|neutrino|newtype)$/i.test(value)) {
    return value + " 音源";
  }
  return ARTIST_TYPES.get(value.toLowerCase()) ?? value;
}

function webUrl(value?: string | null): string | undefined {
  if (!value || !URL.canParse(value)) return;
  const url = new URL(value);
  if (url.username || url.password) return;
  if (url.protocol === "https:" || url.protocol === "http:") return url.href;
}

function Artwork({ url }: { url?: string | null }): ReactElement {
  const src = webUrl(url);
  return (
    <span className="artist-art">
      <Icon name="headphones" />
      {src && (
        <img
          key={src}
          src={src}
          alt=""
          loading="lazy"
          referrerPolicy="no-referrer"
          onError={(event) => {
            event.currentTarget.hidden = true;
          }}
        />
      )}
    </span>
  );
}

function Biography({ text }: { text: string }): ReactElement {
  const paragraph = useRef<HTMLParagraphElement>(null);
  const [expanded, setExpanded] = useState(false);
  const [truncated, setTruncated] = useState(false);
  useEffect(() => {
    const node = paragraph.current;
    if (!node || expanded) return;
    const observer = new ResizeObserver(() => {
      setTruncated(node.scrollHeight > node.clientHeight);
    });
    observer.observe(node);
    return () => observer.disconnect();
  }, [expanded, text]);
  return (
    <div className="artist-bio muted">
      <p
        ref={paragraph}
        lang={textLanguage(text)}
        className={expanded ? undefined : "collapsed"}
      >
        {text}
      </p>
      {truncated && (
        <button
          className="credit-link"
          type="button"
          aria-expanded={expanded}
          onClick={() => setExpanded(!expanded)}
        >
          {expanded ? "收起简介" : "展开详情"}
        </button>
      )}
    </div>
  );
}

function ArtistHeader({
  artist,
  creditedName,
}: {
  artist: ArtistPage["artist"];
  creditedName: string;
}): ReactElement {
  const type = artist.artist_type?.trim();
  const source = [type && artistType(type), providerLabel(artist.provider)]
    .filter(Boolean)
    .join(" · ");
  const href = webUrl(artist.source_url);
  return (
    <header className="artist-header">
      <Artwork url={artist.image_url} />
      <div>
        <h2 className="drawer-title" lang={textLanguage(artist.name)}>
          {artist.name}
        </h2>
        {creditedName !== artist.name && (
          <p>
            署名 · <span lang={textLanguage(creditedName)}>{creditedName}</span>
          </p>
        )}
        {href ? (
          <a href={href} target="_blank" rel="noreferrer">
            {source} <Icon name="external" />
          </a>
        ) : (
          <span className="muted">{source}</span>
        )}
      </div>
      {artist.description?.trim() && <Biography text={artist.description} />}
    </header>
  );
}

/** Browse one source's artist or label, keeping role counts across pages. */
export function ArtistDetail({
  provider,
  artistId,
  creditedName,
  onOpenAlbum,
  onOpenTimeline,
  onSearch,
}: Props): ReactElement {
  const root = useRef<HTMLElement>(null);
  const [query, setQuery] = useState<Query>({
    role: "",
    sort: "release_desc",
    offset: 0,
  });
  const [page, setPage] = useState<ArtistPage | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");

  useEffect(() => {
    const request = new AbortController();
    const { signal } = request;
    root.current?.closest(".drawer")?.scrollTo(0, 0);
    setLoading(true);
    setError("");
    const params = { provider, artistId, limit: PAGE_SIZE, ...query };
    fetchArtistPage(params, signal)
      .then((result) => {
        if (!signal.aborted) setPage(result);
      })
      .catch((reason: unknown) => {
        if (!signal.aborted) {
          setError(reason instanceof Error ? reason.message : String(reason));
        }
      })
      .finally(() => {
        if (!signal.aborted) setLoading(false);
      });
    return () => request.abort();
  }, [provider, artistId, query]);

  if (error) {
    return (
      <section className="artist-error">
        <p role="alert">读取资料失败，{error}</p>
        <button type="button" onClick={() => setQuery({ ...query })}>
          重试
        </button>
        <button type="button" onClick={() => onSearch(creditedName)}>
          按署名「{creditedName}」搜索曲库
        </button>
      </section>
    );
  }

  const all = { role: "", album_count: query.role ? null : page?.total };
  const timelines = page?.roles.flatMap(({ role }) => {
    const source = performerTimeline(provider, {
      role,
      name: page.artist.name,
      artist_id: artistId,
    });
    return source ? [source] : [];
  });
  return (
    <section className="artist-detail" ref={root} aria-busy={loading}>
      {page && (
        <>
          <ArtistHeader artist={page.artist} creditedName={creditedName} />
          {timelines && timelines.length > 0 && (
            <div className="artist-timelines">
              {timelines.map((source) => (
                <button
                  key={source.role}
                  type="button"
                  className="credit-chip"
                  onClick={() => onOpenTimeline(source)}
                >
                  <Icon name="timeline" /> {roleLabel(source.role)}时间线
                </button>
              ))}
            </div>
          )}
          <div className="artist-roles" role="group" aria-label="职务筛选">
            {[all, ...page.roles].map(({ role, album_count }) => (
              <button
                key={role}
                type="button"
                aria-pressed={role === query.role}
                onClick={() => {
                  if (role !== query.role)
                    setQuery({ ...query, role, offset: 0 });
                }}
              >
                {role ? roleLabel(role) : "全部"} {album_count}
              </button>
            ))}
          </div>
          <div className="artist-order">
            <h3>参与作品{!loading && ` · ${page.total} 张`}</h3>
            <select
              aria-label="参与作品排序"
              value={query.sort}
              onChange={(event) => {
                const sort = event.currentTarget.value;
                if (sort === "release_desc" || sort === "release_asc") {
                  setQuery({ ...query, sort, offset: 0 });
                }
              }}
            >
              <option value="release_desc">最新发行</option>
              <option value="release_asc">最早发行</option>
            </select>
          </div>
        </>
      )}
      {loading && (
        <p className="muted" role="status">
          正在读取参与作品…
        </p>
      )}
      {page && !loading && (
        <>
          {page.items.length === 0 && <p className="muted">当前没有作品</p>}
          {page.items.map((album) => (
            <button
              type="button"
              className="artist-work"
              key={album.album_id}
              onClick={() => onOpenAlbum(album)}
            >
              <Artwork url={album.cover_url} />
              <span>
                <strong title={album.title} lang={textLanguage(album.title)}>
                  {album.title}
                </strong>
                <span
                  className="muted"
                  lang={textLanguage(album.circle || album.album_artist)}
                >
                  {album.circle ||
                    album.album_artist ||
                    providerLabel(provider)}
                  {" · "}
                  {album.track_count} 首
                  {album.release_date && " · " + album.release_date}
                </span>
              </span>
              <Icon name="right" />
            </button>
          ))}
          <Pagination
            page={page}
            onPageChange={(offset) => setQuery({ ...query, offset })}
          />
        </>
      )}
    </section>
  );
}
