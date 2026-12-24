import * as stylex from "@stylexjs/stylex";

export const media = stylex.defineConsts({
  phone: "@media (max-width: 767px)",
  compact: "@media (max-width: 1023px)",
  desktop: "@media (min-width: 1024px)",
  hover: "@media (hover: hover)",
  touch: "@media (pointer: coarse)",
  motion: "@media (prefers-reduced-motion: no-preference)",
  dark: "@media (prefers-color-scheme: dark)",
});

export const lightPalette = stylex.defineConsts({
  // block lightPalette: written by the compiled core from bend/tokens.bend (`make dashboard-tokens`)
  bg: "#ffffff",
  sidebar: "#f9f9f9",
  raised: "#ffffff",
  surface: "#f4f4f4",
  hover: "#ececec",
  primary: "#0d0d0d",
  secondary: "#5d5d5d",
  tertiary: "#737373",
  hairline: "rgb(0 0 0 / 0.1)",
  scrim: "rgb(0 0 0 / 0.2)",
  danger: "#c4271b",
  selection: "rgb(0 0 0 / 0.14)",
  scrollbar: "rgb(0 0 0 / 0.2)",
  shadowNear: "rgb(0 0 0 / 0.06)",
  shadowFar: "rgb(0 0 0 / 0.1)",
  shadowDrawer: "rgb(0 0 0 / 0.2)",
  shadowLatest: "rgb(0 0 0 / 0.12)",
  // end of block lightPalette
});

export const darkPalette = stylex.defineConsts({
  // block darkPalette: written by the compiled core from bend/tokens.bend (`make dashboard-tokens`)
  bg: "#212121",
  sidebar: "#181818",
  raised: "#2a2a2a",
  surface: "#303030",
  hover: "#3a3a3a",
  primary: "#ececec",
  secondary: "#b4b4b4",
  tertiary: "#9b9b9b",
  hairline: "rgb(255 255 255 / 0.1)",
  scrim: "rgb(0 0 0 / 0.5)",
  danger: "#ff8a80",
  selection: "rgb(255 255 255 / 0.22)",
  scrollbar: "rgb(255 255 255 / 0.2)",
  shadowNear: "rgb(0 0 0 / 0.3)",
  shadowFar: "rgb(0 0 0 / 0.4)",
  shadowDrawer: "rgb(0 0 0 / 0.2)",
  shadowLatest: "rgb(0 0 0 / 0.12)",
  // end of block darkPalette
});

const pair = (light: string, dark: string) => `light-dark(${light}, ${dark})`;

export const colors = stylex.defineVars({
  bg: pair(lightPalette.bg, darkPalette.bg),
  sidebar: pair(lightPalette.sidebar, darkPalette.sidebar),
  raised: pair(lightPalette.raised, darkPalette.raised),
  surface: pair(lightPalette.surface, darkPalette.surface),
  hover: pair(lightPalette.hover, darkPalette.hover),
  primary: pair(lightPalette.primary, darkPalette.primary),
  secondary: pair(lightPalette.secondary, darkPalette.secondary),
  tertiary: pair(lightPalette.tertiary, darkPalette.tertiary),
  hairline: pair(lightPalette.hairline, darkPalette.hairline),
  scrim: pair(lightPalette.scrim, darkPalette.scrim),
  danger: pair(lightPalette.danger, darkPalette.danger),
});

export const shadows = stylex.defineVars({
  raised: pair(
    `0 1px 2px ${lightPalette.shadowNear}, 0 8px 24px ${lightPalette.shadowFar}`,
    `0 1px 2px ${darkPalette.shadowNear}, 0 8px 24px ${darkPalette.shadowFar}`,
  ),
  drawer: pair(`0 0 24px ${lightPalette.shadowDrawer}`, `0 0 24px ${darkPalette.shadowDrawer}`),
  latest: pair(`0 2px 8px ${lightPalette.shadowLatest}`, `0 2px 8px ${darkPalette.shadowLatest}`),
});

export const space = stylex.defineConsts({
  // block space: written by the compiled core from bend/tokens.bend (`make dashboard-tokens`)
  x025: "1px",
  x05: "2px",
  x1: "4px",
  x15: "6px",
  x2: "8px",
  x25: "10px",
  x3: "12px",
  x4: "16px",
  x5: "20px",
  x6: "24px",
  x8: "32px",
  x12: "48px",
  // end of block space
});

export const radius = stylex.defineConsts({
  code: "4px",
  control: "8px",
  menu: "14px",
  bubble: "18px",
  composer: "22px",
});

export const stroke = stylex.defineConsts({
  hairline: "1px",
  bar: "2px",
  offset: "2px",
  checkMark: 2.5,
  sendArrow: 2.25,
});

export const fonts = stylex.defineConsts({
  sans: 'Inter, "Inter Fallback", -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif',
  mono: '"Ioskeley Mono", "SFMono-Regular", "SF Mono", Menlo, Consolas, monospace',
  interface: '"liga" 1, "calt" 1, "case" 1',
  prose: '"liga" 1, "calt" 1',
});

export const type = stylex.defineConsts({
  // block type: written by the compiled core from bend/tokens.bend (`make dashboard-tokens`)
  tiny: "13px",
  small: "14px",
  text: "16px",
  title: "19px",
  smallLine: "20px",
  blockLine: "22px",
  textLine: "24px",
  proseLine: "26px",
  // end of block type
  titleTracking: "-0.01em",
  inlineCode: "0.875em",
  underlineOffset: "0.2em",
});

export const weight = stylex.defineConsts({
  regular: 400,
  medium: 500,
  semibold: 600,
});

export const opacity = stylex.defineConsts({
  dim: 0.6,
  disabled: 0.5,
});

export const size = stylex.defineConsts({
  row: "36px",
  touch: "44px",
  topbar: "56px",
  sidebar: "260px",
  column: "768px",
  iconSmall: "16px",
  icon: "18px",
  checkbox: "20px",
  control: "28px",
  item: "32px",
  listRow: "52px",
  thumb: "56px",
  reasoningTrigger: "120px",
  modelTriggerPhone: "132px",
  select: "180px",
  modelTrigger: "200px",
  rail: "200px",
  menu: "220px",
  titleMenu: "240px",
  image: "240px",
  pane: "320px",
  menuHeight: "80dvh",
  titleMax: "min(560px, 100%)",
  drawer: "min(85vw, 320px)",
  dialog: "min(800px, 92vw)",
  dialogHeight: "min(600px, 86dvh)",
  alert: "min(420px, calc(100vw - 32px))",
});

export const layer = stylex.defineConsts({
  // block layer: written by the compiled core from bend/tokens.bend (`make dashboard-tokens`)
  topbar: 10,
  latest: 20,
  overlay: 40,
  popover: 50,
  tooltip: 60,
  skip: 70,
  // end of block layer
});

export const motion = stylex.defineConsts({
  spring:
    "linear(0, 0.078, 0.235, 0.401, 0.549, 0.669, 0.762, 0.831, 0.882, 0.918, 0.944, 0.962, 0.974, 0.982, 0.988, 0.992, 0.995, 0.996, 0.998, 0.998, 1)",
  springMs: 330,
  springEase: "cubic-bezier(0.2, 0.9, 0.3, 1)",
  emphasized: "cubic-bezier(0.2, 0, 0, 1)",
  appear: "120ms",
  fast: "150ms",
  rise: "180ms",
  fade: "200ms",
  sweep: "2s",
  tooltipDelay: 500,
  tooltipSkipDelay: 300,
});

export const page = stylex.defineVars({
  "--page-bg": pair(lightPalette.bg, darkPalette.bg),
  "--page-text": pair(lightPalette.primary, darkPalette.primary),
  "--page-selection": pair(lightPalette.selection, darkPalette.selection),
  "--page-scrollbar": pair(lightPalette.scrollbar, darkPalette.scrollbar),
  "--page-font": fonts.sans,
  "--page-features": fonts.interface,
  "--page-size": type.text,
  "--page-line": type.textLine,
});
