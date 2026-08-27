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
      // Bounded, because the suite loads `fixtures/large-surface.json.gz` —
      // 40,343 nodes — and vitest otherwise forks one worker per core. On a
      // 14-core machine that is fourteen copies of the fixture resident at
      // once, which took the host to 4 GB and made it unusable while the
      // tests ran. Four workers keeps the wall-clock and leaves the machine
      // responsive.
      maxWorkers: 4,
      minWorkers: 1,
    },
  }),
);
