import { useState } from "react";
import type { FormEvent } from "react";
import type {
  CheckpointRecord,
  OutputAudioFormat,
  ProviderKind,
  UiStatePayload,
} from "../types";
import { ActionButton } from "../components/MotionControls";
import "./settings.css";

const ALL_PROVIDERS: ReadonlyArray<{ id: ProviderKind; label: string }> = [
  { id: "touhou_db", label: "TouhouDB" },
  { id: "voca_db", label: "VocaDB" },
  { id: "utaite_db", label: "UtaiteDB" },
  { id: "vgmdb", label: "VGMdb" },
  { id: "bangumi", label: "Bangumi" },
  { id: "music_brainz", label: "MusicBrainz" },
];

const OUTPUT_FORMATS: ReadonlyArray<{
  id: OutputAudioFormat;
  label: string;
  description: string;
}> = [
  { id: "flac", label: "FLAC", description: "无损压缩，嵌入封面与原曲标签。" },
  { id: "wav", label: "WAV", description: "使用 16 位 PCM 格式。" },
  {
    id: "copy",
    label: "Copy",
    description: "直接复制单曲，CUE 分轨输出为 FLAC。",
  },
];

interface Props {
  state: UiStatePayload | null;
  keyword: string;
  onSaveConfig: (cfg: {
    source_root: string;
    target_root: string;
    output_format: OutputAudioFormat;
    providers: ProviderKind[];
    offline: boolean;
    rebuild_plan: boolean;
  }) => Promise<void>;
  onTriggerSync: () => Promise<void>;
}

function ArchiveSettings({
  initial,
  onSaveConfig,
}: {
  initial: UiStatePayload;
  onSaveConfig: Props["onSaveConfig"];
}) {
  // 轮询会刷新曲库和断点，表单只在进入设置页时读取初值。
  const [source, setSource] = useState(initial.source_root);
  const [target, setTarget] = useState(initial.target_root);
  const [format, setFormat] = useState(
    initial.output_format ?? initial.plan?.output_format ?? "flac",
  );
  const [offline, setOffline] = useState(initial.offline ?? false);
  const [providers, setProviders] = useState(
    () => initial.providers ?? ALL_PROVIDERS.map(({ id }) => id),
  );
  const [saving, setSaving] = useState(false);

  function toggleProvider(id: ProviderKind) {
    setProviders((prev) =>
      prev.includes(id) ? prev.filter((item) => item !== id) : [...prev, id],
    );
  }

  async function saveSettings(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaving(true);
    try {
      await onSaveConfig({
        source_root: source.trim(),
        target_root: target.trim(),
        output_format: format,
        providers,
        offline,
        rebuild_plan: true,
      });
    } finally {
      setSaving(false);
    }
  }

  return (
    <form
      className="settings-panel"
      aria-labelledby="archive-settings"
      onSubmit={saveSettings}
    >
      <h2 id="archive-settings">归档设置</h2>
      <div className="settings-fields">
        <label className="settings-field">
          源抓轨目录（只读）
          <input
            value={source}
            onChange={(e) => setSource(e.target.value)}
            required
          />
        </label>
        <label className="settings-field">
          目标归档目录
          <input
            value={target}
            onChange={(e) => setTarget(e.target.value)}
            required
          />
        </label>
        <label className="settings-row">
          无损输出格式
          <select
            value={format}
            onChange={(e) => {
              const selected = OUTPUT_FORMATS.find(
                ({ id }) => id === e.target.value,
              );
              if (selected) setFormat(selected.id);
            }}
          >
            {OUTPUT_FORMATS.map(({ id, label }) => (
              <option key={id} value={id}>
                {label}
              </option>
            ))}
          </select>
        </label>
        <p className="muted">
          {OUTPUT_FORMATS.find(({ id }) => id === format)?.description}
        </p>
        <label className="settings-row">
          仅使用本地曲库匹配
          <input
            type="checkbox"
            checked={offline}
            onChange={(e) => setOffline(e.target.checked)}
          />
        </label>
      </div>
      <details>
        <summary>元数据来源</summary>
        <div className="settings-fields">
          <p className="muted">
            联网时按勾选顺序检索，重新勾选可将来源移至末尾。
          </p>
          {ALL_PROVIDERS.map(({ id, label }) => {
            const priority = providers.indexOf(id) + 1;
            return (
              <label className="settings-row" key={id}>
                <span>
                  {label}
                  {priority > 0 && (
                    <span className="muted"> · 第 {priority} 位</span>
                  )}
                </span>
                <input
                  type="checkbox"
                  checked={priority > 0}
                  onChange={() => toggleProvider(id)}
                />
              </label>
            );
          })}
        </div>
      </details>
      <footer>
        <ActionButton type="submit" className="primary" disabled={saving}>
          {saving ? "正在生成计划…" : "保存并生成计划"}
        </ActionButton>
      </footer>
    </form>
  );
}

function CatalogSettings({
  state,
  onTriggerSync,
}: {
  state: UiStatePayload;
  onTriggerSync: Props["onTriggerSync"];
}) {
  const {
    catalog_summary: catalog,
    last_report: report,
    cache_stats: cache,
  } = state;

  return (
    <section className="settings-panel" aria-labelledby="catalog-settings">
      <h2 id="catalog-settings">曲库管理</h2>
      <div className="settings-fields">
        <ActionButton
          type="button"
          className="primary"
          disabled={state.sync_running}
          onClick={onTriggerSync}
        >
          {state.sync_running ? "正在同步…" : "一键增量同步"}
        </ActionButton>
        <p className="muted">
          本地曲库有 {catalog.total_albums.toLocaleString()} 张专辑、
          {catalog.total_tracks.toLocaleString()} 首曲目、
          {catalog.total_original_songs.toLocaleString()} 首原曲和{" "}
          {catalog.total_circle_aliases.toLocaleString()} 条社团别名。
        </p>
      </div>
      <details>
        <summary>元数据完整度</summary>
        <div className="settings-fields">
          <p className="muted">
            社团 {catalog.circle_non_empty_pct}% · 盘号{" "}
            {catalog.catalog_no_non_empty_pct}% · 日期{" "}
            {catalog.release_date_non_empty_pct}% · 封面{" "}
            {catalog.cover_non_empty_pct}%
          </p>
          <p className="muted">
            已关联原曲 {catalog.tracks_with_lineage.toLocaleString()} 首（
            {catalog.lineage_pct}%）
          </p>
        </div>
      </details>
      <details>
        <summary>缓存与断点</summary>
        <div className="settings-fields">
          <p className="muted">
            HTTP 缓存 {cache.http_entries.toLocaleString()} 条 · 归档断点{" "}
            {cache.checkpoints.toLocaleString()} 条
          </p>
        </div>
      </details>
      {report && (
        <details>
          <summary>最近归档报告</summary>
          <div className="settings-fields">
            <p className="mono">{report.job_id}</p>
            <p className="muted">
              已完成 {report.completed_albums}/{report.total_albums} 张专辑 ·
              新写入 {report.written_tracks} 轨 · 重复跳过 {report.duplicates}{" "}
              轨 · 失败 {report.failures} 轨
            </p>
          </div>
        </details>
      )}
    </section>
  );
}

function CheckpointTable({
  checkpoints,
  keyword,
}: {
  checkpoints: readonly CheckpointRecord[];
  keyword: string;
}) {
  const query = keyword.trim().toLowerCase();
  const filtered = checkpoints.filter((cp) => {
    if (!query) return true;
    return [cp.job_id, cp.album_key, cp.source_dir, cp.target_dir, cp.status]
      .join(" ")
      .toLowerCase()
      .includes(query);
  });

  return (
    <section
      className="settings-checkpoints"
      aria-labelledby="checkpoint-title"
    >
      <div className="section-heading">
        <h2 id="checkpoint-title">归档断点</h2>
        <span className="page-count">
          {filtered.length.toLocaleString()} 条记录
        </span>
      </div>
      <div className="table-wrap">
        <table className="compact-table">
          <thead>
            <tr>
              <th style={{ width: "16%" }}>任务 ID</th>
              <th style={{ width: "15%" }}>专辑键</th>
              <th style={{ width: 100 }}>状态</th>
              <th style={{ width: 64 }}>已写入</th>
              <th style={{ width: 74 }}>重复跳过</th>
              <th>目标归档目录</th>
            </tr>
          </thead>
          <tbody>
            {filtered.length === 0 ? (
              <tr>
                <td colSpan={6} className="muted">
                  {query ? "没有匹配的归档断点" : "暂无归档断点记录"}
                </td>
              </tr>
            ) : (
              filtered.map((cp) => {
                let statusClass = "tag-warn";
                if (cp.status === "completed") statusClass = "tag-ok";
                if (cp.status === "in_progress") statusClass = "tag-info";
                const tip = [cp.source_dir, cp.error_msg]
                  .filter(Boolean)
                  .join(" · ");
                return (
                  <tr key={`${cp.job_id}:${cp.album_key}`} title={tip}>
                    <td className="mono" title={cp.job_id}>
                      {cp.job_id}
                    </td>
                    <td className="mono" title={cp.album_key}>
                      {cp.album_key}
                    </td>
                    <td>
                      <span className={`tag ${statusClass}`}>{cp.status}</span>
                    </td>
                    <td>{cp.tracks_written}</td>
                    <td>{cp.tracks_duplicate}</td>
                    <td
                      className="mono muted"
                      title={cp.target_dir ?? undefined}
                    >
                      {cp.target_dir || "—"}
                    </td>
                  </tr>
                );
              })
            )}
          </tbody>
        </table>
      </div>
    </section>
  );
}

/** 管理归档配置与曲库同步，并按全局搜索词筛选断点。 */
export function CheckpointsView({
  state,
  keyword,
  onSaveConfig,
  onTriggerSync,
}: Props) {
  return (
    <>
      <div className="page-heading">
        <div>
          <h1>设置与断点</h1>
        </div>
      </div>
      {state ? (
        <div className="settings-page">
          <ArchiveSettings initial={state} onSaveConfig={onSaveConfig} />
          <CatalogSettings state={state} onTriggerSync={onTriggerSync} />
          <CheckpointTable checkpoints={state.checkpoints} keyword={keyword} />
        </div>
      ) : (
        <p className="muted" role="status">
          正在读取设置…
        </p>
      )}
    </>
  );
}
