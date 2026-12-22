import type {
  ApplyReport,
  ArchivePlan,
  CatalogAlbumRow,
  CatalogSort,
  CatalogTrackRow,
  CircleAliasEntry,
  CreditFilters,
  OutputAudioFormat,
  PagedResponse,
  ProviderKind,
  StreamingQuery,
  StreamingResult,
  UiStatePayload,
} from "./types";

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
  const res = await fetch("/api/state", { signal });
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
  const res = await fetch(`/api/catalog?${qs.toString()}`, { signal });
  return readJson<PagedResponse<CatalogAlbumRow>>(res);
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
  const res = await fetch(`/api/streaming?${qs}`, { signal });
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
  const res = await fetch(`/api/catalog/tracks?${qs.toString()}`);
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
  const res = await fetch(`/api/aliases?${qs.toString()}`, { signal });
  return readJson<PagedResponse<CircleAliasEntry>>(res);
}

export async function rebuildPlan(): Promise<ArchivePlan> {
  const res = await fetch("/api/plan", { method: "POST" });
  return readJson<ArchivePlan>(res);
}

export async function executeApply(): Promise<ApplyReport> {
  const res = await fetch("/api/apply", { method: "POST" });
  return readJson<ApplyReport>(res);
}

export async function triggerIncrementalSync(): Promise<{ status: string }> {
  const res = await fetch("/api/sync/incremental", { method: "POST" });
  return readJson<{ status: string }>(res);
}

export async function saveCircleAlias(
  canonical: string,
  aliases: string[],
): Promise<void> {
  const res = await fetch("/api/aliases", {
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
  const res = await fetch("/api/config", {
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
  const mins = Math.floor(sec / 60);
  const rem = Math.round(sec % 60);
  return `${mins}:${String(rem).padStart(2, "0")}`;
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
