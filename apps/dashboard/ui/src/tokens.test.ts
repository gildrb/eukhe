import { readFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "vite-plus/test";
import { literalIn } from "../lint/tokens.ts";
import { darkPalette, lightPalette } from "./tokens.stylex.ts";

const UI = join(import.meta.dirname, "..");

test("the browser's theme color is the palette's bg", () => {
  const html = readFileSync(join(UI, "index.html"), "utf8");
  const manifest: unknown = JSON.parse(
    readFileSync(join(UI, "public/manifest.webmanifest"), "utf8"),
  );
  if (
    typeof manifest !== "object" ||
    manifest === null ||
    !("background_color" in manifest) ||
    !("theme_color" in manifest)
  ) {
    throw new Error("Expected background_color and theme_color in the web manifest");
  }
  const script = readFileSync(join(UI, "public/theme.js"), "utf8");
  expect({
    html: /<meta name="theme-color" content="([^"]*)"/.exec(html)?.[1],
    manifest: [manifest.background_color, manifest.theme_color],
    script: /dark \? '([^']*)' : '([^']*)'/.exec(script)?.slice(1),
  }).toEqual({
    html: darkPalette.bg,
    manifest: [darkPalette.bg, darkPalette.bg],
    script: [darkPalette.bg, lightPalette.bg],
  });
});

test("global.css holds no presentation literal", () => {
  const found: string[] = [];
  let fontFace = false;
  readFileSync(join(UI, "src/global.css"), "utf8")
    .replace(/\/\*[\s\S]*?\*\//g, (comment) => comment.replace(/[^\n]/g, ""))
    .split("\n")
    .forEach((line, at) => {
      if (line.startsWith("@font-face")) fontFace = true;
      const what = fontFace ? null : literalIn(line);
      if (what) found.push(`src/global.css:${at + 1}: ${what}`);
      if (fontFace && line.startsWith("}")) fontFace = false;
    });
  expect(found).toEqual([]);
});
