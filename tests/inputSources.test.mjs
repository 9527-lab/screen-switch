import assert from "node:assert/strict";
import test from "node:test";
import { inputDraft, inputValue, resolveScannedDisplay } from "../src/services/inputSources.ts";

test("accepts decimal and hex codes for the same monitor input", () => {
  for (const code of ["17", "017", "0x11", " 0X11 "]) assert.equal(inputValue(code), 17);
  assert.equal(inputValue("0"), 0);
  assert.equal(inputValue("0xffff"), 65535);
});

test("does not turn empty, unfinished, or invalid drafts into input values", () => {
  for (const code of ["", " ", "0x", "-1", "0x10000", "65536", "1e2", "1.5", "0b10"]) {
    assert.equal(inputValue(code), null, code);
  }
});

test("retains custom mode even when the code matches a preset", () => {
  assert.deepEqual(inputDraft(17, ""), { code: "17", label: "" });
  assert.deepEqual(inputDraft(17, "工作电脑"), { code: "17", label: "工作电脑" });
  assert.deepEqual(inputDraft(17), { code: "17", label: null });
  assert.deepEqual(inputDraft(null), { code: "", label: null });
});

test("auto-selects a single scanned display and respects existing mapping", () => {
  const only = { id: "mon-1", identity: "edid-1", name: "DELL U2723QE" };
  const second = { id: "mon-2", identity: "edid-2", name: "LG 27GP950" };

  assert.deepEqual(resolveScannedDisplay([only], "", false), {
    display: only,
    autoSelected: true,
    resetLocal: false,
    fillLocal: true,
  });
  assert.deepEqual(resolveScannedDisplay([only], "", true), {
    display: only,
    autoSelected: true,
    resetLocal: false,
    fillLocal: false,
  });
  assert.deepEqual(resolveScannedDisplay([only], "mon-1", false), {
    display: only,
    autoSelected: false,
    resetLocal: false,
    fillLocal: false,
  });
  assert.deepEqual(resolveScannedDisplay([only], "stale-id", true), {
    display: only,
    autoSelected: true,
    resetLocal: true,
    fillLocal: true,
  });
  assert.equal(resolveScannedDisplay([], "", false), null);
  assert.equal(resolveScannedDisplay([only, second], "", false), null);
});
