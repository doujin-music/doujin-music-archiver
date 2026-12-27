import { useEffect, useRef, useState } from "react";
import type { ReactElement } from "react";
import { fetchArtistPage } from "../api";
import { providerLabel, roleLabel } from "../credits";
import { textLanguage } from "../language";
import type {
  ArtistPage,
  CatalogAlbumRow,
  CatalogSort,
  TimelineSource,
} from "../types";
import { Icon } from "../components/Icon";
import { Pagination } from "../components/LibraryControls";
import { ArtistProfile, webUrl } from "./ArtistProfile";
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

/** Browse one source's artist or label, keeping role counts across pages. */
export function ArtistDetail({
  provider,
  artistId,
  creditedName,
  onOpenAlbum,
  onOpenTimeline,
  onSearch,
}: Props): ReactElement {
  const works = useRef<HTMLDivElement>(null);
  const [albumCount, setAlbumCount] = useState(0);
  const [grid, setGrid] = useState<boolean>();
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
    works.current?.scrollIntoView({ block: "nearest" });
    setLoading(true);
    setError("");
    const params = { provider, artistId, limit: PAGE_SIZE, ...query };
    fetchArtistPage(params, signal)
      .then((result) => {
        if (signal.aborted) return;
        if (!query.role) setAlbumCount(result.total);
        setPage(result);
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

  const all = { role: "", album_count: albumCount };
  const showCovers = grid ?? page?.items.some((album) => album.cover_url);
  return (
    <section className="artist-detail" aria-busy={loading}>
      {page && (
        <>
          <ArtistProfile
            page={page}
            creditedName={creditedName}
            albumCount={albumCount}
            onOpenTimeline={onOpenTimeline}
          />
          <div ref={works} className="artist-order">
            <h3>参与作品</h3>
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
            <button
              className="icon-button"
              type="button"
              aria-label={showCovers ? "切换至作品列表" : "切换至封面网格"}
              title={showCovers ? "作品列表" : "封面网格"}
              onClick={() => setGrid(!showCovers)}
            >
              <Icon name={showCovers ? "list" : "grid"} />
            </button>
          </div>
          {page.roles.length > 1 && (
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
                  {role ? roleLabel(role) : "全部"}{" "}
                  <span>{album_count.toLocaleString("zh-CN")}</span>
                </button>
              ))}
            </div>
          )}
        </>
      )}
      {loading && (
        <p className="artist-loading" role="status">
          少女加载中<span aria-hidden="true">。。。</span>
        </p>
      )}
      {page && !loading && (
        <>
          {page.items.length === 0 && <p className="muted">当前没有作品</p>}
          <div className={showCovers ? "artist-works covers" : "artist-works"}>
            {page.items.map((album) => (
              <button
                type="button"
                className="artist-work"
                key={album.album_id}
                onClick={() => onOpenAlbum(album)}
              >
                <Artwork url={album.cover_url} />
                <span className="artist-work-details">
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
                  </span>
                  <span className="artist-work-date">
                    {[
                      album.release_date?.replaceAll("-", "."),
                      album.track_count > 0 && `${album.track_count} 首`,
                    ]
                      .filter(Boolean)
                      .join(" · ")}
                  </span>
                </span>
                <Icon name="right" />
              </button>
            ))}
          </div>
          <Pagination
            page={page}
            onPageChange={(offset) => setQuery({ ...query, offset })}
          />
        </>
      )}
    </section>
  );
}
