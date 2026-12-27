const OPEN_MS = 510;
const CLOSE_MS = 420;

/** Match the visible cover to its live launch position, even after resize. */
export function animateAlbum(
  dialog: HTMLDialogElement,
  origin: HTMLElement,
  phase: "open" | "close",
): Animation | undefined {
  const cover = dialog.querySelector<HTMLElement>(
    ".drawer:not([hidden]) .drawer-cover",
  );
  const source = origin.getBoundingClientRect();
  if (!cover || !source.width || !source.height) return;
  const panel = dialog.getBoundingClientRect();
  const art = cover.getBoundingClientRect();
  // With a scrolled track list the jacket can be entirely off screen.
  // Collapse the visible sheet in that case, without resetting its scroll.
  const visible = art.top >= panel.top && art.bottom <= panel.bottom;
  const target = visible ? art : panel;
  const sx = source.width / target.width;
  const sy = source.height / target.height;
  const x = source.left - panel.left - (target.left - panel.left) * sx;
  const y = source.top - panel.top - (target.top - panel.top) * sy;
  const inset = [
    target.top - panel.top,
    panel.right - target.right,
    panel.bottom - target.bottom,
    target.left - panel.left,
  ].join("px ");
  const collapsed = {
    transform: `translate(${x}px, ${y}px) scale(${sx}, ${sy})`,
    clipPath: `inset(${inset}px round 6px)`,
    opacity: visible ? 1 : 0,
  };
  const expanded = {
    transform: "translate(0px, 0px) scale(1, 1)",
    clipPath: "inset(0px 0px 0px 0px round 16px)",
    opacity: 1,
  };
  const opening = phase === "open";
  return dialog.animate(
    opening ? [collapsed, expanded] : [expanded, collapsed],
    {
      duration: opening ? OPEN_MS : CLOSE_MS,
      easing: opening
        ? "cubic-bezier(.2,.78,.15,1)"
        : "cubic-bezier(.5,0,.15,1)",
      fill: opening ? "none" : "forwards",
    },
  );
}
