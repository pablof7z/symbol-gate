import { fileURLToPath, URL } from "node:url";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

/**
 * The production bundle is embedded into the `symbol-gate` Rust binary and the
 * Rust build hashes it, so the build must be byte-reproducible: content-derived
 * asset names only, no source maps, no timestamps, no build-time randomness.
 */
export default defineConfig({
  plugins: [react()],
  resolve: {
    alias: {
      "@": fileURLToPath(new URL("./src", import.meta.url)),
    },
  },
  // Served from the local process root; never from a CDN.
  base: "/",
  build: {
    outDir: "dist",
    emptyOutDir: true,
    sourcemap: false,
    target: "es2022",
    // Content hashes are the only variable part of an asset name.
    assetsDir: "assets",
    // Inlining small assets as `data:` URIs is allowed by the CSP (`img-src data:`).
    assetsInlineLimit: 4096,
    cssCodeSplit: true,
    // Skip the modulepreload polyfill: the review app only ever runs in the
    // local user's current browser, and less injected runtime code is better.
    modulePreload: { polyfill: false },
    // Gzip sizing shells out to a compressor and only produces log noise.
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
    // Dev server only; production is served by the Rust process.
    host: "127.0.0.1",
    port: 5173,
    strictPort: true,
    // Local preview convenience only, never part of the production bundle:
    // forwards API calls to `dev-mock-server.mjs` (`npm run dev:mock`) so
    // `npm run dev` has something to talk to without building the Rust server.
    proxy: {
      "/api/v1": "http://127.0.0.1:5174",
    },
  },
});
