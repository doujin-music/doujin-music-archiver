import hanVariants from "../../shared/han-variants.txt?raw";
import { extraArtists } from "./credits";
import type {
  AlbumPlan,
  CatalogAlbumRow,
  CreditFilters,
  PlannedTrack,
} from "./types";

// The catalog backend uses the same groups without changing stored names.
const VARIANTS = new Map<string, string>();
for (const line of hanVariants.split(/\r?\n/u)) {
  if (!line || line.startsWith("#")) continue;
  const [first, ...others] = [...line];
  if (first) for (const ch of others) VARIANTS.set(ch, first);
}
const KANA_OFFSET = "ァ".charCodeAt(0) - "ぁ".charCodeAt(0);

function normalize(text: string): string {
  return text
    .normalize("NFKC")
    .toLowerCase()
    .replace(/[^\S\n]+/gu, " ")
    .replace(/[ァ-ヶ]/gu, (kana) =>
      String.fromCharCode(kana.charCodeAt(0) - KANA_OFFSET),
    )
    .replace(/\p{Script=Han}/gu, (char) => VARIANTS.get(char) ?? char);
}

export type CreditChoices = {
  readonly [Field in keyof CreditFilters]: readonly string[];
};

const MAX_CHOICES = 12;
const ARTIST_SEPARATOR = /,\s+|、|\s+\/\s+|\s+feat\.\s*/iu;
const MIN_CJK = 3;
const MIN_OTHER = 4;
const MAX_NEAR_LENGTH = 48;
const CJK = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}]/u;
const SEPARATOR = /[^\p{Letter}\p{Number}]+/u;

function withinOneEdit(a: readonly string[], b: readonly string[]): boolean {
  if (Math.abs(a.length - b.length) > 1) return false;
  let i = 0;
  while (i < a.length && a[i] === b[i]) i++;
  if (i === a.length || i === b.length) return true;
  // After the first difference only the unmodified suffix can remain.
  let j = i;
  if (a.length > b.length) i++;
  else if (a.length < b.length) j++;
  else {
    const swapped = a[i] === b[i + 1] && a[i + 1] === b[i];
    i += swapped ? 2 : 1;
    j = i;
  }
  for (; i < a.length; i++, j++) {
    if (a[i] !== b[j]) return false;
  }
  return true;
}

// Keep spelling limits aligned with src/cache/search/fuzzy.rs.
function nearMatcher(term: string): ((fields: string) => boolean) | undefined {
  const minimum = CJK.test(term) ? MIN_CJK : MIN_OTHER;
  const spelling = (word: string) => {
    if (word.length < minimum || !/^[\p{Letter} ]+$/u.test(word)) return;
    const letters = [...word];
    if (letters.length > MAX_NEAR_LENGTH) return;
    if (letters.filter((letter) => letter !== " ").length < minimum) return;
    return letters;
  };
  const expected = spelling(term);
  if (!expected) return;
  const matches = (word: string) => {
    const actual = spelling(word);
    return actual !== undefined && withinOneEdit(expected, actual);
  };

  return (fields) =>
    fields.split("\n").some((field) => {
      const value = field.replace(/^[^\p{L}\p{N}]+|[^\p{L}\p{N}]+$/gu, "");
      return (
        matches(value) ||
        (SEPARATOR.test(value) && value.split(SEPARATOR).some(matches))
      );
    });
}

function artistNames(line?: string | null): string[] {
  if (!line) return [];
  return line
    .split(ARTIST_SEPARATOR)
    .filter((name) => !/^various(?: artists?)?$/iu.test(name.trim()));
}

/** A matched track takes priority over the album's full list of names. */
export function catalogChoices(
  albums: readonly CatalogAlbumRow[],
): CreditChoices {
  const circle: string[] = [];
  const artist: string[] = [];
  for (const album of albums) {
    if (album.circle) circle.push(album.circle);
    if (album.search_match?.field === "artist") {
      artist.push(...artistNames(album.search_match.value));
      continue;
    }
    for (const name of extraArtists(album)) {
      if (!/^various(?: artists?)?$/iu.test(name)) artist.push(name);
    }
    for (const credit of album.credits ?? []) artist.push(credit.name);
  }
  return { circle, artist };
}

/** Include the same local aliases and tags as the archive matcher. */
export function archiveChoices(albums: readonly AlbumPlan[]): CreditChoices {
  const circle: string[] = [];
  const artist: string[] = [];
  for (const { folder_hint, matched_metadata, tracks } of albums) {
    if (folder_hint.circle) circle.push(folder_hint.circle);
    if (matched_metadata?.circle) circle.push(matched_metadata.circle);
    circle.push(...(matched_metadata?.circle_aliases ?? []));
    for (const { tags } of tracks) {
      if (tags.circle) circle.push(tags.circle);
      artist.push(
        ...artistNames(tags.artist),
        ...artistNames(tags.album_artist),
      );
    }
  }
  return { circle, artist };
}

/** Prefer literal matches, falling back to nearby names only on a miss. */
export function suggestCredits(
  query: string,
  names: readonly string[],
): string[] {
  const original = query.trim();
  const term = normalize(original);
  const near = nearMatcher(term);
  const matches = new Map<
    string,
    { name: string; rank: number; count: number }
  >();
  let literalOnly = false;
  for (const raw of names) {
    const name = raw.trim();
    const key = normalize(name);
    if (!key) continue;
    const literal = key.includes(term);
    if (!literal && (literalOnly || !near?.(key))) continue;
    if (literal && !literalOnly) {
      // Discard earlier approximations without normalizing all names twice.
      matches.clear();
      literalOnly = true;
    }
    const previous = matches.get(key);
    if (previous) {
      if (name === original) previous.name = name;
      previous.count++;
      continue;
    }
    const rank = key === term ? 0 : key.startsWith(term) ? 1 : 2;
    matches.set(key, { name, rank, count: 1 });
  }
  return [...matches.values()]
    .sort((a, b) => a.rank - b.rank || b.count - a.count)
    .slice(0, MAX_CHOICES)
    .map(({ name }) => name);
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
  readonly words: string;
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
    [hint.raw_folder_name, hint.recovered_folder_name].join("\n"),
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
        hint.album_title,
        tags.event ?? hint.event_name,
        tags.original_title,
        tags.original_artist,
        tags.original_work,
      ].join("\n"),
    );
    // Folder names may repeat catalog numbers. Keep both literal-only.
    const words = [titles, artists, circles].join("\n");
    return {
      track,
      words,
      artists,
      circles,
      catalog: compactCatalog(catalog),
      text: [words, catalog, folder].join("\n"),
    };
  });
  return { album, tracks };
}

/** Require all terms on one track and keep credit filters independent. */
export function createArchiveMatcher(
  keyword: string,
  credits: CreditFilters,
  mode: "literal" | "approximate" = "literal",
): (entry: IndexedTrack) => boolean {
  const matcher = (term: string) => {
    const near = mode === "approximate" ? nearMatcher(term) : undefined;
    return (value: string, words = value) =>
      value.includes(term) || Boolean(near?.(words));
  };
  const circle = matcher(normalize(credits.circle.trim()));
  const artist = matcher(normalize(credits.artist.trim()));
  const terms = splitTerms(keyword).map((term) => ({
    matches: matcher(term),
    compact: compactCatalog(term),
  }));

  return (entry) =>
    circle(entry.circles) &&
    artist(entry.artists) &&
    terms.every(
      ({ matches, compact }) =>
        matches(entry.text, entry.words) ||
        (compact !== "" && entry.catalog.includes(compact)),
    );
}
