/**
 * Hiding rustdoc's scaffolding from a rendered example.
 *
 * A doc example compiles as a whole program; the lines that make it build but
 * are not the point are marked with a leading `#` and never shown. These pin
 * that rule so the imports and the `?`-satisfying tail stop leaking into the
 * panel.
 */

import { describe, expect, it } from "vitest";

import { stripHiddenLines } from "./highlightRustExample";

describe("stripHiddenLines", () => {
  it("drops the `use` imports rustdoc hides", () => {
    const example = [
      "# use fava_simple_groups::{SimpleGroup, create_group};",
      "# use nostr::key::Keys;",
      'let group = SimpleGroup::new("cats", vec![relay])?;',
    ].join("\n");
    expect(stripHiddenLines(example)).toBe('let group = SimpleGroup::new("cats", vec![relay])?;');
  });

  it("drops a trailing error-type annotation line", () => {
    const example = ["let keys = Keys::generate();", "# Ok::<(), Box<dyn std::error::Error>>(())"].join(
      "\n",
    );
    expect(stripHiddenLines(example)).toBe("let keys = Keys::generate();");
  });

  it("keeps a lone `#` only when it is not a hidden line", () => {
    // `#` and `# ...` are hidden; a `#` inside code (not at line start after
    // trimming) is untouched because it is not the start of the line.
    expect(stripHiddenLines("#")).toBe("");
    expect(stripHiddenLines("let x = 1; // # not hidden")).toBe("let x = 1; // # not hidden");
  });

  it("unescapes `##` to a literal leading `#`", () => {
    expect(stripHiddenLines("## [macro_use]")).toBe("# [macro_use]");
    expect(stripHiddenLines("    ## indented")).toBe("    # indented");
  });

  it("honors indentation before a hidden `#`", () => {
    const example = ["    # use std::io;", "    let x = 1;"].join("\n");
    expect(stripHiddenLines(example)).toBe("    let x = 1;");
  });

  it("leaves an example with nothing hidden untouched", () => {
    const example = 'let group = SimpleGroup::new("cats", vec![relay])?;\nlet keys = Keys::generate();';
    expect(stripHiddenLines(example)).toBe(example);
  });
});
