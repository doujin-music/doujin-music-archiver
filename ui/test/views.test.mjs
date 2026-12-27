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

async function renderView(name, props) {
  const directory = name === "RightDrawer" ? "details" : "views";
  const module = await vite.ssrLoadModule(`/src/${directory}/${name}.tsx`);
  return renderToStaticMarkup(createElement(module[name], props));
}

function makeAlbum(album, tracks) {
  return {
    album_key: album,
    folder_hint: { raw_folder_name: album, album_title: album },
    tracks: tracks.map((tags, index) => ({
      tags: { album, ...tags },
      disc_number: 1,
      track_number: index + 1,
      source_sha256: "0".repeat(64),
      output_file: `/library/${album}/${tags.title}.flac`,
      action: { mode: "transcode_or_copy" },
      output_format: "flac",
    })),
  };
}

const archive = {
  plan: {
    albums: [
      makeAlbum("春", [
        { title: "霞", circle: "Spring", artist: "Luna" },
        {
          title: "若葉",
          circle: "Spring",
          artist: "Mika feat. Luna",
          album_artist: "Vox",
        },
        {
          title: "葉桜",
          circle: "Spring",
          artist: "Mika",
          original_title: "桜",
          original_artist: "Luna",
        },
      ]),
      makeAlbum("冬", [
        { title: "雪", album_artist: "Spring", artist: "Luna" },
      ]),
    ],
    summary: {
      total_albums: 2,
      total_tracks: 4,
      metadata_matched_albums: 1,
      original_lineage_tracks: 1,
      cue_split_tracks: 0,
      mojibake_repaired_items: 0,
    },
  },
  archivedCount: 1,
  coverExists: { 0: true },
  trackExists: { "0:1": true },
  viewMode: "grid",
  keyword: "葉",
  credits: { circle: "", artist: "" },
};

test("封面网格只显示命中曲目的专辑，同一张专辑只出现一次", async () => {
  const html = await renderView("ArchiveTracksView", archive);
  assert.equal(html.match(/class="work-card"/g)?.length, 1);
  assert.match(html, /src="\/api\/cover\?album=0"/);
  assert.doesNotMatch(html, /查看 冬/);
});

test("切到表格后保留相同筛选条件并列出所有命中曲目", async () => {
  const html = await renderView("ArchiveTracksView", {
    ...archive,
    viewMode: "table",
  });
  assert.match(html, /若葉/);
  assert.match(html, /葉桜/);
  assert.doesNotMatch(html, /霞|雪/);
});

test("社团和歌手叠加关键词筛选，忽略大小写和首尾空格，不匹配原作者", async () => {
  const html = await renderView("ArchiveTracksView", {
    ...archive,
    viewMode: "table",
    credits: { circle: " riNG ", artist: " Lun " },
  });
  assert.match(html, /若葉/);
  assert.doesNotMatch(html, /霞|葉桜|雪/);
  assert.match(html, /aria-label="清除社团筛选"/);
  assert.match(html, /aria-label="清除歌手筛选"/);
});

test("专辑艺术家仅参与歌手筛选，不作为社团", async () => {
  const byArtist = await renderView("ArchiveTracksView", {
    ...archive,
    keyword: "",
    credits: { circle: "", artist: "Spring" },
  });
  assert.match(byArtist, /查看 冬/);
  assert.doesNotMatch(byArtist, /查看 春/);
  const byCircle = await renderView("ArchiveTracksView", {
    ...archive,
    keyword: "",
    credits: { circle: "Spring", artist: "" },
  });
  assert.match(byCircle, /查看 春/);
  assert.doesNotMatch(byCircle, /查看 冬/);
});

test("社团和歌手可手输或预选，联想匹配别名、假名和半角字符", async () => {
  const { suggestCredits, archiveChoices } =
    await vite.ssrLoadModule("/src/search.ts");
  const choices = archiveChoices(archive.plan.albums);
  assert.deepEqual(suggestCredits("", choices.circle), ["Spring"]);
  assert.deepEqual(suggestCredits("Ｌｕ", choices.artist), ["Luna"]);
  assert.deepEqual(
    suggestCredits("樱", ["夏の桜", "桜庭", "樱庭", "桜", "  ", "ミク"]),
    ["桜", "桜庭", "夏の桜"],
  );
  assert.deepEqual(suggestCredits("みく", ["ﾐｸ", "ミク"]), ["ﾐｸ"]);
  const html = await renderView("ArchiveTracksView", archive);
  assert.equal(html.match(/role="combobox"/g)?.length, 2);
  assert.equal(html.match(/aria-autocomplete="list"/g)?.length, 2);
});

test("作者预选保留不同职务和署名标点，分轨命中时优先当前分轨", async () => {
  const { catalogChoices, suggestCredits } =
    await vite.ssrLoadModule("/src/search.ts");
  const choices = catalogChoices([
    {
      circle: "凋叶棕",
      album_artist: "Various artists",
      credits: [
        { role: "vocalist", name: "めらみぽっぷ" },
        { role: "composer", name: "作曲者" },
        { role: "label", name: "Studio, Jr." },
      ],
      search_match: { field: "original_artist", value: "原作者" },
    },
    {
      album_artist: "另一位专辑作者",
      credits: [{ role: "illustrator", name: "封面作者" }],
      search_match: { field: "artist", value: "Mika feat. nomico / Luna" },
    },
    { album_artist: "Luna", credits: [{ role: "artist", name: "Luna" }] },
    {
      credits: [{ role: "arranger", name: "编曲者" }],
      search_match: { field: "album_artist", value: "编曲者" },
    },
  ]);
  assert.deepEqual(suggestCredits("凋葉", choices.circle), ["凋叶棕"]);
  assert.deepEqual(suggestCredits("nom", choices.artist), ["nomico"]);
  assert.deepEqual(suggestCredits("Jr.", choices.artist), ["Studio, Jr."]);
  assert.deepEqual(suggestCredits("", choices.artist), [
    "Luna",
    "めらみぽっぷ",
    "作曲者",
    "Studio, Jr.",
    "Mika",
    "nomico",
    "编曲者",
  ]);
  assert.deepEqual(suggestCredits("不匹配", choices.artist), []);
});

test("无搜索结果和没有归档计划显示不同操作", async () => {
  const filtered = await renderView("ArchiveTracksView", {
    ...archive,
    keyword: "雨",
  });
  assert.match(filtered, /暂无匹配曲目/);
  const empty = await renderView("ArchiveTracksView", {
    ...archive,
    plan: null,
  });
  assert.match(empty, /打开设置/);
});

test("没有选中作品时抽屉不会保留可聚焦控件", async () => {
  const html = await renderView("RightDrawer", {
    selection: null,
    state: null,
  });
  assert.doesNotMatch(html, /<aside|<button|<input/);
});

test("视图切换保留原生按钮和唯一的选中状态", async () => {
  for (const viewMode of ["grid", "table"]) {
    const html = await renderView("ArchiveTracksView", {
      ...archive,
      viewMode,
    });
    const label = viewMode === "grid" ? "封面网格" : "紧凑表格";
    assert.equal(html.match(/aria-pressed="true"/g)?.length, 1);
    assert.match(
      html,
      new RegExp(
        '<button[^>]*aria-label="' + label + '"[^>]*aria-pressed="true"',
      ),
    );
  }
});

test("已归档分轨的详情显示曲目和路径，不加载播放器", async () => {
  const html = await renderView("RightDrawer", {
    state: {
      plan: archive.plan,
      track_exists: archive.trackExists,
      cover_exists: archive.coverExists,
    },
    selection: { kind: "track", albumIdx: 0, trackIdx: 1 },
  });
  assert.match(html, /<aside[^>]*aria-hidden="false"/);
  assert.match(html, /已归档/);
  assert.match(html, /\/library\/春\/若葉\.flac/);
  assert.match(html, /aria-label="按社团筛选 Spring"/);
  assert.match(html, /aria-label="按歌手筛选 Luna"/);
  assert.match(html, /aria-label="按歌手筛选 Mika"/);
  assert.match(html, /aria-label="按专辑艺术家筛选 Vox"/);
  assert.match(html, /查找流媒体/);
  assert.doesNotMatch(html, /<audio|\/api\/audio|播放器/);
});

test("曲库详情没有社团时保留专辑艺术家和流媒体入口", async () => {
  const html = await renderView("RightDrawer", {
    state: { offline: false },
    selection: {
      kind: "catalog",
      album: {
        provider: "vocadb",
        album_id: "1",
        title: "冬",
        album_artist: "Spring",
        track_count: 1,
      },
    },
  });
  assert.match(html, /<dialog[^>]*aria-label="专辑详情"/);
  assert.doesNotMatch(html, /<aside/);
  assert.match(html, /aria-label="按专辑艺术家筛选 Spring"/);
  assert.doesNotMatch(html, /按社团筛选/);
  assert.match(html, /查找流媒体/);
});

test("专辑在分组前预览八条，保留同名多职和未归类的原始职务", async () => {
  const album = {
    provider: "vocadb",
    album_id: "10",
    title: "サクラ",
    track_count: 1,
    label: "Moon",
    publisher: "Moon",
    album_artist: "A, B feat. C",
    duration_seconds: 3601,
    credits: [
      { name: "A", role: "composer", artist_id: "1" },
      { name: "A", role: "arranger", artist_id: "1" },
      { name: "B", role: "composer", artist_id: "2" },
      { name: "Moon", role: "label", artist_id: "3" },
      { name: "D", role: "other", raw_role: "乐谱校对" },
      { name: "E", role: "session" },
      { name: "F", role: "lyricist" },
      { name: "G", role: "vocalist" },
      { name: "Ninth", role: "vocalist" },
    ],
  };
  const html = await renderView("RightDrawer", {
    selection: { kind: "catalog", album },
  });
  assert.equal(html.match(/<dt>作曲<\/dt>/g)?.length, 1);
  assert.equal(html.match(/<dt>厂牌<\/dt>/g)?.length, 1);
  assert.match(html, /<dt>发行商<\/dt><dd>Moon<\/dd>/);
  assert.match(html, /按专辑艺术家筛选 C/);
  assert.doesNotMatch(html, /按专辑艺术家筛选 [AB]|Ninth/);
  assert.match(html, /查看资料 · 作曲 A.*查看资料 · 作曲 B.*查看资料 · 编曲 A/);
  assert.match(html, /按署名检索 · 乐谱校对 D.*按署名检索 · session E/);
  assert.match(html, /展开全部 9 条署名/);
  assert.match(html, /1:00:01/);
  assert.match(html, /lang="ja">サクラ/);
});

async function renderProfile(artist, roles = []) {
  const { ArtistProfile } = await vite.ssrLoadModule(
    "/src/details/ArtistProfile.tsx",
  );
  return renderToStaticMarkup(
    createElement(ArtistProfile, {
      page: { artist, roles },
      creditedName: artist.name,
      albumCount: 12,
    }),
  );
}

test("社团没有简介和头像时仍保留文字介绍、作品和社团时间线", async () => {
  const html = await renderProfile(
    { name: "凋叶棕", provider: "touhoudb", artist_type: "Circle" },
    [{ role: "circle", album_count: 12 }],
  );
  assert.match(html, /artist-label"[^>]*>凋</);
  assert.match(html, /12 张专辑/);
  assert.match(html, /社团时间线/);
  assert.match(html, /<h3>文字介绍<\/h3>.*暂无介绍/);
  assert.doesNotMatch(html, /<img|展开全文|收录于/);
});

test("百科简介保留原备注、修订链接和许可，去掉重复的纯文本尾注", async () => {
  const url = "https://zh.wikipedia.org/w/index.php?oldid=42";
  const license = "https://creativecommons.org/licenses/by-sa/4.0/";
  const html = await renderProfile({
    name: "春",
    provider: "musicbrainz",
    description: `第一段。\n\n第二段。\n\n维基百科贡献者 · ${url}\nCC BY-SA 4.0 · ${license}`,
    description_language: "zh",
    description_url: url,
    disambiguation: "JP singer",
  });
  assert.match(html, /JP singer/);
  assert.match(html, /<h3>文字介绍<\/h3>/);
  assert.doesNotMatch(html, /暂无介绍/);
  assert.match(html, /lang="zh"><p>第一段。<\/p><p>第二段。<\/p>/);
  assert.ok(html.includes(`href="${url}"`));
  assert.ok(html.includes(`href="${license}"`));
  assert.equal(html.match(/维基百科贡献者/g)?.length, 1);
  assert.equal(html.match(/CC BY-SA 4\.0/g)?.length, 1);
});

test("多职务按专辑去重计数，原站简介只渲染安全链接", async () => {
  const html = await renderProfile(
    {
      name: "春",
      provider: "utaitedb",
      image_url: "https://user@invalid.example/",
      source_url: "javascript:alert(1)",
      description: ">[出处](https://example.org/) *歌手* <img src=x>",
    },
    [
      { role: "vocalist", album_count: 11 },
      { role: "lyricist", album_count: 4 },
    ],
  );
  assert.match(html, /12 张专辑/);
  assert.match(html, /演唱时间线/);
  assert.match(html, /<em>歌手<\/em>/);
  assert.match(html, /href="https:\/\/example.org\/"/);
  assert.doesNotMatch(html, /作词时间线|javascript:|<img/);
});

test("按来源和编号读取作者作品，拒绝错误身份，职务与排序独立", async (t) => {
  const { fetchArtistPage } = await vite.ssrLoadModule("/src/api.ts");
  const requests = [];
  const query = {
    provider: "vocadb",
    artistId: "9 +/名",
    role: "composer",
    sort: "release_asc",
    limit: 24,
    offset: 24,
  };
  t.mock.method(globalThis, "fetch", async (path) => {
    const url = new URL(path, "https://example.org");
    assert.equal(url.pathname, "/api/catalog/artist");
    requests.push(Object.fromEntries(url.searchParams));
    return Response.json({
      artist: { name: "A", provider: "vocadb", artist_id: query.artistId },
      roles: [{ role: "composer", album_count: 24 }],
      items: [],
      offset: 24,
      total: 24,
      limit: 24,
    });
  });
  const { signal } = new AbortController();
  await fetchArtistPage(query, signal);
  assert.deepEqual(requests[0], {
    provider: "vocadb",
    artist_id: query.artistId,
    role: "composer",
    sort: "release_asc",
    offset: "24",
    limit: "24",
  });
  await assert.rejects(
    fetchArtistPage(
      { ...query, provider: "bangumi", role: "", sort: "release_desc" },
      signal,
    ),
    /资料与请求不符/,
  );
  assert.equal(requests[1].role, undefined);
  assert.equal(requests[1].sort, undefined);
});

test("曲库和别名查询传递取消信号并保留搜索词中的特殊字符", async (t) => {
  const { fetchAliasesPage, fetchCatalogPage } =
    await vite.ssrLoadModule("/src/api.ts");
  const { signal } = new AbortController();
  const query = {
    provider: "touhoudb",
    q: "花 & 雪+!%",
    limit: 50,
    offset: 50,
  };
  const requests = [];
  t.mock.method(globalThis, "fetch", async (path, options) => {
    assert.equal(options?.signal, signal);
    const url = new URL(path, "http://localhost");
    requests.push([url.pathname, Object.fromEntries(url.searchParams)]);
    return Response.json({ items: [], total: 0, limit: 50, offset: 50 });
  });
  await fetchAliasesPage(query, signal);
  await fetchCatalogPage(
    { ...query, circle: " 海 ", artist: " Luna " },
    signal,
  );
  const params = { ...query, limit: "50", offset: "50" };
  assert.deepEqual(requests, [
    ["/api/aliases", params],
    ["/api/catalog", { ...params, circle: "海", artist: "Luna" }],
  ]);
});

test("公开曲库只向配置的 HTTPS 根地址请求专辑和分轨", async (t) => {
  const origin = "https://music.example.org";
  const pages = await createServer({
    ...vite.config.inlineConfig,
    define: {
      "import.meta.env.VITE_CATALOG_API_BASE": JSON.stringify(origin + "/"),
    },
  });
  t.after(() => pages.close());
  const api = await pages.ssrLoadModule("/src/api.ts");
  const { signal } = new AbortController();
  const requests = [];
  t.mock.method(globalThis, "fetch", async (path, options) => {
    const url = new URL(path);
    requests.push([options?.method ?? "GET", url.origin, url.pathname]);
    return Response.json([]);
  });
  await api.fetchCatalogPage(
    { provider: "", q: "", circle: "", artist: "", limit: 50, offset: 0 },
    signal,
  );
  await api.fetchCatalogTracks("touhoudb", "150");
  await assert.rejects(api.fetchUiState(signal), /只读曲库/);
  await assert.rejects(
    api.fetchStreamingLinks({ album: "冬" }, signal),
    /只读曲库/,
  );
  await assert.rejects(api.executeApply(), /只读曲库/);
  assert.deepEqual(requests, [
    ["GET", origin, "/api/catalog"],
    ["GET", origin, "/api/catalog/tracks"],
  ]);
});

test("曲库分页将发售顺序与筛选一起传给后端，默认排序省略参数", async (t) => {
  const { fetchCatalogPage } = await vite.ssrLoadModule("/src/api.ts");
  const { signal } = new AbortController();
  const filters = {
    provider: "touhoudb",
    q: "Bad Apple!!",
    circle: "Alstroemeria Records",
    artist: "nomico",
    limit: 50,
    offset: 50,
  };
  const requests = [];
  t.mock.method(globalThis, "fetch", async (path, options) => {
    assert.equal(options.signal, signal);
    const url = new URL(path, "http://localhost");
    requests.push(Object.fromEntries(url.searchParams));
    return Response.json({ items: [], total: 0, limit: 50, offset: 50 });
  });
  for (const sort of ["", "release_desc", "release_asc"]) {
    await fetchCatalogPage({ ...filters, sort }, signal);
  }
  const params = { ...filters, limit: "50", offset: "50" };
  assert.deepEqual(requests, [
    params,
    { ...params, sort: "release_desc" },
    { ...params, sort: "release_asc" },
  ]);
});

test("轮询只在曲库数据变化或同步结束时刷新分页", async () => {
  const { searchDataChanged } = await vite.ssrLoadModule("/src/api.ts");
  const state = {
    catalog_summary: {
      total_albums: 20,
      total_tracks: 30,
      tracks_with_lineage: 2,
      total_circle_aliases: 3,
    },
    sync_running: false,
    sync_cursors: [{ task_key: "catalog", updated_at: 42 }],
  };
  const next = structuredClone(state);
  assert.equal(searchDataChanged(state, next), false);
  next.sync_running = true;
  assert.equal(searchDataChanged(state, next), false);
  assert.equal(searchDataChanged(next, state), true);
  next.sync_cursors[0].updated_at++;
  assert.equal(searchDataChanged(state, next), true);
  for (const key of Object.keys(state.catalog_summary)) {
    const changed = structuredClone(state);
    changed.catalog_summary[key]++;
    assert.equal(searchDataChanged(state, changed), true);
  }
});

test("只查询选中作品的文字信息，保留部分平台失败的结果", async (t) => {
  const { fetchStreamingLinks } = await vite.ssrLoadModule("/src/api.ts");
  const query = { title: "花 & 雪", album: "冬", artist: "A+B", circle: "月" };
  const results = [
    {
      platform: "Deezer",
      status: "matched",
      title: query.title,
      artist: query.artist,
      album: query.album,
      url: "https://www.deezer.com/track/12",
    },
    { platform: "Apple Music 日本区", status: "failed" },
  ];
  t.mock.method(globalThis, "fetch", async (path) => {
    const url = new URL(path, "http://localhost");
    assert.equal(url.pathname, "/api/streaming");
    assert.deepEqual(Object.fromEntries(url.searchParams), query);
    return Response.json(results);
  });
  const selected = { ...query, output_file: "/private/rips/track.flac" };
  const response = await fetchStreamingLinks(
    selected,
    new AbortController().signal,
  );
  assert.deepEqual(response, results);
});

test("拒绝流媒体查询中未知站点的外链", async (t) => {
  const { fetchStreamingLinks } = await vite.ssrLoadModule("/src/api.ts");
  t.mock.method(globalThis, "fetch", async () =>
    Response.json([
      {
        platform: "Deezer",
        status: "matched",
        title: "花",
        artist: "月",
        album: "冬",
        url: "https://www.deezer.com.example.org/track/1",
      },
    ]),
  );
  await assert.rejects(
    fetchStreamingLinks({ album: "冬" }, new AbortController().signal),
    /无效的结果/,
  );
});

test("设置页保留服务端返回的来源顺序及空选择", async () => {
  const state = {
    source_root: "/rips",
    target_root: "/library",
    checkpoints: [],
    cache_stats: { http_entries: 0, checkpoints: 0 },
    catalog_summary: {
      total_albums: 0,
      total_tracks: 0,
      total_original_songs: 0,
      total_circle_aliases: 0,
      tracks_with_lineage: 0,
    },
  };
  const selected = await renderView("CheckpointsView", {
    state: { ...state, providers: ["music_brainz", "touhou_db"] },
    keyword: "",
  });
  assert.equal(selected.match(/checked=""/g)?.length, 2);
  assert.match(selected, /MusicBrainz[^位]*第 1 位/);
  assert.match(selected, /TouhouDB[^位]*第 2 位/);

  const empty = await renderView("CheckpointsView", {
    state: { ...state, providers: [] },
    keyword: "",
  });
  assert.doesNotMatch(empty, /checked=""/);
});

test("曲库区分没有匹配署名与没有入库数据", async () => {
  const catalog = {
    page: { offset: 0, limit: 50, total: 0, items: [] },
    syncCursors: [],
    keyword: "",
    provider: "",
    viewMode: "grid",
  };
  for (const credits of [
    { circle: "Spring", artist: "" },
    { circle: "", artist: "Luna" },
  ]) {
    const html = await renderView("CatalogView", { ...catalog, credits });
    assert.match(html, /aria-label="社团筛选"/);
    assert.match(html, /aria-label="作者筛选"/);
    assert.match(html, /暂无匹配专辑/);
  }
  const empty = await renderView("CatalogView", {
    ...catalog,
    credits: { circle: " ", artist: "" },
  });
  assert.match(empty, /曲库为空/);
});

test("曲库末页显示正确页码，禁止越界翻页", async () => {
  const html = await renderView("CatalogView", {
    page: {
      offset: 100,
      limit: 50,
      total: 101,
      items: [
        { provider: "vocadb", album_id: "1", title: "春", track_count: 3 },
      ],
    },
    syncCursors: [],
    keyword: "",
    credits: { circle: "", artist: "" },
    viewMode: "grid",
  });
  assert.match(html, /aria-label="查看 春"/);
  assert.match(html, /aria-label="跳转页码"[^>]*max="3"[^>]*value="3"/);
  assert.match(html, /<button[^>]*disabled[^>]*>下一页/);
});

const catalogSearch = {
  syncCursors: [],
  keyword: "Bad Apple!!",
  provider: "",
  credits: { circle: "", artist: "" },
  viewMode: "grid",
};

test("近似命中保留专辑、分轨和署名原文，精确命中不带标记", async () => {
  const album = {
    provider: "musicbrainz",
    album_id: "1",
    title: "春の夢",
    track_count: 6,
  };
  const track = { disc_number: 1, track_number: 2, title: "花火" };
  const hits = [
    { field: "title", value: album.title, approximate: true },
    { field: "artist", value: "亜咲花", track, approximate: true },
    { field: "track", value: "Fireworks", track, approximate: true },
    { field: "title", value: album.title },
  ];
  const items = hits.map((hit, index) => ({
    ...album,
    album_id: String(index),
    search_match: { track_count: hit.track ? 1 : 0, ...hit },
  }));
  for (const viewMode of ["grid", "table"]) {
    const html = await renderView("CatalogView", {
      ...catalogSearch,
      viewMode,
      page: { offset: 0, limit: 50, total: items.length, items },
    });
    assert.equal(html.match(/近似匹配/g)?.length, 3);
    assert.match(html, /专辑 春の夢/);
    assert.match(html, /1-02 · 花火/);
    assert.match(html, /作者 亜咲花/);
    assert.match(html, /曲目 Fireworks/);
  }
});

test("曲库按 musicbrainz 筛选，网格与表格都显示 MusicBrainz", async () => {
  const album = {
    provider: "musicbrainz",
    album_id: "f988293f-6b9c-4824-a901-26778394de5a",
    title: "The Bible",
    album_artist: "KOTOKO",
    track_count: 136,
  };
  for (const viewMode of ["grid", "table"]) {
    const html = await renderView("CatalogView", {
      ...catalogSearch,
      viewMode,
      provider: album.provider,
      page: { offset: 0, limit: 50, total: 1, items: [album] },
    });
    assert.match(html, /value="musicbrainz" selected="">MusicBrainz<\/option>/);
    assert.match(html, /class="tag tag-info">MusicBrainz<\/span>/);
  }
});

test("网格与表格保留选定的发行排序及后端的作品顺序", async () => {
  const first = {
    provider: "touhoudb",
    album_id: "2",
    title: "春",
    track_count: 2,
    release_date: "2020-04-01",
  };
  const second = { ...first, album_id: "1", title: "冬", release_date: null };
  for (const viewMode of ["grid", "table"]) {
    const html = await renderView("CatalogView", {
      ...catalogSearch,
      viewMode,
      sort: "release_asc",
      page: { offset: 0, limit: 50, total: 2, items: [first, second] },
    });
    assert.match(html, /aria-label="作品排序"/);
    assert.match(html, /value="release_desc">最新发行/);
    assert.match(html, /value="release_asc" selected="">最早发行/);
    assert.match(html, /春.*2020-04-01.*冬/);
  }
});

test("曲库搜索未完成时不显示空结果", async () => {
  const html = await renderView("CatalogView", {
    ...catalogSearch,
    loading: true,
    page: { offset: 0, limit: 50, total: 0, items: [] },
  });
  assert.match(html, /搜索中/);
  assert.doesNotMatch(html, /暂无匹配专辑|曲库为空|0 张专辑/);
});

test("曲库和别名加载失败只展示一次重试提示，不误报空库", async () => {
  for (const view of ["CatalogView", "AliasesView"]) {
    const html = await renderView(view, {
      ...catalogSearch,
      page: { offset: 0, limit: 50, total: 0, items: [] },
      loadError: createElement("button", { type: "button" }, "重试"),
    });
    assert.equal(html.match(/重试/g)?.length, 1);
    assert.doesNotMatch(html, /暂无匹配专辑|曲库为空|当前筛选无社团别名记录/);
    assert.doesNotMatch(html, /0 张专辑|0 条记录/);
  }
});

test("封面和表格都显示跨碟命中的曲号、原曲和其余命中数", async () => {
  const album = {
    provider: "touhoudb",
    album_id: "3",
    title: "Remixes",
    track_count: 20,
    search_match: {
      field: "original_title",
      value: "Bad Apple!!",
      track: { disc_number: 2, track_number: 3, title: "New Version" },
      track_count: 2,
    },
  };
  for (const viewMode of ["grid", "table"]) {
    const html = await renderView("CatalogView", {
      ...catalogSearch,
      viewMode,
      page: { offset: 0, limit: 50, total: 1, items: [album] },
    });
    assert.match(html, /2-03 · New Version/);
    assert.match(html, /原曲 Bad Apple!!/);
    assert.match(html, /另有 1 首/);
  }
});

test("专辑艺术家命中可与社团署名同时查看，不误标分轨", async () => {
  const album = {
    provider: "vocadb",
    album_id: "1",
    title: "春",
    circle: "Spring",
    album_artist: "Luna",
    track_count: 2,
    search_match: { field: "album_artist", value: "Luna", track_count: 0 },
  };
  const html = await renderView("CatalogView", {
    ...catalogSearch,
    keyword: "Luna",
    page: { offset: 0, limit: 50, total: 1, items: [album] },
  });
  assert.match(html, /Spring/);
  assert.match(html, /专辑艺术家 Luna/);
  assert.doesNotMatch(html, /另有/);
});

test("已显示的社团名称不再额外占用命中行", async () => {
  const album = {
    provider: "vocadb",
    album_id: "2",
    title: "春",
    circle: "Spring",
    track_count: 1,
    search_match: { field: "circle", value: "Spring", track_count: 0 },
  };
  const html = await renderView("CatalogView", {
    ...catalogSearch,
    keyword: "Spring",
    page: { offset: 0, limit: 50, total: 1, items: [album] },
  });
  assert.match(html, /Spring/);
  assert.doesNotMatch(html, /catalog-match/);
});

test("歌手时间线区分同名、同人多职和不同数据源", async (t) => {
  const { fetchTimelineReleases, performerTimeline, timelineKey } =
    await vite.ssrLoadModule("/src/timeline.ts");
  const credit = { name: "春", role: "vocalist", artist_id: "42" };
  const singer = performerTimeline("touhoudb", credit);
  assert.equal(
    performerTimeline("touhoudb", { ...credit, role: "lyricist" }),
    null,
  );
  assert.equal(timelineKey(singer), timelineKey({ ...singer, name: "別名" }));
  for (const changes of [
    { role: "circle" },
    { artistId: "3" },
    { provider: "vocadb" },
  ]) {
    assert.notEqual(
      timelineKey(singer),
      timelineKey({ ...singer, ...changes }),
    );
  }
  const requests = [];
  t.mock.method(globalThis, "fetch", async (path) => {
    const url = new URL(path, "https://example.org");
    assert.equal(url.pathname, "/api/catalog/artist");
    const params = Object.fromEntries(url.searchParams);
    requests.push(params);
    return Response.json({
      artist: {
        provider: params.provider,
        artist_id: params.artist_id,
        name: "春",
      },
      roles: [{ role: params.role, album_count: 201 }],
      items: [
        { provider: params.provider, album_id: "12", circle: "合作社团" },
      ],
      offset: 200,
      limit: 200,
      total: 201,
    });
  });
  for (const [provider, role] of [
    ["touhoudb", "vocalist"],
    ["bangumi", "artist"],
  ]) {
    const source = performerTimeline(provider, { ...credit, role });
    const page = await fetchTimelineReleases(
      source,
      200,
      new AbortController().signal,
    );
    assert.equal(page.albums[0].album_id, "12");
    assert.equal(page.nextOffset, null);
    assert.deepEqual(requests.at(-1), {
      provider,
      role,
      artist_id: "42",
      sort: "release_asc",
      offset: "200",
      limit: "200",
    });
  }
});

test("无编号的演唱署名按原名和职务核对，排除近似姓名", async (t) => {
  const { fetchTimelineReleases, performerTimeline } =
    await vite.ssrLoadModule("/src/timeline.ts");
  const source = performerTimeline("vocadb", {
    name: "Luna",
    role: "vocalist",
  });
  const exact = {
    provider: "vocadb",
    search_match: { field: "artist", value: "ＬＵＮＡ" },
  };
  t.mock.method(globalThis, "fetch", async (path) => {
    const url = new URL(path, "https://example.org");
    assert.equal(url.pathname, "/api/catalog");
    assert.equal(url.searchParams.get("role"), "vocalist");
    assert.equal(url.searchParams.get("artist"), "Luna");
    assert.equal(url.searchParams.get("provider"), "vocadb");
    assert.equal(url.searchParams.get("sort"), "release_asc");
    return Response.json({
      items: [
        exact,
        {
          provider: "vocadb",
          search_match: { field: "artist", value: "Luna II" },
        },
      ],
      total: 3,
    });
  });
  assert.deepEqual(
    await fetchTimelineReleases(source, 0, new AbortController().signal),
    {
      albums: [exact],
      nextOffset: 2,
    },
  );
});

test("网格和表格只给唯一匹配的主署名提供时间线，详情保留资料和演唱入口", async () => {
  const album = {
    provider: "bangumi",
    album_id: "7",
    title: "冬",
    album_artist: "亜咲花",
    track_count: 3,
    credits: [
      { name: "亜咲花", role: "lyricist", artist_id: "3" },
      { name: "亜咲花", role: "artist", artist_id: "3" },
      { name: "Luna", role: "vocalist" },
    ],
  };
  for (const viewMode of ["grid", "table"]) {
    const html = await renderView("CatalogView", {
      ...catalogSearch,
      viewMode,
      page: {
        offset: 0,
        limit: 50,
        total: 2,
        items: [
          album,
          { ...album, album_id: "8", album_artist: "亜咲花 / Luna" },
        ],
      },
    });
    assert.equal(html.match(/查看 亜咲花 的专辑时间线/g)?.length, 1);
    assert.doesNotMatch(html, /查看 亜咲花 \/ Luna 的专辑时间线/);
  }
  const html = await renderView("RightDrawer", {
    selection: { kind: "catalog", album },
  });
  assert.match(html, /查看资料 · 艺术家 亜咲花/);
  assert.match(html, /查看 亜咲花 的艺术家时间线/);
  assert.match(html, /按署名检索 · 演唱 Luna/);
  assert.match(html, /查看 Luna 的演唱时间线/);
  assert.doesNotMatch(html, /作词时间线/);
});

test("时间线只关联同名社团的编号，忽略厂牌和联合署名", async () => {
  const { albumCircle } = await vite.ssrLoadModule("/src/timeline.ts");
  const album = {
    provider: "touhoudb",
    circle: " Spring ",
    credits: [
      { name: "Spring", role: "label", artist_id: "1" },
      { name: "Spring Music", role: "circle", artist_id: "2" },
    ],
  };
  const source = { provider: album.provider, name: "Spring", role: "circle" };
  assert.equal(albumCircle({ ...album, circle: " " }), null);
  assert.deepEqual(albumCircle(album), source);
  album.credits.push({ name: "ＳＰＲＩＮＧ", role: "circle", artist_id: "3" });
  assert.deepEqual(albumCircle(album), { ...source, artistId: "3" });
});

test("时间线按社团编号读取一页，保留合作专辑及发行顺序", async (t) => {
  const { fetchTimelineReleases } =
    await vite.ssrLoadModule("/src/timeline.ts");
  const source = {
    provider: "touhoudb",
    name: "春",
    artistId: "42",
    role: "circle",
  };
  const items = [
    { provider: source.provider, circle: "冬", release_date: "2019-03" },
    { provider: source.provider, circle: "春", release_date: null },
  ];
  t.mock.method(globalThis, "fetch", async (path) => {
    const url = new URL(path, "https://example.org");
    assert.equal(url.pathname, "/api/catalog/artist");
    assert.deepEqual(Object.fromEntries(url.searchParams), {
      provider: source.provider,
      artist_id: source.artistId,
      role: "circle",
      sort: "release_asc",
      offset: "200",
      limit: "200",
    });
    return Response.json({
      artist: { provider: source.provider, name: "Spring", artist_id: "42" },
      roles: [{ role: "circle", album_count: 202 }],
      items,
      offset: 200,
      limit: 200,
      total: 202,
    });
  });
  const { signal } = new AbortController();
  assert.deepEqual(await fetchTimelineReleases(source, 200, signal), {
    albums: items,
    nextOffset: null,
  });
});

test("按名加载时间线排除近似社团，整页被过滤也可继续", async (t) => {
  const { fetchTimelineReleases } =
    await vite.ssrLoadModule("/src/timeline.ts");
  const source = { provider: "bangumi", name: "Spring", role: "circle" };
  const exact = { provider: source.provider, circle: " Ｓｐｒｉｎｇ " };
  const similar = { provider: source.provider, circle: "Spring Music" };
  const fetchPage = t.mock.method(globalThis, "fetch", async (path) => {
    const url = new URL(path, "https://example.org");
    assert.equal(url.pathname, "/api/catalog");
    assert.equal(url.searchParams.get("provider"), source.provider);
    assert.equal(url.searchParams.get("circle"), source.name);
    assert.equal(url.searchParams.get("sort"), "release_asc");
    const offset = Number(url.searchParams.get("offset"));
    const items = offset ? [similar, exact] : Array(200).fill(similar);
    return Response.json({ items, offset, limit: 200, total: 202 });
  });
  const { signal } = new AbortController();
  const first = await fetchTimelineReleases(source, 0, signal);
  assert.deepEqual(first, { albums: [], nextOffset: 200 });
  assert.equal(fetchPage.mock.callCount(), 1);
  assert.deepEqual(
    await fetchTimelineReleases(source, first.nextOffset, signal),
    {
      albums: [exact],
      nextOffset: null,
    },
  );
});

test("网格、表格和专辑详情分别提供社团时间线入口", async () => {
  const album = {
    provider: "touhoudb",
    album_id: "42",
    title: "春",
    circle: "Spring",
    track_count: 2,
  };
  const label = /aria-label="查看 Spring 的专辑时间线"/;
  for (const viewMode of ["grid", "table"]) {
    const html = await renderView("CatalogView", {
      ...catalogSearch,
      viewMode,
      page: { offset: 0, limit: 50, total: 1, items: [album] },
    });
    assert.match(html, label);
  }
  const details = await renderView("RightDrawer", {
    selection: { kind: "catalog", album },
  });
  assert.match(details, label);
  assert.match(details, /aria-label="按社团筛选 Spring"/);
  assert.doesNotMatch(details, /查看社团资料/);
  const linked = await renderView("RightDrawer", {
    selection: {
      kind: "catalog",
      album: {
        ...album,
        credits: [{ name: "Spring", role: "circle", artist_id: "27" }],
      },
    },
  });
  assert.match(linked, /aria-label="查看社团资料 Spring"/);
  assert.match(linked, label);
});

test("收起专辑时重新测量封面位置，适应打开后旋转屏幕", async () => {
  const { animateAlbum } = await vite.ssrLoadModule(
    "/src/details/albumMotion.ts",
  );
  const dialog = {
    getBoundingClientRect: () => ({
      left: 100,
      top: 20,
      right: 500,
      bottom: 700,
    }),
    querySelector: () => ({
      getBoundingClientRect: () => ({
        left: 130,
        top: 100,
        right: 230,
        bottom: 200,
        width: 100,
        height: 100,
      }),
    }),
    animate: (frames) => frames,
  };
  const source = { left: 30, top: 80, width: 150, height: 150 };
  const origin = { getBoundingClientRect: () => source };
  const entry = animateAlbum(dialog, origin, "open");
  assert.equal(entry[0].transform, "translate(-115px, -60px) scale(1.5, 1.5)");
  source.left = 360;
  const exit = animateAlbum(dialog, origin, "close");
  assert.deepEqual(exit[0], entry[1]);
  assert.equal(exit[1].transform, "translate(215px, -60px) scale(1.5, 1.5)");
});

test("专辑详情按需读取相关专辑，按来源与编号传参", async (t) => {
  const { fetchRelatedAlbums } = await vite.ssrLoadModule("/src/api.ts");
  const album = {
    provider: "touhoudb",
    album_id: "1 +/名",
    title: "冬",
    track_count: 2,
  };
  const match = {
    album: { ...album, album_id: "2", title: "雪" },
    shared: [{ name: "A", role: "composer", artist_id: "9" }],
  };
  const fetch = t.mock.method(globalThis, "fetch", async (path) => {
    const url = new URL(path, "https://example.org");
    assert.equal(url.pathname, "/api/catalog/related");
    assert.deepEqual(Object.fromEntries(url.searchParams), {
      provider: album.provider,
      album_id: album.album_id,
    });
    return Response.json([match]);
  });
  const html = await renderView("RightDrawer", {
    selection: { kind: "catalog", album },
  });
  assert.match(html, /<details class="related-albums">/);
  assert.equal(fetch.mock.callCount(), 0);
  const albums = await fetchRelatedAlbums(
    album.provider,
    album.album_id,
    new AbortController().signal,
  );
  assert.deepEqual(albums, [match]);
});

test("相关专辑排除自身、跨站条目、重复结果和空署名", async (t) => {
  const { fetchRelatedAlbums } = await vite.ssrLoadModule("/src/api.ts");
  const album = { provider: "touhoudb", album_id: "2", title: "冬" };
  const match = {
    album,
    shared: [{ name: "A", artist_id: "3", role: "composer" }],
  };
  let result = [];
  t.mock.method(globalThis, "fetch", async () => Response.json(result));
  const query = () =>
    fetchRelatedAlbums("touhoudb", "1", new AbortController().signal);
  assert.deepEqual(await query(), []);
  for (result of [
    [{ ...match, album: { ...album, album_id: "1" } }],
    [{ ...match, album: { ...album, provider: "vocadb" } }],
    [match, match],
    [{ ...match, shared: [] }],
  ]) {
    await assert.rejects(query(), /共同署名与请求不符/);
  }
});
