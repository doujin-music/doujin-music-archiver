import { useState } from "react";
import type { ReactElement } from "react";
import { creditLabel, extraArtists } from "../credits";
import { textLanguage } from "../language";
import type { CatalogAlbumRow, CatalogCredit } from "../types";
import { Icon } from "../components/Icon";

const CREDIT_PREVIEW = 8;

interface CreditProps {
  credits: readonly CatalogCredit[];
  onCredit: (credit: CatalogCredit) => void;
}

function CreditButton({
  credit,
  onCredit,
  compact,
}: {
  credit: CatalogCredit;
  onCredit: CreditProps["onCredit"];
  compact: boolean;
}): ReactElement {
  const label = creditLabel(credit);
  const linked = Boolean(credit.artist_id?.trim());
  const action = linked ? "查看资料" : "按署名检索";
  return (
    <button
      type="button"
      className="credit-chip"
      aria-label={`${action} · ${label} ${credit.name}`}
      title={action}
      onClick={() => onCredit(credit)}
    >
      {!linked && <Icon name="search" />}
      {compact && <span className="credit-role">{label}</span>}
      <span lang={textLanguage(credit.name)}>{credit.name}</span>
    </button>
  );
}

/** Preview the first eight source entries before grouping them by role. */
export function AlbumCredits({
  album,
  onCredit,
  onFilterByArtist,
}: {
  album: CatalogAlbumRow;
  onCredit: CreditProps["onCredit"];
  onFilterByArtist: (name: string) => void;
}): ReactElement | null {
  const [expanded, setExpanded] = useState(false);
  const credits = album.credits ?? [];
  const artists = extraArtists(album);
  if (!artists.length && !credits.length) return null;

  const rows = new Map<string, CatalogCredit[]>();
  const visible = expanded ? credits : credits.slice(0, CREDIT_PREVIEW);
  for (const credit of visible) {
    const label = creditLabel(credit);
    const group = rows.get(label);
    if (group) group.push(credit);
    else rows.set(label, [credit]);
  }

  return (
    <section className="album-credits" aria-label="专辑署名">
      <dl>
        {artists.length > 0 && (
          <div>
            <dt>作者</dt>
            <dd>
              {artists.map((name) => (
                <button
                  key={name}
                  className="credit-chip"
                  type="button"
                  aria-label={"按专辑艺术家筛选 " + name}
                  onClick={() => onFilterByArtist(name)}
                >
                  <Icon name="search" />
                  <span lang={textLanguage(name)}>{name}</span>
                </button>
              ))}
            </dd>
          </div>
        )}
        {[...rows].map(([label, entries]) => (
          <div key={label}>
            <dt>{label}</dt>
            <dd>
              {entries.map((entry, i) => (
                <CreditButton
                  key={i}
                  credit={entry}
                  compact={false}
                  onCredit={onCredit}
                />
              ))}
            </dd>
          </div>
        ))}
      </dl>
      {credits.length > CREDIT_PREVIEW && (
        <button
          type="button"
          className="credit-expand"
          aria-expanded={expanded}
          onClick={() => setExpanded(!expanded)}
        >
          {expanded ? "收起署名" : `展开全部 ${credits.length} 条署名`}
          <Icon name="right" />
        </button>
      )}
    </section>
  );
}

/** Keep the complete track credits in source order, including multiple roles. */
export function TrackCredits({
  credits,
  onCredit,
}: CreditProps): ReactElement | null {
  if (!credits.length) return null;
  return (
    <div className="track-credits">
      {credits.map((credit, i) => (
        <CreditButton key={i} credit={credit} compact onCredit={onCredit} />
      ))}
    </div>
  );
}
