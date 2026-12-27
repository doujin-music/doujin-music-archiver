import { useId, useLayoutEffect, useRef, useState } from "react";
import type { ReactElement, ReactNode } from "react";
import { Icon } from "../components/Icon";
import { providerLabel, roleLabel } from "../credits";
import { textLanguage } from "../language";
import type { ArtistPage, TimelineSource } from "../types";

type Artist = ArtistPage["artist"];

const LICENSE = "https://creativecommons.org/licenses/by-sa/4.0/";
const SUMMARY_ROLES = 3;
const WIKI_LANGUAGES = new Map([
  ["zh", "中文"],
  ["ja", "日文"],
  ["en", "英文"],
]);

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

/** Only expose direct web links without embedded credentials. */
export function webUrl(value?: string | null): string | undefined {
  if (!value || !URL.canParse(value)) return;
  const url = new URL(value);
  if (url.username || url.password) return;
  if (url.protocol === "https:" || url.protocol === "http:") return url.href;
}

function RecordPortrait({ artist }: { artist: Artist }): ReactElement {
  const image = webUrl(artist.image_url);
  const [initial] = artist.name.trim();
  return (
    <div className="artist-record" aria-hidden="true">
      <span className="artist-label" lang={textLanguage(artist.name)}>
        {initial}
        {image && (
          <img
            key={image}
            src={image}
            alt=""
            referrerPolicy="no-referrer"
            onError={(event) => {
              event.currentTarget.hidden = true;
            }}
          />
        )}
      </span>
    </div>
  );
}

// Native descriptions can contain Markdown. Keep unsupported markup as text.
function inlineText(text: string, linksEnabled: boolean): ReactNode[] {
  const parts: ReactNode[] = [];
  const tokens = /\[([^\[\]\n]+)\]\((https?:\/\/[^\s()]+)\)|\*([^*\n]+)\*/gu;
  let offset = 0;
  for (const match of text.matchAll(tokens)) {
    const [token, label, url, emphasis] = match;
    parts.push(text.slice(offset, match.index));
    offset = match.index + token.length;
    const href = webUrl(url);
    if (emphasis) {
      parts.push(<em key={match.index}>{emphasis}</em>);
    } else if (href && linksEnabled) {
      parts.push(
        <a key={match.index} href={href} target="_blank" rel="noreferrer">
          {label}
        </a>,
      );
    } else {
      parts.push(label);
    }
  }
  parts.push(text.slice(offset));
  return parts;
}

function Biography({
  artist,
  text,
}: {
  artist: Artist;
  text?: string;
}): ReactElement {
  const id = useId();
  const body = useRef<HTMLDivElement>(null);
  const title = useRef<HTMLHeadingElement>(null);
  const [expanded, setExpanded] = useState(false);
  const [truncated, setTruncated] = useState(false);

  useLayoutEffect(() => {
    const node = body.current;
    if (!node) return;
    const measure = () => {
      if (!node.offsetHeight) return;
      const style = getComputedStyle(node);
      const lines = Number(style.getPropertyValue("--preview-lines"));
      setTruncated(
        node.offsetHeight > lines * Number.parseFloat(style.lineHeight) + 1,
      );
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(node);
    return () => observer.disconnect();
  }, [text]);

  const heading = <h3 ref={title}>文字介绍</h3>;
  if (!text) {
    return (
      <>
        {heading}
        <p className="bio-empty muted">暂无介绍</p>
      </>
    );
  }

  const source = webUrl(artist.description_url);
  const language = artist.description_language;
  const languageLabel = language && WIKI_LANGUAGES.get(language);
  // The API keeps this exact credit in the text for older clients.
  const footer = `\n\n维基百科贡献者 · ${source}\nCC BY-SA 4.0 · ${LICENSE}`;
  const wiki =
    languageLabel &&
    source?.startsWith(
      `https://${language}.wikipedia.org/w/index.php?oldid=`,
    ) &&
    text.endsWith(footer);
  const prose = wiki ? text.slice(0, -footer.length) : text;
  const collapsed = truncated && !expanded;

  return (
    <>
      <div className="bio-heading">
        {heading}
        {languageLabel && <span>{languageLabel}</span>}
        {artist.description_fetched_at != null && (
          <span className="bio-date">
            收录于{" "}
            {new Date(artist.description_fetched_at * 1000).toLocaleDateString(
              "zh-CN",
            )}
          </span>
        )}
      </div>
      <div id={id} className="bio-window" data-collapsed={collapsed}>
        <div ref={body} lang={languageLabel ? language : textLanguage(prose)}>
          {prose.split(/\r?\n(?:[ \t]*\r?\n)+/u).map((paragraph, index) => {
            const quote = paragraph.startsWith(">");
            const value = quote ? paragraph.replace(/^> ?/gmu, "") : paragraph;
            return (
              <p key={index} className={quote ? "bio-quote" : undefined}>
                {inlineText(value, !collapsed)}
              </p>
            );
          })}
        </div>
      </div>
      <div className="bio-actions">
        {truncated && (
          <button
            type="button"
            aria-expanded={expanded}
            aria-controls={id}
            onClick={() => {
              if (expanded) title.current?.scrollIntoView({ block: "nearest" });
              setExpanded(!expanded);
            }}
          >
            {expanded ? "收起简介" : "展开全文"} <Icon name="right" />
          </button>
        )}
        {wiki ? (
          <span className="bio-attribution">
            <a href={source} target="_blank" rel="noreferrer">
              维基百科贡献者 <Icon name="external" />
            </a>
            <a href={LICENSE} target="_blank" rel="noreferrer">
              CC BY-SA 4.0
            </a>
          </span>
        ) : (
          source &&
          source !== webUrl(artist.source_url) && (
            <a href={source} target="_blank" rel="noreferrer">
              简介来源 <Icon name="external" />
            </a>
          )
        )}
      </div>
    </>
  );
}

interface ProfileProps {
  page: ArtistPage;
  creditedName: string;
  albumCount: number;
  onOpenTimeline: (source: TimelineSource) => void;
}

/** Show verified profile details and only timelines backed by actual credits. */
export function ArtistProfile({
  page: { artist, roles },
  creditedName,
  albumCount,
  onOpenTimeline,
}: ProfileProps): ReactElement {
  const { name, provider, artist_id: artistId } = artist;
  const type = artist.artist_type?.trim();
  const category = type && artistType(type);
  const mainRoles = roles
    .slice(0, SUMMARY_ROLES)
    .map(({ role }) => roleLabel(role))
    .filter((label) => label !== category);
  const source = webUrl(artist.source_url);
  const description = artist.description?.trim();
  const noteOnly = provider === "musicbrainz" && !artist.description_url;
  const note = artist.disambiguation?.trim() || (noteOnly && description);
  const timelines: TimelineSource[] = [];
  for (const { role } of roles) {
    if (role === "circle" || role === "artist" || role === "vocalist") {
      timelines.push({ role, provider, artistId, name });
    }
  }

  return (
    <>
      <header className="artist-header">
        <RecordPortrait artist={artist} />
        <div className="artist-kicker">
          {category && <span>{category}</span>}
          {source ? (
            <a href={source} target="_blank" rel="noreferrer">
              {providerLabel(provider)} <Icon name="external" />
            </a>
          ) : (
            <span>{providerLabel(provider)}</span>
          )}
        </div>
        <h2 lang={textLanguage(name)}>{name}</h2>
        {creditedName !== name && (
          <p>
            署名 · <span lang={textLanguage(creditedName)}>{creditedName}</span>
          </p>
        )}
        {note && <p lang={textLanguage(note)}>{note}</p>}
        <p>
          {albumCount.toLocaleString("zh-CN")} 张专辑
          {mainRoles.length > 0 && " · " + mainRoles.join("、")}
        </p>
        {timelines.length > 0 && (
          <div className="artist-timelines">
            {timelines.map((source) => (
              <button
                key={source.role}
                type="button"
                onClick={() => onOpenTimeline(source)}
              >
                <Icon name="timeline" /> {roleLabel(source.role)}时间线
              </button>
            ))}
          </div>
        )}
      </header>
      <section className="artist-bio" aria-label="文字介绍">
        <Biography artist={artist} text={noteOnly ? undefined : description} />
      </section>
    </>
  );
}
