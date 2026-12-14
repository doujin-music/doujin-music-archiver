import { motion } from "motion/react";
import { useLayoutEffect, useState } from "react";
import type { ActiveTab } from "../types";
import { Icon } from "./Icon";
import { ActionButton, SelectionHighlight } from "./MotionControls";

const TABS = [
  { id: "archive", label: "抓轨归档", icon: "music" },
  { id: "catalog", label: "全量曲库", icon: "headphones" },
  { id: "aliases", label: "社团别名", icon: "users" },
  { id: "settings", label: "设置与断点", icon: "settings" },
] as const;

/** Persist a display preference locally in this browser. */
export function useDisplayFlag(name: string) {
  const key = "dma." + name;
  const [enabled, setEnabled] = useState(() => {
    try {
      return localStorage.getItem(key) === "true";
    } catch (error) {
      console.warn("无法读取界面偏好", error);
      return false;
    }
  });

  function update(next: boolean) {
    setEnabled(next);
    try {
      localStorage.setItem(key, String(next));
    } catch (error) {
      console.warn("当前界面偏好仅在本次会话中生效", error);
    }
  }

  return [enabled, update] as const;
}

/** Sidebar supports independent icon-only and fully hidden states. */
export function Sidebar({
  activeTab,
  hidden,
  onNavigate,
}: {
  activeTab: ActiveTab;
  hidden: boolean;
  onNavigate: (next: ActiveTab) => void;
}) {
  const [collapsed, setCollapsed] = useDisplayFlag("sidebar-collapsed");
  const collapseLabel = collapsed ? "展开导航文字" : "折叠为图标栏";
  return (
    <aside
      id="library-sidebar"
      className={collapsed ? "sidebar collapsed" : "sidebar"}
      inert={hidden}
      aria-hidden={hidden}
    >
      <div className="sidebar-brand">
        <button
          type="button"
          className="brand"
          title="doujin-music-archiver"
          aria-label="同人音軌首页"
          onClick={() => onNavigate("archive")}
        >
          <span className="brand-mark">
            <Icon name="headphones" />
          </span>
          <span className="brand-name">同人音軌</span>
        </button>
        <ActionButton
          type="button"
          className="icon-button sidebar-toggle"
          onClick={() => setCollapsed(!collapsed)}
          aria-expanded={!collapsed}
          aria-label={collapseLabel}
          title={collapseLabel}
        >
          <Icon name="panel" />
        </ActionButton>
      </div>
      <nav aria-label="主导航">
        {TABS.map(({ id, label, icon }) => (
          <ActionButton
            type="button"
            key={id}
            className="nav-item"
            title={label}
            aria-label={label}
            aria-current={activeTab === id ? "page" : undefined}
            onClick={() => onNavigate(id)}
          >
            {activeTab === id && <SelectionHighlight group="sidebar" />}
            <Icon name={icon} />
            <span className="nav-label">{label}</span>
          </ActionButton>
        ))}
      </nav>
    </aside>
  );
}

/** Apply the selected theme to the workspace and native controls. */
export function ThemeToggle() {
  const [light, setLight] = useDisplayFlag("light");
  const label = light ? "切换到深色主题" : "切换到浅色主题";
  useLayoutEffect(() => {
    document.documentElement.dataset.theme = light ? "light" : "dark";
  }, [light]);

  return (
    <ActionButton
      type="button"
      className="icon-button"
      aria-label={label}
      title={label}
      onClick={() => setLight(!light)}
    >
      <motion.span
        key={label}
        initial={{ rotate: light ? 40 : -40, opacity: 0 }}
        animate={{ rotate: 0, opacity: 1 }}
      >
        <Icon name={light ? "moon" : "sun"} />
      </motion.span>
    </ActionButton>
  );
}
