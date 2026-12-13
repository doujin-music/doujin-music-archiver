import { useEffect, useState } from "react";
import type {
  OutputAudioFormat,
  ProviderKind,
  UiStatePayload,
} from "../types";

const ALL_PROVIDERS: Array<{ id: ProviderKind; label: string }> = [
  { id: "touhoudb", label: "TouhouDB" },
  { id: "vocadb", label: "VocaDB" },
  { id: "utaitedb", label: "UtaiteDB" },
  { id: "vgmdb", label: "VGMdb" },
  { id: "bangumi", label: "Bangumi" },
  { id: "musicbrainz", label: "MusicBrainz" },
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

export function CheckpointsView({
  state,
  keyword,
  onSaveConfig,
  onTriggerSync,
}: Props) {
  const [srcInput, setSrcInput] = useState("");
  const [tgtInput, setTgtInput] = useState("");
  const [fmtInput, setFmtInput] = useState<OutputAudioFormat>("flac");
  const [offlineInput, setOfflineInput] = useState(false);
  const [provInput, setProvInput] = useState<ProviderKind[]>([
    "touhoudb",
    "vocadb",
    "utaitedb",
    "vgmdb",
    "bangumi",
    "musicbrainz",
  ]);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    if (!state) return;
    setSrcInput(state.source_root || "");
    setTgtInput(state.target_root || "");
    setFmtInput(state.output_format || state.plan?.output_format || "flac");
    setOfflineInput(Boolean(state.offline));
    if (state.providers && state.providers.length > 0) {
      setProvInput(state.providers);
    }
  }, [state]);

  function toggleProvider(p: ProviderKind) {
    setProvInput((prev) =>
      prev.includes(p) ? prev.filter((x) => x !== p) : [...prev, p],
    );
  }

  const checkpoints = state?.checkpoints ?? [];
  const lastReport = state?.last_report ?? null;
  const cs = state?.catalog_summary;

  const q = keyword.trim().toLowerCase();
  const filtered = checkpoints.filter((cp) => {
    if (!q) return true;
    const hay = [
      cp.job_id,
      cp.album_key,
      cp.source_dir,
      cp.target_dir,
      cp.status,
    ]
      .filter(Boolean)
      .join(" ")
      .toLowerCase();
    return hay.includes(q);
  });

  return (
    <div className="pane-fade">
      <div className="settings-grid">
        <form
          className="panel-box"
          onSubmit={async (e) => {
            e.preventDefault();
            setSaving(true);
            try {
              await onSaveConfig({
                source_root: srcInput.trim(),
                target_root: tgtInput.trim(),
                output_format: fmtInput,
                providers: provInput,
                offline: offlineInput,
                rebuild_plan: true,
              });
            } finally {
              setSaving(false);
            }
          }}
        >
          <h3>抓轨源目录与归档策略</h3>
          <div className="form-row">
            <label>源抓轨目录 (只读)</label>
            <input
              className="ctrl-input mono"
              style={{ flex: 1 }}
              value={srcInput}
              onChange={(e) => setSrcInput(e.target.value)}
              required
            />
          </div>
          <div className="form-row">
            <label>目标归档目录</label>
            <input
              className="ctrl-input mono"
              style={{ flex: 1 }}
              value={tgtInput}
              onChange={(e) => setTgtInput(e.target.value)}
              required
            />
          </div>
          <div className="form-row">
            <label>无损输出格式</label>
            <select
              className="ctrl-select"
              style={{ flex: 1 }}
              value={fmtInput}
              onChange={(e) => setFmtInput(e.target.value as OutputAudioFormat)}
            >
              <option value="flac">FLAC (无损压缩 + 封面与原曲标签内嵌)</option>
              <option value="wav">WAV (PCM 16-bit)</option>
              <option value="copy">Copy (单曲直拷流，CUE 自动转 FLAC)</option>
            </select>
          </div>
          <div className="form-row">
            <label>纯离线曲库匹配 (不发外网请求)</label>
            <input
              type="checkbox"
              checked={offlineInput}
              onChange={(e) => setOfflineInput(e.target.checked)}
            />
          </div>
          <div style={{ marginBottom: 10 }}>
            <div className="muted" style={{ fontSize: 11, marginBottom: 5 }}>
              元数据检索优先级
            </div>
            <div className="provider-chips">
              {ALL_PROVIDERS.map((p) => {
                const checked = provInput.includes(p.id);
                return (
                  <button
                    key={p.id}
                    type="button"
                    className={`provider-chip ${checked ? "checked" : ""}`}
                    onClick={() => toggleProvider(p.id)}
                  >
                    {checked ? "✓ " : ""}
                    {p.label}
                  </button>
                );
              })}
            </div>
          </div>
          <button
            type="submit"
            className="btn primary"
            style={{ width: "100%" }}
            disabled={saving}
          >
            {saving ? "正在扫描并生成计划..." : "保存配置并重新生成计划 (Plan)"}
          </button>
        </form>

        <div className="panel-box">
          <h3>本地 SQLite 曲库与增量同步</h3>
          <div
            style={{
              fontSize: 12,
              color: "var(--muted)",
              lineHeight: 1.75,
              marginBottom: 12,
            }}
          >
            <div>
              <strong style={{ color: "var(--title)" }}>入库规模：</strong>
              专辑 {(cs?.total_albums ?? 0).toLocaleString()} 张 · 分轨{" "}
              {(cs?.total_tracks ?? 0).toLocaleString()} 首 · 原曲{" "}
              {(cs?.total_original_songs ?? 0).toLocaleString()} 首 · 社团别名{" "}
              {(cs?.total_circle_aliases ?? 0).toLocaleString()} 条
            </div>
            <div>
              <strong style={{ color: "var(--title)" }}>字段完整度：</strong>
              社团 {cs?.circle_non_empty_pct ?? 0}% · 盘号{" "}
              {cs?.catalog_no_non_empty_pct ?? 0}% · 日期{" "}
              {cs?.release_date_non_empty_pct ?? 0}% · 封面{" "}
              {cs?.cover_non_empty_pct ?? 0}% · 原曲溯源{" "}
              {(cs?.tracks_with_lineage ?? 0).toLocaleString()} 首 (
              {cs?.lineage_pct ?? 0}%)
            </div>
            <div>
              <strong style={{ color: "var(--title)" }}>缓存健康：</strong>
              HTTP 缓存 {state?.cache_stats.http_entries ?? 0} 条 · 归档断点{" "}
              {state?.cache_stats.checkpoints ?? 0} 条
            </div>
          </div>

          <button
            type="button"
            className="btn primary"
            disabled={state?.sync_running === true}
            onClick={onTriggerSync}
          >
            {state?.sync_running
              ? "后台增量同步运行中..."
              : "立即触发水位线增量同步"}
          </button>

          {lastReport && (
            <div
              style={{
                borderTop: "1px solid var(--border)",
                marginTop: 12,
                paddingTop: 10,
                fontSize: 11,
                color: "var(--muted)",
              }}
            >
              最近归档报告 ({lastReport.job_id})：完成{" "}
              {lastReport.completed_albums}/{lastReport.total_albums} 碟 · 新写入{" "}
              {lastReport.written_tracks} 轨 · 重复跳过 (duplicates){" "}
              {lastReport.duplicates} 轨 · 失败 {lastReport.failures}
            </div>
          )}
        </div>
      </div>

      <div className="table-wrap">
        <table className="compact-table">
          <thead>
            <tr>
              <th style={{ width: "16%" }}>任务 ID</th>
              <th style={{ width: "15%" }}>专辑键</th>
              <th style={{ width: 92 }}>状态</th>
              <th style={{ width: 84 }}>已写入</th>
              <th style={{ width: 96 }}>重复跳过</th>
              <th>目标归档目录</th>
            </tr>
          </thead>
          <tbody>
            {filtered.length === 0 ? (
              <tr>
                <td
                  colSpan={6}
                  className="muted"
                  style={{ textAlign: "center", padding: "20px 0" }}
                >
                  暂无归档断点记录
                </td>
              </tr>
            ) : (
              filtered.map((cp) => {
                const cls =
                  cp.status === "completed"
                    ? "tag-ok"
                    : cp.status === "in_progress"
                      ? "tag-info"
                      : "tag-warn";
                const tip = [
                  `源目录: ${cp.source_dir}`,
                  cp.error_msg ? `信息: ${cp.error_msg}` : "",
                ]
                  .filter(Boolean)
                  .join(" | ");
                return (
                  <tr
                    key={`${cp.job_id}:${cp.album_key}`}
                    title={tip}
                    style={{ cursor: "default" }}
                  >
                    <td className="mono">{cp.job_id}</td>
                    <td className="mono">{cp.album_key}</td>
                    <td>
                      <span className={`tag ${cls}`}>{cp.status}</span>
                    </td>
                    <td>{cp.tracks_written}</td>
                    <td>{cp.tracks_duplicate}</td>
                    <td className="mono muted">{cp.target_dir || "—"}</td>
                  </tr>
                );
              })
            )}
          </tbody>
        </table>
      </div>
    </div>
  );
}
