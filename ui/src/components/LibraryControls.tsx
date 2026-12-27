import { motion, useReducedMotion } from "motion/react";
import { useId, useRef } from "react";
import type { ReactElement, ReactNode } from "react";
import { PROVIDERS } from "../credits";
import { textLanguage } from "../language";
import type { CreditChoices } from "../search";
import type { CreditFilters, ViewMode } from "../types";
import { CreditInput } from "./CreditInput";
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
  { field: "circle", label: "社团" },
  { field: "artist", label: "歌手" },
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
          className={mobileCount ? "page-count count-desktop" : "page-count"}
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
  onOpenTimeline,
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
  onOpen: (origin?: HTMLElement) => void;
  onOpenTimeline?: () => void;
}): ReactElement {
  const descriptionId = useId();
  const artwork = useRef<HTMLSpanElement>(null);
  const reduceMotion = useReducedMotion();
  return (
    <motion.article
      className={selected ? "work-card selected" : "work-card"}
      whileHover={reduceMotion ? undefined : { y: -3 }}
    >
      <button
        type="button"
        className="work-open"
        aria-label={"查看 " + title}
        aria-describedby={children ? descriptionId : undefined}
        onClick={() => onOpen(artwork.current ?? undefined)}
      />
      <span className="work-cover" ref={artwork}>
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
        <span
          className="work-card-title"
          title={title}
          lang={textLanguage(title)}
        >
          {title}
        </span>
        {creator && onOpenTimeline && (
          <TimelineLink name={creator} onOpen={onOpenTimeline} />
        )}
        {creator && !onOpenTimeline && (
          <span
            className="work-card-meta"
            title={creator}
            lang={textLanguage(creator)}
          >
            {creator}
          </span>
        )}
        {date && <span className="work-card-date">{date}</span>}
        {children && <span id={descriptionId}>{children}</span>}
        <span className="work-card-tags">
          {tags.map(
            (tag) =>
              tag && (
                <span className="tag-pill" key={tag} lang={textLanguage(tag)}>
                  {tag}
                </span>
              ),
          )}
        </span>
      </span>
    </motion.article>
  );
}

/** Open the credited creator’s timeline independently of the album. */
export function TimelineLink({
  name,
  onOpen,
}: {
  name: string;
  onOpen: () => void;
}): ReactElement {
  return (
    <button
      type="button"
      className="timeline-link"
      aria-label={`查看 ${name} 的专辑时间线`}
      title={`${name} · 专辑时间线`}
      onClick={(event) => {
        event.stopPropagation();
        onOpen();
      }}
    >
      <Icon name="timeline" />
      <span lang={textLanguage(name)}>{name}</span>
    </button>
  );
}

/** Keep the two credit filters independent while selecting a suggestion. */
export function CreditInputs({
  credits,
  choices,
  artistLabel = "歌手",
  loading,
  onFocus,
  onCreditsChange,
}: CreditFilterProps & {
  choices: CreditChoices;
  artistLabel?: "作者" | "歌手";
  loading?: boolean;
  onFocus?: () => void;
}): ReactElement {
  return (
    <div className="credit-inputs" onFocus={onFocus}>
      {CREDIT_FIELDS.map(({ field, label }) => (
        <CreditInput
          key={field}
          label={field === "artist" ? artistLabel : label}
          value={credits[field]}
          choices={choices[field]}
          loading={loading}
          onChange={(value) => onCreditsChange({ ...credits, [field]: value })}
        />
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
      {Array.from(PROVIDERS, ([id, label]) => (
        <option key={id} value={id}>
          {label}
        </option>
      ))}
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
