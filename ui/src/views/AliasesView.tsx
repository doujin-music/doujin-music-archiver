import { useState } from "react";
import type { ReactElement } from "react";
import { providerLabel } from "../credits";
import type { CircleAliasEntry, PagedResponse } from "../types";
import {
  PageHeading,
  Pagination,
  SourceFilter,
} from "../components/LibraryControls";
import { ActionButton } from "../components/MotionControls";

interface Props {
  page: PagedResponse<CircleAliasEntry>;
  loading: boolean;
  loadError?: ReactElement | null;
  provider: string;
  onProviderChange: (provider: string) => void;
  onPageChange: (nextOffset: number) => void;
  onPinAlias: (canonical: string, aliases: string[]) => Promise<void>;
}

/** Manage canonical circle names and alternate spellings. */
export function AliasesView({
  page,
  loading,
  loadError,
  provider,
  onProviderChange,
  onPageChange,
  onPinAlias,
}: Props) {
  const [canonical, setCanonical] = useState("");
  const [aliasesRaw, setAliasesRaw] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState("");
  const failed = Boolean(loadError) && page.items.length === 0;
  const count = loading ? "搜索中…" : page.total.toLocaleString() + " 条记录";

  async function handleAdd(e: React.FormEvent) {
    e.preventDefault();
    const canon = canonical.trim();
    const list = aliasesRaw
      .split(",")
      .map((x) => x.trim())
      .filter(Boolean);
    if (!canon || list.length === 0) {
      setError("请填写标准名和至少一个别名。");
      return;
    }
    setError("");
    setSubmitting(true);
    try {
      await onPinAlias(canon, list);
      setCanonical("");
      setAliasesRaw("");
    } catch (err) {
      setError(
        "保存别名失败，" + (err instanceof Error ? err.message : String(err)),
      );
    } finally {
      setSubmitting(false);
    }
  }

  return (
    <>
      <PageHeading title="社团别名" count={failed ? "" : count} />
      <form className="filter-strip aliases-form" onSubmit={handleAdd}>
        <SourceFilter
          value={provider}
          onChange={onProviderChange}
          includeManual
        />
        <input
          aria-label="社团标准名"
          placeholder="社团标准名"
          value={canonical}
          onChange={(e) => setCanonical(e.target.value)}
          required
        />
        <input
          aria-label="别名"
          placeholder="别名，多个用逗号分隔"
          value={aliasesRaw}
          onChange={(e) => setAliasesRaw(e.target.value)}
          required
        />
        <ActionButton type="submit" className="primary" disabled={submitting}>
          钉选别名
        </ActionButton>
      </form>
      {error && (
        <p className="error-message" role="alert">
          {error}
        </p>
      )}
      {loadError}
      <div className="table-wrap" aria-busy={loading} hidden={failed}>
        <table className="compact-table">
          <thead>
            <tr>
              <th style={{ width: "30%" }}>社团归一标准名</th>
              <th>异体字 / 罗马音 / 假名别名</th>
              <th style={{ width: "24%" }}>归一化键 (Key)</th>
              <th style={{ width: 104 }}>来源</th>
            </tr>
          </thead>
          <tbody>
            {failed ? null : loading || page.items.length === 0 ? (
              <tr>
                <td
                  colSpan={4}
                  className="muted"
                  style={{ textAlign: "center", padding: "22px 0" }}
                >
                  {loading ? "搜索中…" : "当前筛选无社团别名记录"}
                </td>
              </tr>
            ) : (
              page.items.map((item) => (
                <tr
                  key={item.alias_norm}
                  onClick={() => setCanonical(item.canonical_name)}
                  title="点击填入标准主名输入框"
                >
                  <td>
                    <button type="button" className="item-title">
                      {item.canonical_name}
                    </button>
                  </td>
                  <td title={item.alias_raw}>{item.alias_raw}</td>
                  <td className="mono muted">{item.alias_norm}</td>
                  <td>
                    <span
                      className={`tag ${item.source_provider === "manual" ? "tag-ok" : "tag-info"}`}
                    >
                      {providerLabel(item.source_provider)}
                    </span>
                  </td>
                </tr>
              ))
            )}
          </tbody>
        </table>
      </div>

      {!loading && <Pagination page={page} onPageChange={onPageChange} />}
    </>
  );
}
