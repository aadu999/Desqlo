import test from "node:test";
import assert from "node:assert/strict";
import { nextStep } from "../../web/activation.js";

const device = { id:"a", online:true, pin:"unpinned" };
const stage = (...rows) => nextStep(rows, d => d.pin);
test("setup follows enrollment, host presence and the current browser pin", () => {
  assert.equal(stage(), "setup");
  assert.equal(stage({...device, online:false}), "offline");
  assert.equal(stage(device), "verify");
  assert.equal(stage({...device, pin:"match"}), "ready");
  assert.equal(stage({...device, pin:"match", online:false}), "offline");
});
test("quarantine and key changes never offer a session shortcut", () => {
  const quarantined = {...device, quarantined:true, pin:"match"};
  const mismatch = {...device, id:"b", pin:"mismatch"};
  assert.equal(stage(quarantined), "blocked");
  assert.equal(stage(mismatch), "blocked");
  assert.equal(stage(quarantined,mismatch), "blocked");
  assert.equal(stage(quarantined,{...device,id:"b",online:false}), "offline");
});
test("multi-device onboarding never chooses an identity on behalf of the viewer", () => {
  const other = {...device,id:"b"};
  assert.equal(stage(device, other), "choose");
  assert.equal(stage(device, {...other, quarantined:true}), "choose");
  assert.equal(stage(device, {...other, pin:"match"}), "fleet");
});
