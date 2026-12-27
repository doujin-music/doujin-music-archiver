import { useEffect, useRef, useState } from "react";
import type { ReactElement } from "react";
import { fetchRelatedAlbums } from "../api";
import { roleLabel } from "../credits";
import { textLanguage } from "../language";
import type { CatalogAlbumRow, RelatedAlbum } from "../types";
import { Icon } from "../components/Icon";
import "./related.css";

interface Props {
  album: CatalogAlbumRow;
  onOpenAlbum: (album: CatalogAlbumRow, origin: HTMLElement) => void;
}

const PREVIEW_CREDITS = 2;

function CreditLines({ shared }: Pick<RelatedAlbum, "shared">): ReactElement {
  return (
    <dl>
      {shared.map(({ artist_id, role, name }) => (
        <div key={artist_id}>
          <dt>{roleLabel(role)}</dt>
          <dd lang={textLanguage(name)}>{name}</dd>
        </div>
      ))}
    </dl>
  );
}

function RelatedCard({
  album,
  shared,
  onOpenAlbum,
}: Props & Pick<RelatedAlbum, "shared">): ReactElement {
  const cover = useRef<HTMLSpanElement>(null);
  const extra = shared.length - PREVIEW_CREDITS;
  return (
    <li>
      <span className="related-cover" ref={cover}>
        <Icon name="headphones" />
        {album.cover_url && (
          <img
            src={album.cover_url}
            referrerPolicy="no-referrer"
            alt=""
            loading="lazy"
            onError={(event) => {
              event.currentTarget.hidden = true;
            }}
          />
        )}
      </span>
      <div>
        <button
          type="button"
          className="related-title"
          aria-label={`查看相关专辑 ${album.title}`}
          onClick={() => {
            if (cover.current) onOpenAlbum(album, cover.current);
          }}
        >
          <strong lang={textLanguage(album.title)}>{album.title}</strong>
          {album.release_date && <span>{album.release_date}</span>}
        </button>
        <CreditLines shared={shared.slice(0, PREVIEW_CREDITS)} />
        {extra > 0 && (
          <details className="related-more">
            <summary>另有 {extra} 项共同署名</summary>
            <CreditLines shared={shared.slice(PREVIEW_CREDITS)} />
          </details>
        )}
      </div>
    </li>
  );
}

/** Defer the indexed lookup until the listener opens this section. */
export function RelatedAlbums({ album, onOpenAlbum }: Props): ReactElement {
  const [attempt, setAttempt] = useState(0);
  const [items, setItems] = useState<RelatedAlbum[] | null>(null);
  const [error, setError] = useState("");
  const { provider, album_id: albumId } = album;

  useEffect(() => {
    if (!attempt) return;
    const request = new AbortController();
    const { signal } = request;
    setError("");
    fetchRelatedAlbums(provider, albumId, signal)
      .then((result) => {
        if (!signal.aborted) setItems(result);
      })
      .catch((reason: unknown) => {
        if (!signal.aborted)
          setError(reason instanceof Error ? reason.message : String(reason));
      });
    return () => request.abort();
  }, [provider, albumId, attempt]);

  return (
    <details
      className="related-albums"
      onToggle={(event) => {
        if (event.currentTarget.open && !attempt) setAttempt(1);
      }}
    >
      <summary>
        <Icon name="grid" />
        相关专辑{items?.length ? ` · ${items.length}` : ""}
        <Icon name="right" />
      </summary>
      {error ? (
        <div className="related-status" role="alert">
          读取相关专辑失败，{error}
          <button type="button" onClick={() => setAttempt(attempt + 1)}>
            重试
          </button>
        </div>
      ) : !items ? (
        <p className="related-status" role="status">
          正在查找共同署名…
        </p>
      ) : !items.length ? (
        <p className="related-status" role="status">
          暂无可匹配的共同署名
        </p>
      ) : (
        <ol aria-label="按共同署名排序的相关专辑">
          {items.map((item) => (
            <RelatedCard
              key={item.album.album_id}
              {...item}
              onOpenAlbum={onOpenAlbum}
            />
          ))}
        </ol>
      )}
    </details>
  );
}
