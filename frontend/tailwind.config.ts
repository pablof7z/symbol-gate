import type { Config } from "tailwindcss";
import animate from "tailwindcss-animate";

/**
 * Symbol Gate is a review tool, not a dashboard. The theme deliberately offers
 * no gradient, no decorative shadow and no card radius: the only visual
 * hierarchy is type scale, weight and a low-chroma neutral palette.
 *
 * Every colour lives in `src/styles/globals.css` as an HSL triplet so that the
 * light theme, the `prefers-color-scheme` dark theme and the explicit `.dark`
 * class all drive the same utilities.
 */
export default {
  darkMode: [
    "variant",
    [
      "@media (prefers-color-scheme: dark) { &:not(.light *):not(.light) }",
      "&:is(.dark *)",
      "&:is(.dark)",
    ],
  ],
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  theme: {
    extend: {
      colors: {
        border: "hsl(var(--border))",
        input: "hsl(var(--input))",
        ring: "hsl(var(--ring))",
        background: "hsl(var(--background))",
        foreground: "hsl(var(--foreground))",
        primary: {
          DEFAULT: "hsl(var(--primary))",
          foreground: "hsl(var(--primary-foreground))",
        },
        secondary: {
          DEFAULT: "hsl(var(--secondary))",
          foreground: "hsl(var(--secondary-foreground))",
        },
        destructive: {
          DEFAULT: "hsl(var(--destructive))",
          foreground: "hsl(var(--destructive-foreground))",
        },
        muted: {
          DEFAULT: "hsl(var(--muted))",
          foreground: "hsl(var(--muted-foreground))",
        },
        accent: {
          DEFAULT: "hsl(var(--accent))",
          foreground: "hsl(var(--accent-foreground))",
        },
        popover: {
          DEFAULT: "hsl(var(--popover))",
          foreground: "hsl(var(--popover-foreground))",
        },
        // Symbol-surface roles. `sg-name` and `sg-type` are the dominant
        // content; everything else must stay quieter than they are.
        sg: {
          name: "hsl(var(--sg-name))",
          type: "hsl(var(--sg-type))",
          secondary: "hsl(var(--sg-secondary))",
          muted: "hsl(var(--sg-muted))",
          added: "hsl(var(--sg-added))",
          removed: "hsl(var(--sg-removed))",
          changed: "hsl(var(--sg-changed))",
          approved: "hsl(var(--sg-approved))",
          feedback: "hsl(var(--sg-feedback))",
          // One hue per `ShapeForm` bucket (see `src/api/types.ts`), applied to
          // a row's name text (`shapeFormColorClass` in `src/tree/rowFormat.ts`).
          // Each key here has a matching `fontSize` entry below of the same
          // name, so `text-sg-form-*` bundles size and colour in one class —
          // the same trick `sg-name`/`sg-type`/`sg-secondary` already use.
          // `unclassified` deliberately has no entry: it falls back to
          // `text-sg-name`. Hues are chosen to stay clearly outside the four
          // change-type/decision-state hues above (~148/0/33/264).
          "form-container": "hsl(var(--sg-form-container))",
          "form-type-decl": "hsl(var(--sg-form-type-decl))",
          "form-contract-decl": "hsl(var(--sg-form-contract-decl))",
          "form-callable": "hsl(var(--sg-form-callable))",
          "form-data-member": "hsl(var(--sg-form-data-member))",
          "form-variant": "hsl(var(--sg-form-variant))",
          "form-parameter-decl": "hsl(var(--sg-form-parameter-decl))",
          "form-macro-decl": "hsl(var(--sg-form-macro-decl))",
        },
      },
      borderRadius: {
        lg: "var(--radius)",
        md: "calc(var(--radius) - 1px)",
        sm: "calc(var(--radius) - 2px)",
      },
      fontFamily: {
        // System stacks only. The bundle must never fetch or self-host a
        // webfont; see README "No remote assets".
        sans: [
          "ui-sans-serif",
          "system-ui",
          "-apple-system",
          "BlinkMacSystemFont",
          "Segoe UI",
          "Helvetica Neue",
          "Arial",
          "sans-serif",
        ],
        mono: [
          "ui-monospace",
          "SFMono-Regular",
          "SF Mono",
          "Menlo",
          "Consolas",
          "Liberation Mono",
          "monospace",
        ],
      },
      fontSize: {
        // The dense symbol vocabulary scale. Names and types are one step
        // larger and heavier than kinds, labels and summaries.
        //
        // Sized for reading a hierarchy of identifiers for an hour, not for
        // fitting the most rows on screen: the reviewer's job is to notice that
        // a name sounds wrong, and a name too small to read comfortably is one
        // they skim instead. Density comes from the ratios between these, not
        // from making all of them small.
        "sg-name": ["0.9375rem", { lineHeight: "1.375rem", fontWeight: "600" }],
        "sg-type": ["0.9375rem", { lineHeight: "1.375rem", fontWeight: "400" }],
        "sg-summary": ["0.875rem", { lineHeight: "1.375rem", fontWeight: "400" }],
        "sg-secondary": [
          "0.8125rem",
          { lineHeight: "1.25rem", fontWeight: "400", letterSpacing: "0.01em" },
        ],
        "sg-ui": ["0.9375rem", { lineHeight: "1.375rem", fontWeight: "500" }],
        // Same size/weight as `sg-name`; only the paired `colors.sg.form-*`
        // entry above differs per bucket. Duplicated per key, not shared
        // through `sg-name` itself, so `text-sg-form-*` is one self-contained
        // class rather than two classes whose colours would have to win a
        // cascade-order tie (see the note atop `SymbolRow.tsx`).
        "sg-form-container": ["0.9375rem", { lineHeight: "1.375rem", fontWeight: "600" }],
        "sg-form-type-decl": ["0.9375rem", { lineHeight: "1.375rem", fontWeight: "600" }],
        "sg-form-contract-decl": ["0.9375rem", { lineHeight: "1.375rem", fontWeight: "600" }],
        "sg-form-callable": ["0.9375rem", { lineHeight: "1.375rem", fontWeight: "600" }],
        "sg-form-data-member": ["0.9375rem", { lineHeight: "1.375rem", fontWeight: "600" }],
        "sg-form-variant": ["0.9375rem", { lineHeight: "1.375rem", fontWeight: "600" }],
        "sg-form-parameter-decl": ["0.9375rem", { lineHeight: "1.375rem", fontWeight: "600" }],
        "sg-form-macro-decl": ["0.9375rem", { lineHeight: "1.375rem", fontWeight: "600" }],
        // Extended documentation prose, rendered as Markdown. Sized up from
        // `sg-summary`: a paragraph read for its content wants a size closer
        // to running text than to the dense symbol vocabulary scale above.
        "sg-prose": ["1rem", { lineHeight: "1.6rem", fontWeight: "400" }],
      },
      spacing: {
        // One tree row and one level of hierarchy indentation.
        //
        // The row grows with the type scale: a row shorter than its line height
        // clips descenders, and indentation has to stay legible as a step at
        // twenty levels deep.
        "sg-row": "1.75rem",
        "sg-indent": "1rem",
        "sg-gutter": "1rem",
      },
      boxShadow: {
        // A hairline, not a drop shadow: layered surfaces are separated by a
        // border, never by a blur.
        popover: "0 0 0 1px hsl(var(--border))",
      },
      keyframes: {
        "collapsible-down": {
          from: { height: "0" },
          to: { height: "var(--radix-collapsible-content-height)" },
        },
        "collapsible-up": {
          from: { height: "var(--radix-collapsible-content-height)" },
          to: { height: "0" },
        },
      },
      animation: {
        "collapsible-down": "collapsible-down 120ms ease-out",
        "collapsible-up": "collapsible-up 120ms ease-out",
      },
    },
  },
  plugins: [animate],
} satisfies Config;
