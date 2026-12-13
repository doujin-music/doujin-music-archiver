import { useState } from "react";
import type { CircleAliasEntry, PagedResponse } from "../types";

interface Props {
  page: PagedResponse<CircleAliasEntry>;
  provider: string;
  onProviderChange: (provider: string) => void;
  onPageChange: (nextOffset: number) => void;
  onPinAlias: (canonical: string, aliases: string[]) => Promise<void>;
}

export function AliasesView({
  page,
  provider,
  onProviderChange,
  onPageChange,
  onPinAlias,
}: Props) {
  const [canonical, setCanonical] = useState("");
  const [aliasesRaw, setAliasesRaw] = useState("");
  const [submitting, setSubmitting] = useState(false);

  const currentPage = Math.floor(page.offset / page.limit) + 1;
  const totalPages = Math.max(1, Math.ceil(page.total / page.limit));

  async function handleAdd(e: React.FormEvent) {
    e.preventDefault();
    const canon = canonical.trim();
    const list = aliasesRaw
      .split(",")
      .map((x) => x.trim())
      .filter(Boolean);
    if (!canon || list.length === 0) return;
    setSubmitting(true);
    try {
      await onPinAlias(canon, list);
      setCanonical("");
      setAliasesRaw("");
    } finally {
      setSubmitting(false);
    }
  }

  return (
    <div className="pane-fade">
      <form className="filter-strip" onSubmit={handleAdd}>
        <select
          className="ctrl-select"
          value={provider}
          onChange={(e) => onProviderChange(e.target.value)}
          style={{ width: 128 }}
        >
          <option value="">全部来源</option>
          <option value="manual">手动钉选 (manual)</option>
          <option value="touhoudb">TouhouDB</option>
          <option value="vocadb">VocaDB</option>
          <option value="utaitedb">UtaiteDB</option>
          <option value="bangumi">Bangumi</option>
        </select>

        <input
          className="ctrl-input"
          style={{ width: 200 }}
          placeholder="归一标准主名 (如 Alstroemeria Records)"
          value={canonical}
          onChange={(e) => setCanonical(e.target.value)}
        />
        <input
          className="ctrl-input"
          style={{ width: 280 }}
          placeholder="异体字 / 假名别名，逗号分隔"
          value={aliasesRaw}
          onChange={(e) => setAliasesRaw(e.target.value)}
        />
        <button type="submit" className="btn primary" disabled={submitting}>
          钉选别名
        </button>

        <div className="filter-right">
          <span className="muted">共 {page.total.toLocaleString()} 条</span>
        </div>
      </form>

      <div className="table-wrap">
        <table className="compact-table">
          <thead>
            <tr>
              <th style={{ width: "30%" }}>社团归一标准名</th>
              <th>异体字 / 罗马音 / 假名别名</th>
              <th style={{ width: "24%" }}>归一化键 (Key)</th>
              <th style={{ width: 78 }}>来源</th>
            </tr>
          </thead>
          <tbody>
            {page.items.length === 0 ? (
              <tr>
                <td
                  colSpan={4}
                  className="muted"
                  style={{ textAlign: "center", padding: "22px 0" }}
                >
                  当前筛选无社团别名记录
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
                    <span className="item-title">{item.canonical_name}</span>
                  </td>
                  <td title={item.alias_raw}>{item.alias_raw}</td>
                  <td className="mono muted">{item.alias_norm}</td>
                  <td>
                    <span
                      className={`tag ${item.source_provider === "manual" ? "tag-ok" : "tag-info"}`}
                    >
                      {item.source_provider}
                    </span>
                  </td>
                </tr>
              ))
            )}
          </tbody>
        </table>
      </div>

      <div className="pagination">
        <button
          type="button"
          className="btn"
          disabled={page.offset <= 0}
          onClick={() => onPageChange(Math.max(0, page.offset - page.limit))}
        >
          上一页
        </button>
        <span className="muted">
          第 {currentPage} / {totalPages.toLocaleString()} 页
        </span>
        <button
          type="button"
          className="btn"
          disabled={page.offset + page.limit >= page.total}
          onClick={() => onPageChange(page.offset + page.limit)}
        >
          下一页
        </button>
      </div>
    </div>
  );
}
