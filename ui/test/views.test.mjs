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
  const module = await vite.ssrLoadModule(`/src/components/${name}.tsx`);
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
  assert.match(html, /aria-label="按专辑艺术家筛选 Spring"/);
  assert.doesNotMatch(html, /按社团筛选/);
  assert.match(html, /查找流媒体/);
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
    assert.match(html, /aria-label="歌手筛选"/);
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
