/**
 * What the reviewer signs.
 *
 * These tests are about one claim: the bytes handed to the extension are the
 * material that was on screen. So they build a statement out of a real session
 * fixture and check that every approved symbol is in it by name, by kind, by
 * declaration shape, and by description — and that nothing else is.
 */

import { describe, expect, it } from "vitest";

import type { SessionResponse, SessionView } from "./types";
import { approvalStatement, canonicalShape, MissingRowError, statementJson } from "./statement";

import readyToSign from "../../fixtures/ready-to-sign.json";
import rustBaseline from "../../fixtures/rust-baseline.json";

const READY = (readyToSign as SessionResponse as { session: SessionView }).session;
const BASELINE = (rustBaseline as SessionResponse as { session: SessionView }).session;

describe("approvalStatement", () => {
  it("covers exactly the symbols approved in this sitting", () => {
    const approvedKeys = READY.items
      .filter((item) => item.decision === "approved")
      .map((item) => item.symbol_key)
      .sort();
    expect(approvedKeys.length).toBeGreaterThan(0);

    const statement = approvalStatement(READY);
    expect(statement.approved.map((entry) => entry.key)).toEqual(approvedKeys);
  });

  it("carries the material, not a digest of it", () => {
    const statement = approvalStatement(READY);
    const rows = new Map(READY.nodes.map((node) => [node.key, node]));

    for (const entry of statement.approved) {
      const node = rows.get(entry.key);
      expect(node).toBeDefined();
      expect(entry.name).toBe(node?.name);
      expect(entry.kind).toBe(node?.kind);
      expect(entry.shape).toEqual(canonicalShape(node?.shape ?? { form: "unclassified", modifiers: [], bounds: [] }));
      // A description source did not supply is absent, never a present null:
      // the canonical form omits it, and a null would be different bytes.
      if (node?.summary === null) expect(entry.summary).toBeUndefined();
      else expect(entry.summary).toBe(node?.summary);
    }
  });

  it("sorts by canonical key, so the same approval set is the same bytes", () => {
    const keys = approvalStatement(READY).approved.map((entry) => entry.key);
    expect(keys).toEqual([...keys].sort());
    // And composing twice from one session is byte-identical.
    expect(statementJson(READY)).toBe(statementJson(READY));
  });

  it("binds the surface, the policy, and the repository the page is showing", () => {
    const statement = approvalStatement(READY);
    expect(statement.repository_id).toBe(READY.repository.id);
    expect(statement.surface_sha256).toBe(READY.surface_digest);
    expect(statement.policy_sha256).toBe(READY.policy.digest);
    expect(statement.approval_kind).toBe(READY.mode);
    expect(statement.sequence).toBe(READY.approval.next_sequence);
    expect(statement.previous_surface_sha256).toBe(READY.approval.previous_surface_digest);
  });

  it("omits the predecessor for a baseline rather than nulling it", () => {
    expect(BASELINE.mode).toBe("baseline");
    const statement = approvalStatement(BASELINE);
    expect(statement.approval_kind).toBe("baseline");
    expect(statement.sequence).toBe(1);
    expect("previous_surface_sha256" in statement).toBe(false);
    expect(statementJson(BASELINE)).not.toContain("previous_surface_sha256");
  });

  it("is legible: a person can read the symbols out of it", () => {
    const text = statementJson(READY);
    const first = approvalStatement(READY).approved[0];
    expect(first).toBeDefined();
    expect(text).toContain(`"key": "${first?.key ?? ""}"`);
    expect(text).toContain(`"name": "${first?.name ?? ""}"`);
    expect(text.split("\n").length).toBeGreaterThan(10);
  });

  it("stops rather than sign a statement with a hole in it", () => {
    const broken: SessionView = { ...READY, nodes: [] };
    expect(() => approvalStatement(broken)).toThrow(MissingRowError);
  });
});

describe("canonicalShape", () => {
  it("drops an empty list, because an empty list is not written", () => {
    expect(canonicalShape({ form: "callable", modifiers: [], bounds: [] })).toEqual({
      form: "callable",
    });
  });

  it("keeps every value the wire supplied", () => {
    expect(
      canonicalShape({
        form: "callable",
        declared_type: "u32",
        return_type: "Result<()>",
        payload: "(u8)",
        default_value: "0",
        modifiers: ["async"],
        bounds: ["Send"],
      }),
    ).toEqual({
      form: "callable",
      declared_type: "u32",
      return_type: "Result<()>",
      payload: "(u8)",
      default_value: "0",
      modifiers: ["async"],
      bounds: ["Send"],
    });
  });
});
