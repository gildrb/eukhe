import { fileURLToPath } from "node:url";
import stylexVite from "@stylexjs/unplugin/vite";
import { defineConfig } from "vite-plus";

const here = (path: string) => fileURLToPath(new URL(path, import.meta.url));

export default defineConfig({
  base: "./",
  publicDir: "public",
  fmt: {
    ignorePatterns: ["public/**", "public-src/**"],
    tabWidth: 2,
  },
  lint: {
    ignorePatterns: ["public/**", "public-src/**"],
    plugins: ["typescript", "unicorn", "oxc", "import"],
    jsPlugins: ["./lint/tokens.ts"],
    categories: { correctness: "error", suspicious: "error" },
    rules: {
      "typescript/no-explicit-any": "error",
      "typescript/no-non-null-assertion": "error",
      "no-var": "error",
      "prefer-const": "error",
      eqeqeq: "error",
      "typescript/no-floating-promises": "error",
      "typescript/no-misused-promises": "error",
      "import/no-unassigned-import": ["error", { allow: ["**/*.css"] }],
      "typescript/no-unsafe-type-assertion": "off",
    },
    overrides: [{ files: ["src/**"], rules: { "eukhe/token-literals": "error" } }],
    options: { typeAware: true, typeCheck: true },
  },
  plugins: [
    stylexVite({
      useCSSLayers: true,
      lightningcssOptions: { minify: true },
      devMode: "css-only",
    }),
  ],
  test: { environment: "happy-dom", include: ["src/**/*.test.{ts,tsx}", "scripts/**/*.test.ts"] },
  resolve: {
    alias: [
      { find: /^react$/, replacement: "preact/compat" },
      { find: /^react-dom$/, replacement: "preact/compat" },
      { find: /^react-dom\/test-utils$/, replacement: "preact/test-utils" },
      { find: /^react\/jsx-runtime$/, replacement: "preact/jsx-runtime" },
      { find: /^react-style-singleton$/, replacement: here("./src/lib/style-singleton.ts") },
    ],
  },
  server: {
    host: "127.0.0.1",
    port: 47610,
    strictPort: true,
    proxy: {
      "/api/ws": {
        target: `ws://${process.env.EUKHE_DASHBOARD ?? "127.0.0.1:47600"}`,
        ws: true,
        changeOrigin: true,
        rewriteWsOrigin: true,
      },
    },
  },
  build: {
    outDir: "../web",
    emptyOutDir: true,
    assetsDir: "assets",
    assetsInlineLimit: 0,
    sourcemap: false,
    modulePreload: { polyfill: false },
    reportCompressedSize: true,
    rollupOptions: {
      onwarn(warning, warn) {
        if (warning.code !== "MODULE_LEVEL_DIRECTIVE") warn(warning);
      },
    },
  },
});
