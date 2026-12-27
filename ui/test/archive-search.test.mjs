import assert from "node:assert/strict";
import { after, test } from "node:test";
import { fileURLToPath } from "node:url";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer } from "vite";

const vite = await createServer({
  root: fileURLToPath(new URL("../", import.meta.url)),
  configFile: false,
  esbuild: { jsx: "automatic" },
  server: { middlewareMode: true, ws: false, watch: null },
  optimizeDeps: { noDiscovery: true },
});
after(() => vite.close());
const { ArchiveTracksView } = await vite.ssrLoadModule(
  "/src/views/ArchiveTracksView.tsx",
);

const album = {
  album_key: "spring",
  folder_hint: { raw_folder_name: "原始目录", recovered_folder_name: "復元" },
  matched_metadata: { circle_aliases: ["Spring Garden"], confidence: 1 },
  tracks: [
    {
      title: "若葉",
      artist: "Mika feat. ミク",
      original_title: "千本桜",
      original_artist: "黒うさP",
      original_work: "初音",
    },
    { title: "霞", artist: "Luna" },
  ].map((tags, index) => ({
    disc_number: 1,
    track_number: index + 1,
    action: { mode: "transcode_or_copy" },
    output_format: "flac",
    tags: {
      ...tags,
      album: "春",
      circle: "凋叶棕",
      album_artist: "Vox",
      event: "例大祭",
      catalog_number: "RDWL-0034",
    },
  })),
};

function search(keyword, circle = "", artist = "", source = album) {
  return renderToStaticMarkup(
    createElement(ArchiveTracksView, {
      keyword,
      credits: { circle, artist },
      plan: {
        albums: [source],
        summary: {
          total_albums: 1,
          total_tracks: 2,
          metadata_matched_albums: 1,
          cue_split_tracks: 0,
          original_lineage_tracks: 1,
          mojibake_repaired_items: 0,
        },
      },
      archivedCount: 0,
      trackExists: {},
      viewMode: "table",
    }),
  );
}

test("中文输入能找到日文署名，保留候选原文和精确写法", async () => {
  const { suggestCredits } = await vite.ssrLoadModule("/src/search.ts");
  assert.deepEqual(suggestCredits("亚咲花", ["白咲花", "亜咲花"]), ["亜咲花"]);
  assert.deepEqual(suggestCredits("亞咲花", ["亜咲花", "亞咲花"]), ["亞咲花"]);
  assert.deepEqual(suggestCredits("泽野弘之", ["澤野弘之"]), ["澤野弘之"]);
  assert.deepEqual(suggestCredits("东京音乐", ["東京音楽"]), ["東京音楽"]);
});

test("常规候选为空时才按单字误差匹配完整署名或独立词", async () => {
  const { suggestCredits } = await vite.ssrLoadModule("/src/search.ts");
  assert.deepEqual(suggestCredits("亚咲花", ["白咲花", "亜咲花乐团"]), [
    "亜咲花乐团",
  ]);
  assert.deepEqual(suggestCredits("亚笑花", ["『亜咲花』", "白咲花"]), [
    "『亜咲花』",
  ]);
  for (const term of ["kotko", "kotoxko", "kotkoo", "kotoxo"]) {
    assert.deepEqual(suggestCredits(term, ["KOTOKO"]), ["KOTOKO"], term);
  }
  assert.deepEqual(suggestCredits("Mkia", ["Mika feat. Luna"]), [
    "Mika feat. Luna",
  ]);
  assert.deepEqual(suggestCredits("Mkia", ["Mikaela"]), []);
  for (const [query, candidate] of [
    ["若華", "若葉"],
    ["Vix", "Vox"],
    ["Mika", "Mik1"],
    ["Mi!a", "Mika"],
    ["a".repeat(49), "a".repeat(48) + "b"],
  ]) {
    assert.deepEqual(suggestCredits(query, [candidate]), [], query);
  }
});

test("归档在同一分轨近似匹配专辑、曲名与署名，有常规命中时不追加近似项", () => {
  const source = {
    ...album,
    tracks: album.tracks.map((track, index) => ({
      ...track,
      tags: {
        ...track.tags,
        title: index ? "白咲花" : "亜咲花",
        album: "少女交響曲",
      },
    })),
  };
  const direct = search("亚咲花", "", "", source);
  assert.match(direct, /亜咲花/);
  assert.doesNotMatch(direct, /白咲花/);
  assert.match(
    search("少女交響歌 亜笑花", "Sprnig Garden", "Mkia", source),
    /亜咲花/,
  );
  assert.match(search("亜笑花", "", "Luna", source), /暂无匹配曲目/);
  assert.match(search("RDWX"), /暂无匹配曲目/);
  assert.match(search("RDWL-0035"), /暂无匹配曲目/);
});

test("归档搜索按分轨跨字段匹配全部词，保留专辑内分轨顺序", () => {
  for (const keyword of [
    "  MIKA　 春   若葉 ",
    "例大祭 初音 黑うさＰ 若叶",
    "復元 若葉 原始目录",
    "みく 千本櫻",
    "ﾐｸ 千本樱",
  ]) {
    const html = search(keyword);
    assert.match(html, /若葉/, keyword);
    assert.doesNotMatch(html, /霞/, keyword);
  }
  assert.match(search("若葉 Luna"), /暂无匹配曲目/);
  assert.match(search("　"), /若葉.*霞/);
});

test("盘号兼容全角、空格和连字符，符号词仍按字面匹配", () => {
  assert.match(search("ＲＤＷＬ００３４"), /若葉/);
  assert.match(search("rdwl 0034"), /若葉/);
  assert.match(search("RDWL-0034"), /若葉/);
  for (const symbol of ["%", "_", "!", "---"]) {
    assert.match(search(symbol), /暂无匹配曲目/, symbol);
  }
});

test("纯数字后缀跟随前一个词，不能跨专辑、曲名或盘号拼接", async () => {
  const { createArchiveMatcher, indexArchiveAlbum } =
    await vite.ssrLoadModule("/src/search.ts");
  const { tracks } = indexArchiveAlbum({
    folder_hint: { raw_folder_name: "原始目录" },
    tracks: [
      {
        tags: {
          album: "Concert 4",
          title: "Track 1",
          catalog_number: "SRCD-2001",
        },
      },
      {
        tags: {
          album: "Concert 1",
          title: "Track 02",
          catalog_number: "SRCD2002",
        },
      },
    ],
  });
  const matches = (keyword) =>
    tracks
      .filter(createArchiveMatcher(keyword, { circle: "", artist: "" }))
      .map(({ track }) => track.tags.title);
  assert.deepEqual(matches("Concert 1"), ["Track 02"]);
  assert.deepEqual(matches("Track 4"), []);
  assert.deepEqual(matches("track　０２  Concert 1"), ["Track 02"]);
  assert.deepEqual(matches("SRCD 2001"), ["Track 1"]);
  assert.deepEqual(matches("SRCD 2002"), ["Track 02"]);
  assert.deepEqual(matches("4"), ["Track 1"]);
});

test("社团别名和异体字可查，歌手筛选不包含原曲作者", () => {
  assert.match(search("Garden 霞"), /霞/);
  assert.match(search("霞", "Spring Garden", "Vox"), /霞/);
  assert.match(search("若葉", "凋葉棕", "みく"), /若葉/);
  assert.match(search("若葉", "", "黒うさP"), /暂无匹配曲目/);
});
