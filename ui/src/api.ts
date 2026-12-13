import type {
  ApplyReport,
  ArchivePlan,
  CatalogAlbumRow,
  CatalogTrackRow,
  CircleAliasEntry,
  OutputAudioFormat,
  PagedResponse,
  ProviderKind,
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

export async function fetchUiState(): Promise<UiStatePayload> {
  const res = await fetch("/api/state");
  return readJson<UiStatePayload>(res);
}

export async function fetchCatalogPage(params: {
  provider: string;
  q: string;
  limit: number;
  offset: number;
}): Promise<PagedResponse<CatalogAlbumRow>> {
  const qs = new URLSearchParams({
    provider: params.provider,
    q: params.q,
    limit: String(params.limit),
    offset: String(params.offset),
  });
  const res = await fetch(`/api/catalog?${qs.toString()}`);
  return readJson<PagedResponse<CatalogAlbumRow>>(res);
}

export async function fetchCatalogTracks(
  provider: string,
  albumId: string,
): Promise<CatalogTrackRow[]> {
  const qs = new URLSearchParams({ provider, album_id: albumId });
  const res = await fetch(`/api/catalog/tracks?${qs.toString()}`);
  return readJson<CatalogTrackRow[]>(res);
}

export async function fetchAliasesPage(params: {
  provider: string;
  q: string;
  limit: number;
  offset: number;
}): Promise<PagedResponse<CircleAliasEntry>> {
  const qs = new URLSearchParams({
    provider: params.provider,
    q: params.q,
    limit: String(params.limit),
    offset: String(params.offset),
  });
  const res = await fetch(`/api/aliases?${qs.toString()}`);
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
