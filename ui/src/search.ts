import type { AlbumPlan, CreditFilters, PlannedTrack } from "./types";

// Keep these variants in sync with fold_variant_kanji in src/cache.rs.
const VARIANTS: Readonly<Record<string, string>> = {
  櫻: "桜",
  樱: "桜",
  鄕: "郷",
  乡: "郷",
  樂: "楽",
  乐: "楽",
  發: "発",
  发: "発",
  黑: "黒",
  兔: "兎",
  團: "団",
  团: "団",
  聲: "声",
  戀: "恋",
  梦: "夢",
  龍: "竜",
  龙: "竜",
  國: "国",
  华: "華",
  叶: "葉",
  风: "風",
  红: "紅",
  馆: "館",
  电: "電",
  协: "協",
  會: "会",
};
const KANA_OFFSET = "ァ".charCodeAt(0) - "ぁ".charCodeAt(0);

function normalize(text: string): string {
  return text
    .normalize("NFKC")
    .toLowerCase()
    .replace(/[^\S\n]+/gu, " ")
    .replace(/[ァ-ヶ]/gu, (kana) =>
      String.fromCharCode(kana.charCodeAt(0) - KANA_OFFSET),
    )
    .replace(/\p{Script=Han}/gu, (char) => VARIANTS[char] ?? char);
}

function compactCatalog(text: string): string {
  return text.replace(/[\s-]/gu, "");
}

function splitTerms(keyword: string): string[] {
  const terms: string[] = [];
  for (const word of keyword.split(/\s+/u)) {
    if (!word) continue;
    // "Concert 1" must not match "Track 1" on "Concert 4".
    const previous = terms.at(-1);
    if (previous !== undefined && /^\p{Number}+$/u.test(word)) {
      terms[terms.length - 1] = previous + " " + word;
    } else {
      terms.push(word);
    }
  }
  return terms.map(normalize);
}

interface IndexedTrack {
  readonly track: PlannedTrack;
  readonly text: string;
  readonly circles: string;
  readonly artists: string;
  readonly catalog: string;
}

/** Index once per plan so each keystroke only scans prepared text. */
export function indexArchiveAlbum(album: AlbumPlan): {
  readonly album: AlbumPlan;
  readonly tracks: readonly IndexedTrack[];
} {
  const { folder_hint: hint, matched_metadata: metadata } = album;
  const folder = normalize(
    [hint.raw_folder_name, hint.recovered_folder_name, hint.album_title].join(
      "\n",
    ),
  );
  const aliases = normalize(
    [hint.circle, metadata?.circle, ...(metadata?.circle_aliases ?? [])].join(
      "\n",
    ),
  );
  const tracks = album.tracks.map((track) => {
    const { tags } = track;
    const circles = normalize(tags.circle ?? "") + "\n" + aliases;
    const artists = normalize([tags.artist, tags.album_artist].join("\n"));
    const catalog = normalize(tags.catalog_number ?? hint.catalog_number ?? "");
    const titles = normalize(
      [
        tags.title,
        tags.album,
        tags.event ?? hint.event_name,
        tags.original_title,
        tags.original_artist,
        tags.original_work,
      ].join("\n"),
    );
    return {
      track,
      artists,
      circles,
      catalog: compactCatalog(catalog),
      text: [titles, artists, circles, catalog, folder].join("\n"),
    };
  });
  return { album, tracks };
}

/** Require all terms on one track and keep credit filters independent. */
export function createArchiveMatcher(
  keyword: string,
  credits: CreditFilters,
): (entry: IndexedTrack) => boolean {
  const circle = normalize(credits.circle.trim());
  const artist = normalize(credits.artist.trim());
  const terms = splitTerms(keyword).map((term) => ({
    term,
    compact: compactCatalog(term),
  }));

  return (entry) =>
    entry.circles.includes(circle) &&
    entry.artists.includes(artist) &&
    terms.every(
      ({ term, compact }) =>
        entry.text.includes(term) ||
        (compact !== "" && entry.catalog.includes(compact)),
    );
}
