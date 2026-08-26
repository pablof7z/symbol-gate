import { defineConfig, mergeConfig } from "vitest/config";
import viteConfig from "./vite.config";

// Merging keeps the `@/*` alias and the React plugin identical between the
// application build and the test run; they can never drift apart.
export default mergeConfig(
  viteConfig,
  defineConfig({
    test: {
      environment: "jsdom",
      globals: true,
      setupFiles: ["./vitest.setup.ts"],
      css: false,
      restoreMocks: true,
      include: ["src/**/*.{test,spec}.{ts,tsx}"],
    },
  }),
);
