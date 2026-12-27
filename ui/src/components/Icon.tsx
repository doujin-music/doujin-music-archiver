const icons = {
  headphones: (
    <path d="M3 16v-4a9 9 0 1 1 18 0v4M3 15a2 2 0 0 1 2-2h2v7H5a2 2 0 0 1-2-2zm18 0a2 2 0 0 0-2-2h-2v7h2a2 2 0 0 0 2-2z" />
  ),
  archive: <path d="M4 8v12h16V8M2 4h20v4H2zm8 8h4" />,
  music: (
    <path d="M3 5h12M3 10h10M3 15h6m8 2V8l4-1m-4 10a3 2.5 0 1 1-6 0 3 2.5 0 0 1 6 0Z" />
  ),
  users: (
    <>
      <circle cx="9" cy="8" r="3" />
      <path d="M3 20v-2a5 5 0 0 1 5-5h2a5 5 0 0 1 5 5v2M16 5a3 3 0 0 1 0 6m2 3q3 1 3 5" />
    </>
  ),
  settings: (
    <>
      <circle cx="12" cy="12" r="3" />
      <path d="m10 2-.7 2.8-2.1 1.3-2.8-.7-2 3.5 2 2v2.2l-2 2 2 3.5 2.8-.7 2.1 1.3L10 22h4l.7-2.8 2.1-1.3 2.8.7 2-3.5-2-2v-2.2l2-2-2-3.5-2.8.7-2.1-1.3L14 2z" />
    </>
  ),
  panel: (
    <>
      <rect x="2.5" y="4" width="19" height="16" rx="2" />
      <path d="M9 4v16m7-11-3 3 3 3" />
    </>
  ),
  menu: <path d="M4 6h16M4 12h16M4 18h16" />,
  search: (
    <>
      <circle cx="10.5" cy="10.5" r="6.8" />
      <path d="m16 16 4.5 4.5" />
    </>
  ),
  close: <path d="M6 6l12 12M6 18 18 6" />,
  sun: (
    <>
      <circle cx="12" cy="12" r="4" />
      <path d="M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5" />
    </>
  ),
  moon: <path d="M20.8 14A9 9 0 0 1 10 3.2 9 9 0 1 0 20.8 14Z" />,
  grid: <path d="M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z" />,
  list: <path d="M8 6h12M8 12h12M8 18h12M4 6h.2M4 12h.2M4 18h.2" />,
  timeline: (
    <>
      <path d="M2 12h3m4 0h6m4 0h3M7 10V5m10 9v5" />
      <circle cx="7" cy="12" r="2" />
      <circle cx="17" cy="12" r="2" />
    </>
  ),
  refresh: (
    <path d="M21 5v6h-6M3 19v-6h6m12-2A9 9 0 0 0 4 8m-1 5a9 9 0 0 0 17 3" />
  ),
  timer: (
    <>
      <circle cx="12" cy="13" r="8" />
      <path d="M10 2h4m4 5 2-2m-8 4v4l3 2" />
    </>
  ),
  sync: (
    <path d="M5 16a4 4 0 0 1 .7-7.9A6.5 6.5 0 0 1 18.3 9a3.6 3.6 0 0 1 .7 7M12 12v9m-4-4 4 4 4-4" />
  ),
  external: <path d="M14 4h6v6m0-6L10 14m0-9H4v15h15v-6" />,
  left: <path d="m15 6-6 6 6 6" />,
  right: <path d="m9 6 6 6-6 6" />,
};

type IconName = keyof typeof icons;

/** Decorative glyph. The control supplies its accessible label. */
export function Icon({ name }: { name: IconName }) {
  return (
    <svg
      className="icon"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.7"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      {icons[name]}
    </svg>
  );
}
