import assert from "node:assert/strict";
import test from "node:test";
import { sameInputMapping } from "../src/services/pairing.ts";

const config = {
  displayId: "monitor",
  ddcProtocol: "auto",
  ddcAutoProtocol: "standard",
  localInput: 15,
};

test("the draft compares only the local display, resolved protocol, and input", () => {
  assert.equal(
    sameInputMapping(config, { ...config, localInputLabel: "Mac", ddcProtocol: "standard" }),
    true,
  );
  assert.equal(sameInputMapping(config, { ...config, ddcProtocol: "input-alt" }), false);
  assert.equal(sameInputMapping(config, { ...config, localInput: null }), false);
  assert.equal(sameInputMapping(config, { ...config, displayId: "other" }), false);
});
