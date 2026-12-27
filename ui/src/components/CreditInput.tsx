import { useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { KeyboardEvent, ReactElement } from "react";
import { textLanguage } from "../language";
import { suggestCredits } from "../search";
import { Icon } from "./Icon";

interface Props {
  label: "社团" | "歌手" | "作者";
  value: string;
  choices: readonly string[];
  loading?: boolean;
  onChange: (value: string) => void;
}

/** A free-text filter with selectable names from the current results. */
export function CreditInput({
  label,
  value,
  choices,
  loading,
  onChange,
}: Props): ReactElement {
  const id = useId();
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLUListElement>(null);
  // Keep the initial choices visible while the catalog fetches a new page.
  const [initial, setInitial] = useState<readonly string[] | null>(null);
  const [active, setActive] = useState<string | null>(null);
  const open = initial !== null;
  const options = useMemo(() => {
    if (!initial) return [];
    const names = initial === choices ? choices : [...choices, ...initial];
    return suggestCredits(value, names);
  }, [value, initial, choices]);
  const index = active === null ? -1 : options.indexOf(active);

  useLayoutEffect(() => {
    if (index < 0) {
      list.current?.scrollTo(0, 0);
      return;
    }
    list.current?.children[index]?.scrollIntoView({ block: "nearest" });
  }, [index, options]);

  function expand(): void {
    setInitial((current) => current ?? choices);
  }

  function close(): void {
    setInitial(null);
    setActive(null);
  }

  function select(name: string): void {
    onChange(name);
    close();
    input.current?.blur();
  }

  function navigate(event: KeyboardEvent<HTMLInputElement>): void {
    if (event.nativeEvent.isComposing) return;
    const { key } = event;
    if (key === "ArrowDown" || key === "ArrowUp") {
      event.preventDefault();
      expand();
      const names = open ? options : suggestCredits(value, choices);
      if (!names.length) return;
      const next =
        key === "ArrowDown"
          ? (index + 1) % names.length
          : (index < 1 ? names.length : index) - 1;
      setActive(names[next]);
    } else if (key === "Escape" && open) {
      event.preventDefault();
      event.stopPropagation();
      close();
    } else if (key === "Enter") {
      if (index < 0) {
        close();
        return;
      }
      event.preventDefault();
      event.stopPropagation();
      select(options[index]);
    }
  }

  return (
    <div className="credit-filter">
      <label>
        {label}
        <input
          ref={input}
          role="combobox"
          aria-label={label + "筛选"}
          aria-autocomplete="list"
          aria-expanded={open}
          aria-controls={open ? id : undefined}
          aria-activedescendant={open && index >= 0 ? id + index : undefined}
          autoComplete="off"
          placeholder={label === "作者" ? "歌手、厂牌" : "全部"}
          title={
            label === "作者"
              ? "搜索歌手、作曲、编曲、作词、厂牌等署名"
              : undefined
          }
          lang={textLanguage(value)}
          value={value}
          onFocus={expand}
          onClick={expand}
          onBlur={close}
          onKeyDown={navigate}
          onChange={(event) => {
            expand();
            setActive(null);
            onChange(event.target.value);
          }}
        />
        {!value && <Icon name="right" />}
      </label>
      {value && (
        <button
          type="button"
          className="icon-button"
          aria-label={"清除" + label + "筛选"}
          title={"清除" + label + "筛选"}
          onClick={() => {
            onChange("");
            input.current?.focus();
          }}
        >
          <Icon name="close" />
        </button>
      )}
      {open && (
        <div className="credit-menu">
          <ul ref={list} role="listbox" id={id} aria-label={label + "候选"}>
            {options.map((name, position) => (
              <li
                role="option"
                id={id + position}
                key={name}
                aria-selected={index === position}
                title={name}
                onMouseDown={(event) => event.preventDefault()}
                onClick={() => select(name)}
              >
                <Icon name={label === "社团" ? "users" : "music"} />
                <span lang={textLanguage(name)}>{name}</span>
              </li>
            ))}
          </ul>
          {!options.length && (
            <p role="status">
              {loading ? "正在查找…" : "暂无候选，可直接输入" + label + "名"}
            </p>
          )}
        </div>
      )}
    </div>
  );
}
