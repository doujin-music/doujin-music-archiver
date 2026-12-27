import { fetchArtistPage, fetchCatalogPage } from "./api";
import type { CatalogAlbumRow, CatalogCredit, TimelineSource } from "./types";

const PAGE_SIZE = 200;
const SEARCH_TIMEOUT_MS = 30000;

function nameKey(name: string): string {
  return name.trim().normalize("NFKC").toLowerCase();
}

/** Resolve the primary circle without borrowing a co-publisher's ID. */
export function albumCircle(album: CatalogAlbumRow): TimelineSource | null {
  const name = album.circle?.trim();
  if (!name) return null;
  const key = nameKey(name);
  const credit = album.credits?.find(
    (entry) =>
      entry.role === "circle" &&
      entry.artist_id?.trim() &&
      nameKey(entry.name) === key,
  );
  const artistId = credit?.artist_id?.trim();
  const source: TimelineSource = {
    provider: album.provider,
    name,
    role: "circle",
  };
  return artistId ? { ...source, artistId } : source;
}

/** Keep generic artist credits separate from confirmed vocal performances. */
export function performerTimeline(
  provider: string,
  credit: CatalogCredit,
): TimelineSource | null {
  const { role } = credit;
  const name = credit.name.trim();
  if ((role !== "vocalist" && role !== "artist") || !name) return null;
  const artistId = credit.artist_id?.trim();
  return artistId
    ? { provider, name, role, artistId }
    : { provider, name, role };
}

/** Don't assign a joint credit or an ambiguous name to one performer. */
export function albumTimeline(album: CatalogAlbumRow): TimelineSource | null {
  const circle = albumCircle(album);
  if (circle || !album.album_artist?.trim()) return circle;
  const key = nameKey(album.album_artist);
  const matches = album.credits?.filter(
    (entry) =>
      (entry.role === "vocalist" || entry.role === "artist") &&
      nameKey(entry.name) === key,
  );
  return matches?.length === 1
    ? performerTimeline(album.provider, matches[0])
    : null;
}

/** Keep aliases on the same timeline and homonyms on separate ones. */
export function timelineKey(source: TimelineSource): string {
  const { provider, role, artistId, name } = source;
  return JSON.stringify([
    provider,
    role,
    artistId,
    artistId ? null : nameKey(name),
  ]);
}

/** Read one chronological page, including joint releases for linked credits. */
export async function fetchTimelineReleases(
  source: TimelineSource,
  offset: number,
  signal: AbortSignal,
): Promise<{ albums: CatalogAlbumRow[]; nextOffset: number | null }> {
  const query = {
    provider: source.provider,
    sort: "release_asc",
    limit: PAGE_SIZE,
    offset,
  } as const;
  const isCircle = source.role === "circle";
  const page = source.artistId
    ? await fetchArtistPage(
        { ...query, artistId: source.artistId, role: source.role },
        signal,
      )
    : await fetchCatalogPage(
        {
          ...query,
          q: "",
          circle: isCircle ? source.name : "",
          artist: isCircle ? "" : source.name,
          role: isCircle ? undefined : source.role,
        },
        AbortSignal.any([signal, AbortSignal.timeout(SEARCH_TIMEOUT_MS)]),
      );

  // Name search includes substrings. Advance past every raw result
  // even when none of the names on this page match exactly.
  const next = offset + page.items.length;
  const key = nameKey(source.name);
  const albums = source.artistId
    ? page.items
    : page.items.filter((album) => {
        const name = isCircle ? album.circle : album.search_match?.value;
        return name && nameKey(name) === key;
      });
  return {
    albums,
    nextOffset: next > offset && next < page.total ? next : null,
  };
}
