import { describe, expect, it } from "vitest";
import { cn } from "@/lib/utils";

// Smoke test for the harness itself: vitest resolves the `@/` alias, jsdom is
// present, and the shared class helper behaves. Component tests belong next to
// the components their owners write.
describe("cn", () => {
  it("joins conditional class names", () => {
    const enabled = false as boolean;
    expect(cn("a", enabled && "b", "c")).toBe("a c");
  });

  it("lets a later utility override an earlier one in the same group", () => {
    expect(cn("px-2", "px-4")).toBe("px-4");
  });

  it("runs in a DOM environment", () => {
    expect(typeof document).toBe("object");
  });
});
