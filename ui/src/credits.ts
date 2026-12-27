import type { CatalogAlbumRow, CatalogCredit } from "./types";

// Keep the public role keys in sync with Android's DetailMetadata.kt.
const ROLES = new Map<string, string>([
  ["composer", "作曲"],
  ["arranger", "编曲"],
  ["lyricist", "作词"],
  ["vocalist", "演唱"],
  ["producer", "制作人"],
  ["remixer", "混音改编"],
  ["illustrator", "插画"],
  ["animator", "动画制作"],
  ["encoder", "编码"],
  ["designer", "设计"],
  ["mixing", "混音"],
  ["mastering", "母带制作"],
  ["instrumentalist", "乐器演奏"],
  ["band", "乐队"],
  ["voice_actor", "声优"],
  ["circle", "社团"],
  ["label", "厂牌"],
  ["publisher", "发行商"],
  ["distributor", "分销商"],
  ["artist", "艺术家"],
  ["original_work", "原作"],
  ["recording", "录音"],
  ["recording_engineer", "录音师"],
  ["script", "脚本"],
  ["narration", "旁白"],
  ["vocal_editing", "人声编辑"],
  ["vocal_direction", "演唱指导"],
  ["guest", "嘉宾"],
  ["sound_director", "音响监督"],
  ["choir", "合唱"],
  ["chorus", "伴唱"],
  ["backing_vocals", "和声"],
  ["voice_manipulator", "调声"],
  ["vocal_data_provider", "音源提供"],
  ["subject", "题材"],
  ["other", "其他"],
]);

/** Catalog filter values and their display names, in menu order. */
export const PROVIDERS: ReadonlyMap<string, string> = new Map([
  ["touhoudb", "TouhouDB"],
  ["vocadb", "VocaDB"],
  ["utaitedb", "UtaiteDB"],
  ["bangumi", "Bangumi"],
  ["musicbrainz", "MusicBrainz"],
]);

/** Preserve source-specific roles that have no translated label. */
export function roleLabel(role: string): string {
  return ROLES.get(role) ?? role;
}

/** Use the original job title for unclassified credits. */
export function creditLabel(credit: CatalogCredit): string {
  if (credit.role === "other" && credit.raw_role?.trim())
    return credit.raw_role;
  return roleLabel(credit.role);
}

/** Show each catalog's canonical spelling. */
export function providerLabel(provider: string): string {
  return PROVIDERS.get(provider) ?? provider;
}

/** Only split free-form names. Structured names can contain commas. */
export function splitArtists(line?: string | null): string[] {
  if (!line) return [];
  return line
    .split(/,\s+|、|\s+feat\.\s*/iu)
    .map((name) => name.trim())
    .filter(Boolean);
}

/** Keep free-form names that aren't already attributed to a role. */
export function extraArtists(album: CatalogAlbumRow): string[] {
  const credited = new Set(album.credits?.map(({ name }) => name));
  if (album.album_artist && credited.has(album.album_artist.trim())) return [];
  const names = new Set(splitArtists(album.album_artist));
  return [...names].filter((name) => !credited.has(name));
}

/** Suppress duplicate metadata only when both the role and name match. */
export function extraCompany(
  album: CatalogAlbumRow,
  role: "label" | "publisher",
): string | null {
  const name = album[role];
  if (!name?.trim()) return null;
  const listed = album.credits?.some(
    (credit) => credit.role === role && credit.name === name,
  );
  return listed ? null : name;
}
