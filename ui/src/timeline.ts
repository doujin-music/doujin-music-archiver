import { fetchArtistPage, fetchCatalogPage } from "./api";
import type { CatalogAlbumRow, CircleSource } from "./types";

const PAGE_SIZE = 200;
const SEARCH_TIMEOUT_MS = 30000;

function circleKey(name: string): string {
  return name.trim().normalize("NFKC").toLowerCase();
}

/** Resolve the primary circle without borrowing a co-publisher's ID. */
export function albumCircle(album: CatalogAlbumRow): CircleSource | null {
  const name = album.circle?.trim();
  if (!name) return null;
  const key = circleKey(name);
  const credit = album.credits?.find(
    (entry) =>
      entry.role === "circle" &&
      entry.artist_id?.trim() &&
      circleKey(entry.name) === key,
  );
  const artistId = credit?.artist_id?.trim();
  const source = { provider: album.provider, name };
  return artistId ? { ...source, artistId } : source;
}

/** Read one chronological page, including joint releases for linked circles. */
export async function fetchCircleReleases(
  circle: CircleSource,
  offset: number,
  signal: AbortSignal,
): Promise<{ albums: CatalogAlbumRow[]; nextOffset: number | null }> {
  const query = {
    provider: circle.provider,
    sort: "release_asc",
    limit: PAGE_SIZE,
    offset,
  } as const;
  const page = circle.artistId
    ? await fetchArtistPage(
        { ...query, artistId: circle.artistId, role: "circle" },
        signal,
      )
    : await fetchCatalogPage(
        { ...query, circle: circle.name, q: "", artist: "" },
        AbortSignal.any([signal, AbortSignal.timeout(SEARCH_TIMEOUT_MS)]),
      );

  // Name search includes substrings. Advance past every raw result
  // even when none of the names on this page match exactly.
  const next = offset + page.items.length;
  const key = circleKey(circle.name);
  const albums = circle.artistId
    ? page.items
    : page.items.filter(
        (album) => album.circle && circleKey(album.circle) === key,
      );
  return {
    albums,
    nextOffset: next > offset && next < page.total ? next : null,
  };
}
