import { useId } from "react";
import type { ReactElement, ReactNode } from "react";
import type { CreditFilters, ViewMode } from "../types";
import { Icon } from "./Icon";
import { ActionButton, SelectionHighlight } from "./MotionControls";
import { useMobileLayout } from "./Navigation";
import "./library.css";

export interface ViewOptions {
  viewMode: ViewMode;
  onViewModeChange: (mode: ViewMode) => void;
}

/** Shared credit fields in the plan and local catalog. */
export interface CreditFilterProps {
  credits: CreditFilters;
  onCreditsChange: (credits: CreditFilters) => void;
}

const CREDIT_FIELDS = [
  { field: "circle", label: "社团", mobileLabel: "社团" },
  { field: "artist", label: "歌手", mobileLabel: "作者" },
] as const;

const VIEW_MODES = [
  { mode: "grid", label: "封面网格", icon: "grid" },
  { mode: "table", label: "紧凑表格", icon: "list" },
] as const;

/** Switch between the cover grid and the compact table. */
export function ViewToggle({ viewMode, onViewModeChange }: ViewOptions) {
  return (
    <div className="view-toggle" role="group" aria-label="显示方式">
      {VIEW_MODES.map(({ mode, label, icon }) => (
        <ActionButton
          type="button"
          className="icon-button"
          key={mode}
          title={label}
          aria-label={label}
          aria-pressed={viewMode === mode}
          onClick={() => onViewModeChange(mode)}
        >
          {viewMode === mode && <SelectionHighlight group="view-mode" />}
          <Icon name={icon} />
        </ActionButton>
      ))}
    </div>
  );
}

/** Show the result count and optional grid and table controls. */
export function PageHeading({
  title,
  count,
  mobileCount,
  view,
  children,
}: {
  title: string;
  count: string;
  /** Compact count shown instead of `count` in the phone layout. */
  mobileCount?: string;
  view?: ViewOptions;
  /** Extra controls placed before the view toggle (phone count row). */
  children?: ReactNode;
}) {
  return (
    <div className="page-heading">
      <div>
        <h1>{title}</h1>
        <span
          className={
            mobileCount ? "page-count count-desktop" : "page-count"
          }
          aria-live="polite"
        >
          {count}
        </span>
        {mobileCount !== undefined && (
          <span className="page-count count-mobile" aria-live="polite">
            {mobileCount}
          </span>
        )}
      </div>
      {(children || view) && (
        <div className="page-heading-actions">
          {children}
          {view && <ViewToggle {...view} />}
        </div>
      )}
    </div>
  );
}

/** Distinguishes an empty library from a search with no matches. */
export function EmptyState({
  title,
  hint,
  children,
}: {
  title: string;
  hint: string;
  children?: ReactNode;
}) {
  return (
    <div className="empty-state">
      <Icon name={children ? "headphones" : "search"} />
      <h2>{title}</h2>
      <p>{hint}</p>
      {children}
    </div>
  );
}

/** Show album metadata in the plan or the local catalog. */
export function AlbumCard({
  cover,
  title,
  creator,
  number,
  badge,
  coverBadge,
  date,
  tags,
  children,
  selected,
  onOpen,
}: {
  cover?: string | null;
  title: string;
  creator?: string | null;
  number?: string | null;
  badge: ReactNode;
  /** Small overlay at the cover's bottom-right (phone layout). */
  coverBadge?: ReactNode;
  /** Release date line shown under the creator in the phone layout. */
  date?: string | null;
  tags: readonly (string | null | undefined)[];
  children?: ReactNode;
  selected: boolean;
  onOpen: () => void;
}) {
  const descriptionId = useId();
  return (
    <ActionButton
      type="button"
      className={selected ? "work-card selected" : "work-card"}
      aria-label={"查看 " + title}
      aria-describedby={children ? descriptionId : undefined}
      whileHover={{ y: -3 }}
      whileTap={{ y: 0, scale: 0.985 }}
      onClick={onOpen}
    >
      <span className="work-cover">
        <Icon name="headphones" />
        {cover && (
          <img
            key={cover}
            src={cover}
            loading="lazy"
            decoding="async"
            referrerPolicy="no-referrer"
            alt=""
            onError={(event) => {
              event.currentTarget.hidden = true;
            }}
          />
        )}
        <span className="cover-open">
          <Icon name="right" />
        </span>
        {coverBadge && <span className="cover-badge">{coverBadge}</span>}
      </span>
      <span className="work-card-body">
        <span className="work-card-kicker">
          {number && <span className="mono">{number}</span>}
          {badge}
        </span>
        <span className="work-card-title" title={title}>
          {title}
        </span>
        {creator && (
          <span className="work-card-meta" title={creator}>
            {creator}
          </span>
        )}
        {date && <span className="work-card-date">{date}</span>}
        {children && <span id={descriptionId}>{children}</span>}
        <span className="work-card-tags">
          {tags.map(
            (tag) =>
              tag && (
                <span className="tag-pill" key={tag}>
                  {tag}
                </span>
              ),
          )}
        </span>
      </span>
    </ActionButton>
  );
}

/** Edit or clear one credit without resetting the other filters. */
export function CreditInputs({
  credits,
  onCreditsChange,
}: CreditFilterProps): ReactElement {
  const mobile = useMobileLayout();
  function update(field: keyof CreditFilters, value: string): void {
    onCreditsChange({ ...credits, [field]: value });
  }

  return (
    <div className="credit-inputs">
      {CREDIT_FIELDS.map(({ field, label, mobileLabel }) => (
        <div
          className={credits[field] ? "credit-filter active" : "credit-filter"}
          key={field}
        >
          <label>
            {mobile ? mobileLabel : label}
            <input
              aria-label={label + "筛选"}
              placeholder="全部"
              value={credits[field]}
              onChange={(event) => update(field, event.target.value)}
            />
          </label>
          {credits[field] && (
            <ActionButton
              type="button"
              className="icon-button"
              initial={{ opacity: 0 }}
              animate={{ opacity: 1 }}
              aria-label={"清除" + label + "筛选"}
              title={"清除" + label + "筛选"}
              onClick={() => update(field, "")}
            >
              <Icon name="close" />
            </ActionButton>
          )}
        </div>
      ))}
    </div>
  );
}

/** Filter the catalog or aliases using their short source names. */
export function SourceFilter({
  value,
  onChange,
  includeManual = false,
}: {
  value: string;
  onChange: (provider: string) => void;
  includeManual?: boolean;
}) {
  const mobile = useMobileLayout();
  return (
    <select
      aria-label="数据源"
      className={value ? "source-filter active" : "source-filter"}
      value={value}
      onChange={(e) => onChange(e.target.value)}
    >
      <option value="">{mobile ? "来源" : "全部数据源"}</option>
      {includeManual && <option value="manual">手动钉选</option>}
      <option value="touhoudb">TouhouDB</option>
      <option value="vocadb">VocaDB</option>
      <option value="utaitedb">UtaiteDB</option>
      <option value="bangumi">Bangumi</option>
    </select>
  );
}

/** Convert the page number to the server's zero-based offset. */
export function Pagination({
  page,
  onPageChange,
}: {
  page: { offset: number; limit: number; total: number };
  onPageChange: (offset: number) => void;
}) {
  const current = Math.floor(page.offset / page.limit) + 1;
  const pages = Math.ceil(page.total / page.limit);
  if (current === 1 && pages <= 1) return null;

  return (
    <nav className="pagination" aria-label="页码">
      <ActionButton
        type="button"
        disabled={current <= 1}
        onClick={() => onPageChange(Math.max(0, page.offset - page.limit))}
      >
        <Icon name="left" /> 上一页
      </ActionButton>
      <span className="pagination-status" aria-live="polite">
        {current.toLocaleString()} / {Math.max(1, pages).toLocaleString()}
      </span>
      <form
        onSubmit={(event) => {
          event.preventDefault();
          const target = Number(new FormData(event.currentTarget).get("page"));
          onPageChange((target - 1) * page.limit);
        }}
      >
        <label>
          第
          <input
            key={current}
            name="page"
            type="number"
            inputMode="numeric"
            aria-label="跳转页码"
            required
            min={1}
            max={Math.max(1, pages)}
            defaultValue={current}
          />
          / {Math.max(1, pages).toLocaleString()} 页
        </label>
        <ActionButton type="submit">跳转</ActionButton>
      </form>
      <ActionButton
        type="button"
        disabled={current >= pages}
        onClick={() => onPageChange(page.offset + page.limit)}
      >
        下一页 <Icon name="right" />
      </ActionButton>
    </nav>
  );
}
