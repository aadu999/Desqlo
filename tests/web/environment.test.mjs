import test from "node:test";
import assert from "node:assert/strict";
import {matchesProfile} from "../../web/environment.js";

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
