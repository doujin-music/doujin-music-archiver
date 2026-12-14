import { motion, useReducedMotion } from "motion/react";
import type { HTMLMotionProps } from "motion/react";
import type { ReactElement } from "react";

const BUTTON_SPRING = {
  type: "spring",
  stiffness: 530,
  damping: 29,
  mass: 0.65,
} as const;

/** Keep native focus, click and form semantics for animated controls. */
export function ActionButton({
  disabled,
  whileHover = { y: -1 },
  whileTap = { y: 0, scale: 0.94 },
  ...props
}: HTMLMotionProps<"button">): ReactElement {
  const reduceMotion = useReducedMotion();
  const interactive = !disabled && !reduceMotion;
  return (
    <motion.button
      {...props}
      disabled={disabled}
      whileHover={interactive ? whileHover : undefined}
      whileTap={interactive ? whileTap : undefined}
      transition={BUTTON_SPRING}
    />
  );
}

/** Move the highlight between options while focus stays on the buttons. */
export function SelectionHighlight({
  group,
}: {
  group: "sidebar" | "view-mode";
}): ReactElement {
  return (
    <motion.span
      aria-hidden="true"
      className="selection-highlight"
      layoutId={group}
    />
  );
}
