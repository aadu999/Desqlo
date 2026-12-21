import test from "node:test";
import assert from "node:assert/strict";
import {matchesProfile, scanSummary, inventoryChanges, setupPhase} from "../../web/environment.js";

test("repeat scans show completion even for identical inventory and explain disabled tools", () => {
  const tools = [{reason:"Detected"}, {reason:"Host restricted"}, {reason:"Needs uv"}];
  assert.match(scanSummary(tools, 1), /1 detected · 0 available.*DESQLO_TOOL_ALLOW/);
  assert.match(scanSummary(tools, 2), /Scan 2 complete/);
  assert.equal(scanSummary([...tools, {reason:""}], 3), "Scan 3 complete · 1 detected · 1 available to install.");
});

test("environment profiles respect host eligibility and leave custom empty", ()=>{
  for (const [profile,key] of [["Recommended","ruff"],["AI Engineer","codex"],
      ["Full Stack","typescript"],["Cost Optimized","token/copilot"]]) {
    const tool = {key, recommended:true};
    assert.ok(matchesProfile(profile, tool));
    assert.equal(matchesProfile(profile,{...tool,reason:"Host restricted"}),false);
    assert.equal(matchesProfile("Custom",tool),false);
  }
  assert.equal(matchesProfile("AI Engineer",{key:"configure/freehand"}),false);
});

test("inventory changes identify newly detected and removed tools", () => {
  const old = [{key:"ruff", reason:""}, {key:"token/agy", reason:"Needs git"}];
  const next = [{key:"ruff", reason:"Detected"}, {key:"prettier", reason:""}];
  assert.equal(inventoryChanges(old, next), "ruff · Detected, prettier · Available, token/agy · No longer listed");
  assert.equal(inventoryChanges(next, next), "No inventory changes");
});

test("setup steps distinguish an editable selection from approval and active work", () => {
  const selected = new Set();
  assert.equal(setupPhase({selected}), "Choose tools");
  selected.add("ruff");
  assert.equal(setupPhase({selected}), "Ready for review");
  assert.equal(setupPhase({selected, approval:"fixture"}), "Review changes");
  assert.equal(setupPhase({selected, busy:true}), "Working");
  assert.equal(setupPhase({selected, error:true}), "Needs attention");
  for (let i=0; i<12; i++) selected.add("other-"+i);
  assert.equal(setupPhase({selected}), "Selection limit reached");
});
