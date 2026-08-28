import { fileURLToPath, URL } from "node:url";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

/**
 * The hosted signing page's build. A second entry point, not a second route.
 *
 * `src/sign/main.tsx` records why the page is separate; this file is what keeps
 * the separation real:
 *
 * - **`root` is `sign/`**, whose only file is `index.html`, so the built page is
 *   `dist-sign/index.html` and a static host serves it at `/` with no rewrite
 *   rule. Its two asset references reach up into `../src`, which is the only
 *   thing the two builds share: components, and the theme.
 * - **`outDir` is `dist-sign/`**, never `dist/`. `dist/` is embedded into the
 *   `symbol-gate` binary and hashed by the Rust build; a page deployed to a
 *   static host has no business inflating a binary that never serves it.
 * - **No dev proxy and no `/api/v1`.** There is no local server on this side.
 *   The one origin this page talks to is `https://api.github.com`, which its
 *   own Content Security Policy names and the review app's does not.
 *
 * Reproducibility is inherited from the same rules the main build follows:
 * content-derived asset names, no source maps, nothing that reads the clock.
 */
export default defineConfig({
  root: fileURLToPath(new URL("./sign", import.meta.url)),
  plugins: [react()],
  resolve: {
    alias: {
      "@": fileURLToPath(new URL("./src", import.meta.url)),
    },
  },
  base: "/",
  build: {
    outDir: fileURLToPath(new URL("./dist-sign", import.meta.url)),
    emptyOutDir: true,
    sourcemap: false,
    target: "es2022",
    assetsDir: "assets",
    assetsInlineLimit: 4096,
    cssCodeSplit: true,
    modulePreload: { polyfill: false },
    reportCompressedSize: false,
    rollupOptions: {
      output: {
        entryFileNames: "assets/[name]-[hash].js",
        chunkFileNames: "assets/[name]-[hash].js",
        assetFileNames: "assets/[name]-[hash][extname]",
      },
    },
  },
  css: {
    devSourcemap: false,
  },
  server: {
    // A different port from the review app's dev server, so both can run.
    host: "127.0.0.1",
    port: 5175,
    strictPort: true,
  },
});
