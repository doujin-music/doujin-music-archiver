import { useEffect, useRef, useState } from "react";
import type { ReactElement } from "react";
import { fetchStreamingLinks } from "../api";
import type { StreamingQuery, StreamingResult } from "../types";
import { Icon } from "../components/Icon";
import { ActionButton } from "../components/MotionControls";
import "./streaming.css";

interface Props extends StreamingQuery {
  offline: boolean;
}

type Lookup =
  | { status: "idle" | "loading" }
  | { status: "ready"; results: StreamingResult[] }
  | { status: "error"; message: string };

function PlatformLink({
  result,
  isTrack,
}: {
  result: StreamingResult;
  isTrack: boolean;
}): ReactElement {
  if (result.status !== "matched") {
    return (
      <p className="muted">
        {result.platform} ·{" "}
        {result.status === "failed" ? "查询失败" : "未找到匹配项"}
      </p>
    );
  }
  return (
    <a
      className="stream-match"
      href={result.url}
      target="_blank"
      rel="noreferrer"
    >
      <strong>
        {result.platform} · {isTrack ? "听这首歌" : "查看专辑"}
        <Icon name="external" />
      </strong>
      <span>
        {result.title} · {result.artist}
        {isTrack && ` · 《${result.album}》`}
      </span>
    </a>
  );
}

function SearchLinks({
  title,
  album,
  artist,
  circle,
}: StreamingQuery): ReactElement {
  const term = encodeURIComponent(
    [title || album, artist || circle].filter(Boolean).join(" "),
  );
  return (
    <div className="stream-search">
      <span className="muted">手动搜索</span>
      <a
        href={`https://open.spotify.com/search/${term}`}
        target="_blank"
        rel="noreferrer"
      >
        Spotify
      </a>
      <a
        href={`https://music.youtube.com/search?q=${term}`}
        target="_blank"
        rel="noreferrer"
      >
        YouTube Music
      </a>
      <a
        href={`https://music.163.com/#/search/m/?s=${term}&type=${title ? 1 : 10}`}
        target="_blank"
        rel="noreferrer"
      >
        网易云音乐
      </a>
    </div>
  );
}

/** Check a single album or track only after the user opens its links. */
export function StreamingLinks({ offline, ...query }: Props): ReactElement {
  const [expanded, setExpanded] = useState(false);
  const [lookup, setLookup] = useState<Lookup>({ status: "idle" });
  const request = useRef<AbortController | null>(null);
  const { album, title, artist, circle } = query;

  useEffect(() => {
    setExpanded(false);
    setLookup({ status: "idle" });
    return () => request.current?.abort();
  }, [album, title, artist, circle, offline]);

  async function search(): Promise<void> {
    const controller = new AbortController();
    request.current = controller;
    setLookup({ status: "loading" });
    try {
      const results = await fetchStreamingLinks(query, controller.signal);
      if (!controller.signal.aborted) setLookup({ status: "ready", results });
    } catch (error) {
      if (controller.signal.aborted) return;
      setLookup({
        status: "error",
        message: error instanceof Error ? error.message : String(error),
      });
    }
  }

  const canRetry =
    lookup.status === "error" ||
    (lookup.status === "ready" &&
      lookup.results.some((item) => item.status === "failed"));

  return (
    <div className="streaming">
      <ActionButton
        type="button"
        className="stream-trigger"
        aria-expanded={expanded}
        title={
          offline
            ? "离线模式，仅显示手动搜索入口"
            : "使用作品名和署名查询 Apple Music 日本区与 Deezer"
        }
        onClick={() => {
          setExpanded(!expanded);
          if (!expanded && !offline && lookup.status === "idle") void search();
        }}
      >
        <Icon name="search" />
        {expanded ? "收起流媒体" : "查找流媒体"}
      </ActionButton>
      {expanded && (
        <div className="stream-results">
          {offline ? (
            <p className="muted">
              离线模式下不查询平台。手动搜索会打开外部网站。
            </p>
          ) : (
            <div className="stream-status" aria-live="polite">
              {lookup.status === "loading" && (
                <p>正在查询 Apple Music 日本区和 Deezer…</p>
              )}
              {lookup.status === "error" && (
                <p role="alert">查询失败，{lookup.message}</p>
              )}
              {lookup.status === "ready" && (
                <>
                  {lookup.results.map((result) => (
                    <PlatformLink
                      key={result.platform}
                      result={result}
                      isTrack={Boolean(title)}
                    />
                  ))}
                  {lookup.results.some((item) => item.status === "matched") && (
                    <p className="muted">
                      请核对版本，可听范围取决于地区和订阅。
                    </p>
                  )}
                </>
              )}
              {canRetry && (
                <ActionButton type="button" onClick={search}>
                  重新查询
                </ActionButton>
              )}
            </div>
          )}
          <SearchLinks {...query} />
        </div>
      )}
    </div>
  );
}
