import type {
  ApplyReport,
  ArchivePlan,
  ArtistPage,
  CatalogAlbumRow,
  CatalogSort,
  CatalogTrackRow,
  CircleAliasEntry,
  CreditFilters,
  OutputAudioFormat,
  PagedResponse,
  ProviderKind,
  RelatedAlbum,
  StreamingQuery,
  StreamingResult,
  UiStatePayload,
} from "./types";

const apiBase = import.meta.env.VITE_CATALOG_API_BASE;
export const CATALOG_ONLY = apiBase !== undefined;
const catalogRoot = (apiBase ?? "").replace(/\/$/, "") + "/api/catalog";
const ARTIST_TIMEOUT_MS = 30000;
const RELATED_LIMIT = 10;

/** Keep local console requests out of a public catalog build. */
function fetchConsole(path: string, options?: RequestInit): Promise<Response> {
  if (CATALOG_ONLY) throw new Error("只读曲库不提供管理和流媒体接口");
  return fetch(path, options);
}

async function readJson<T>(res: Response): Promise<T> {
  const data = await res.json();
  if (!res.ok) {
    const errMsg =
      data && typeof data === "object" && "error" in data
        ? String((data as { error: unknown }).error)
        : `HTTP ${res.status}`;
    throw new Error(errMsg);
  }
  return data as T;
}

/** Cancel outdated status reads when an action requests a newer snapshot. */
export async function fetchUiState(
  signal: AbortSignal,
): Promise<UiStatePayload> {
  const res = await fetchConsole("/api/state", { signal });
  return readJson<UiStatePayload>(res);
}

/** Detect search changes even when a sync only edits existing rows. */
export function searchDataChanged(
  previous: UiStatePayload,
  next: UiStatePayload,
): boolean {
  const before = previous.catalog_summary;
  const after = next.catalog_summary;
  if (
    (previous.sync_running && !next.sync_running) ||
    before.total_albums !== after.total_albums ||
    before.total_tracks !== after.total_tracks ||
    before.tracks_with_lineage !== after.tracks_with_lineage ||
    before.total_circle_aliases !== after.total_circle_aliases
  ) {
    return true;
  }
  // The server always returns these cursors in task-key order.
  return (
    previous.sync_cursors.length !== next.sync_cursors.length ||
    next.sync_cursors.some((cursor, index) => {
      const old = previous.sync_cursors[index];
      return (
        old?.task_key !== cursor.task_key ||
        old.updated_at !== cursor.updated_at
      );
    })
  );
}

/** Request a sorted page from the server, cancelling superseded requests. */
export async function fetchCatalogPage(
  params: CreditFilters & {
    provider: string;
    role?: string;
    q: string;
    sort?: CatalogSort;
    limit: number;
    offset: number;
  },
  signal: AbortSignal,
): Promise<PagedResponse<CatalogAlbumRow>> {
  const qs = new URLSearchParams({
    provider: params.provider,
    q: params.q,
    circle: params.circle.trim(),
    artist: params.artist.trim(),
    limit: String(params.limit),
    offset: String(params.offset),
  });
  if (params.sort) qs.set("sort", params.sort);
  if (params.role) qs.set("role", params.role);
  const res = await fetch(`${catalogRoot}?${qs}`, { signal });
  return readJson<PagedResponse<CatalogAlbumRow>>(res);
}

interface ArtistQuery {
  provider: string;
  artistId: string;
  role: string;
  sort: "release_desc" | "release_asc";
  limit: number;
  offset: number;
}

/** Resolve an exact source identity, independently of the credited name. */
export async function fetchArtistPage(
  query: ArtistQuery,
  signal: AbortSignal,
): Promise<ArtistPage> {
  const qs = new URLSearchParams({
    provider: query.provider,
    artist_id: query.artistId,
    limit: String(query.limit),
    offset: String(query.offset),
  });
  if (query.role) qs.set("role", query.role);
  if (query.sort === "release_asc") qs.set("sort", query.sort);
  const response = await fetch(`${catalogRoot}/artist?${qs}`, {
    signal: AbortSignal.any([signal, AbortSignal.timeout(ARTIST_TIMEOUT_MS)]),
  });
  const page = await readJson<ArtistPage>(response);
  const artist = page?.artist;
  if (
    artist?.provider !== query.provider ||
    artist.artist_id !== query.artistId ||
    typeof artist.name !== "string" ||
    !artist.name.trim() ||
    ![
      artist.artist_type,
      artist.image_url,
      artist.source_url,
      artist.description,
      artist.description_url,
      artist.description_language,
      artist.disambiguation,
    ].every((value) => value == null || typeof value === "string") ||
    (artist.description_fetched_at != null &&
      !Number.isSafeInteger(artist.description_fetched_at)) ||
    page.offset !== query.offset ||
    !Number.isInteger(page.limit) ||
    page.limit <= 0 ||
    !Number.isInteger(page.total) ||
    page.total < 0 ||
    !Array.isArray(page.roles) ||
    !page.roles.every(
      ({ role, album_count }) =>
        role?.trim() && Number.isInteger(album_count) && album_count >= 0,
    ) ||
    !Array.isArray(page.items) ||
    !page.items.every((album) => album.provider === query.provider)
  ) {
    throw new Error("曲库返回的署名资料与请求不符");
  }
  return page;
}

/** Query shared credits within one source, rejecting unrelated album identities. */
export async function fetchRelatedAlbums(
  provider: string,
  albumId: string,
  signal: AbortSignal,
): Promise<RelatedAlbum[]> {
  const params = new URLSearchParams({ provider, album_id: albumId });
  const response = await fetch(`${catalogRoot}/related?${params}`, {
    signal: AbortSignal.any([signal, AbortSignal.timeout(ARTIST_TIMEOUT_MS)]),
  });
  const items = await readJson<RelatedAlbum[]>(response);
  if (!Array.isArray(items) || items.length > RELATED_LIMIT)
    throw new Error("相关专辑列表格式有误");

  const seen = new Set([albumId]);
  for (const item of items) {
    const album = item?.album;
    if (
      album?.provider !== provider ||
      typeof album.album_id !== "string" ||
      !album.album_id.trim() ||
      seen.has(album.album_id) ||
      typeof album.title !== "string" ||
      !Array.isArray(item.shared) ||
      !item.shared.length ||
      !item.shared.every(
        (credit) =>
          typeof credit?.artist_id === "string" &&
          credit.artist_id.trim() &&
          typeof credit.name === "string" &&
          credit.name.trim() &&
          typeof credit.role === "string" &&
          credit.role.trim(),
      )
    ) {
      throw new Error("相关专辑或共同署名与请求不符");
    }
    seen.add(album.album_id);
  }
  return items;
}

function isStreamingResult(value: unknown): value is StreamingResult {
  if (!value || typeof value !== "object" || !("status" in value)) return false;
  if (!("platform" in value) || typeof value.platform !== "string")
    return false;
  if (value.status === "failed" || value.status === "not_found") return true;
  return (
    value.status === "matched" &&
    "title" in value &&
    typeof value.title === "string" &&
    "artist" in value &&
    typeof value.artist === "string" &&
    "album" in value &&
    typeof value.album === "string" &&
    "url" in value &&
    typeof value.url === "string" &&
    /^https:\/\/(music\.apple\.com|www\.deezer\.com)\//.test(value.url)
  );
}

/** Search platforms on demand using only the selected work's metadata. */
export async function fetchStreamingLinks(
  { album, title, artist, circle }: StreamingQuery,
  signal: AbortSignal,
): Promise<StreamingResult[]> {
  const qs = new URLSearchParams({ album });
  if (title) qs.set("title", title);
  if (artist) qs.set("artist", artist);
  if (circle) qs.set("circle", circle);
  const res = await fetchConsole(`/api/streaming?${qs}`, { signal });
  const results = await readJson<unknown>(res);
  if (!Array.isArray(results) || !results.every(isStreamingResult)) {
    throw new Error("流媒体查询返回了无效的结果");
  }
  return results;
}

export async function fetchCatalogTracks(
  provider: string,
  albumId: string,
): Promise<CatalogTrackRow[]> {
  const qs = new URLSearchParams({ provider, album_id: albumId });
  const res = await fetch(`${catalogRoot}/tracks?${qs}`);
  return readJson<CatalogTrackRow[]>(res);
}

/** Load one alias page unless its search has been superseded. */
export async function fetchAliasesPage(
  params: {
    provider: string;
    q: string;
    limit: number;
    offset: number;
  },
  signal: AbortSignal,
): Promise<PagedResponse<CircleAliasEntry>> {
  const qs = new URLSearchParams({
    provider: params.provider,
    q: params.q,
    limit: String(params.limit),
    offset: String(params.offset),
  });
  const res = await fetchConsole(`/api/aliases?${qs.toString()}`, { signal });
  return readJson<PagedResponse<CircleAliasEntry>>(res);
}

export async function rebuildPlan(): Promise<ArchivePlan> {
  const res = await fetchConsole("/api/plan", { method: "POST" });
  return readJson<ArchivePlan>(res);
}

export async function executeApply(): Promise<ApplyReport> {
  const res = await fetchConsole("/api/apply", { method: "POST" });
  return readJson<ApplyReport>(res);
}

export async function triggerIncrementalSync(): Promise<{ status: string }> {
  const res = await fetchConsole("/api/sync/incremental", { method: "POST" });
  return readJson<{ status: string }>(res);
}

export async function saveCircleAlias(
  canonical: string,
  aliases: string[],
): Promise<void> {
  const res = await fetchConsole("/api/aliases", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ canonical, aliases }),
  });
  await readJson<{ ok: boolean }>(res);
}

export async function updateServerConfig(payload: {
  source_root: string;
  target_root: string;
  output_format: OutputAudioFormat;
  providers: ProviderKind[];
  offline: boolean;
  rebuild_plan: boolean;
}): Promise<{ ok: boolean; plan?: ArchivePlan }> {
  const res = await fetchConsole("/api/config", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(payload),
  });
  return readJson<{ ok: boolean; plan?: ArchivePlan }>(res);
}

export function formatCueSec(sec?: number | null): string {
  if (sec == null) return "EOF";
  const mins = Math.floor(sec / 60);
  const rem = (sec % 60).toFixed(2).padStart(5, "0");
  return `${String(mins).padStart(2, "0")}:${rem}`;
}

export function formatDurationSec(sec?: number | null): string {
  if (!sec || sec <= 0) return "—";
  const total = Math.round(sec);
  const mins = Math.floor(total / 60);
  const seconds = String(total % 60).padStart(2, "0");
  if (mins < 60) return `${mins}:${seconds}`;
  const minutes = String(mins % 60).padStart(2, "0");
  return `${Math.floor(mins / 60)}:${minutes}:${seconds}`;
}

export function formatEta(sec?: number | null): string {
  if (sec == null) return "—";
  if (sec <= 0) return "0s";
  if (sec < 60) return `${sec}s`;
  const mins = Math.floor(sec / 60);
  const rem = sec % 60;
  if (mins < 60) return `${mins}m${rem}s`;
  return `${Math.floor(mins / 60)}h${mins % 60}m`;
}
