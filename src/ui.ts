/** Shared class strings for the design tokens (docs/design/DESIGN.md). */

/** Printed field caption: condensed caps. */
export const CAPTION = "text-caption font-stretch-condensed font-semibold uppercase tracking-caption text-bone-500";

const BUTTON_BASE =
  "inline-flex items-center gap-1.5 h-7 px-2.5 rounded-sm border text-body font-medium whitespace-nowrap cursor-pointer " +
  "disabled:cursor-not-allowed disabled:text-bone-700 disabled:border-rule-strong";

export const BUTTON = {
  default: `${BUTTON_BASE} border-bone-700 text-bone-100 hover:enabled:border-bone-300 hover:enabled:bg-oxide-850`,
  primary: `${BUTTON_BASE} bg-bone-100 border-bone-100 text-oxide-950 hover:enabled:bg-bone-300 hover:enabled:border-bone-300 disabled:bg-transparent`,
  ghost: `${BUTTON_BASE} border-transparent text-bone-300 hover:enabled:bg-oxide-850 hover:enabled:text-bone-100 disabled:border-transparent`,
  danger: `${BUTTON_BASE} border-leader-red/60 text-leader-red hover:enabled:bg-oxide-850`,
} as const;

/** Large buttons (Setup actions). */
export const LARGE = "h-9 px-4";

/** Text input / select field. */
export const FIELD =
  "flex items-center gap-2 h-8 px-2.5 bg-oxide-850 border border-bone-700 rounded-sm min-w-0 text-body focus-within:border-bone-300 focus-within:ring-1 focus-within:ring-bone-300";
