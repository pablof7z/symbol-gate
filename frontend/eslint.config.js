import js from "@eslint/js";
import reactHooks from "eslint-plugin-react-hooks";
import reactRefresh from "eslint-plugin-react-refresh";
import globals from "globals";
import tseslint from "typescript-eslint";

export default tseslint.config(
  { ignores: ["dist", "node_modules", "coverage"] },
  {
    files: ["**/*.{ts,tsx}"],
    extends: [js.configs.recommended, ...tseslint.configs.recommended],
    languageOptions: {
      ecmaVersion: 2022,
      globals: globals.browser,
    },
    plugins: {
      "react-hooks": reactHooks,
      "react-refresh": reactRefresh,
    },
    rules: {
      ...reactHooks.configs["recommended-latest"].rules,
      "react-refresh/only-export-components": [
        "warn",
        { allowConstantExport: true },
      ],
      // Every request must go through the API client, which is the only place
      // that knows the session token, the revision headers and the same-origin
      // rule. `src/api/**` is exempt below.
      "no-restricted-globals": [
        "error",
        { name: "fetch", message: "Use the API client in src/api." },
      ],
      "@typescript-eslint/consistent-type-imports": [
        "error",
        { prefer: "type-imports", fixStyle: "separate-type-imports" },
      ],
      "@typescript-eslint/no-unused-vars": [
        "error",
        { argsIgnorePattern: "^_", varsIgnorePattern: "^_" },
      ],
    },
  },
  {
    // Build and test tooling runs in Node, not in the browser.
    files: ["*.config.{ts,js}", "vitest.setup.ts"],
    languageOptions: { globals: globals.node },
  },
  {
    // The shadcn primitives are checked in verbatim so that upstream diffs stay
    // readable; they use `any` in a few prop generics and export non-components
    // alongside components.
    files: ["src/components/ui/**/*.tsx", "src/hooks/use-toast.ts"],
    rules: {
      "react-refresh/only-export-components": "off",
      "@typescript-eslint/no-explicit-any": "off",
      "@typescript-eslint/no-empty-object-type": "off",
      // `tsc --noEmit` still runs with noUnusedLocals over these files.
      "@typescript-eslint/no-unused-vars": "off",
    },
  },
  {
    // The API client is the one module that is allowed to reach the network.
    files: ["src/api/**/*.ts"],
    rules: {
      "no-restricted-globals": "off",
    },
  },
  {
    // Type-only interface merging into vitest's `Assertion` must reproduce that
    // interface's shape exactly, empty body and unused parameter included.
    files: ["vitest.setup.ts"],
    rules: {
      "@typescript-eslint/no-empty-object-type": "off",
      "@typescript-eslint/no-unused-vars": "off",
    },
  },
);
