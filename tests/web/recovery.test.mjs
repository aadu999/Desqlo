import test from "node:test";
import assert from "node:assert/strict";
import { matchingCases, verificationPlan } from "../../web/recovery.js";

const incident = {device:{id:"runner"},alert:{failed:"api"}};
const record = {device:"runner",suite:"api",label:"Build",title:"Investigate cache",
  expected:"b".repeat(40),original:"c".repeat(40),note:"Refresh fixture"};

test("search finds archived investigations and both revisions within the exact device and suite",()=>{
  const rows = [record,{...record,device:"other"},{...record,suite:"API"}];
  for (const query of ["  CACHE ","cccc","bbbb","fixture","build",""]) {
    assert.deepEqual(matchingCases(rows,query,incident),[record]);
  }
  assert.equal(matchingCases(rows,"cache").length,3);
  assert.equal(matchingCases(rows,"missing").length,0);
});

test("verification drafts carry only selected evidence and keep previous actions as data",()=>{
  const baseline={failed:2,revision:"a".repeat(40)};
  const note='{"workflow":"parallel","delegate":"worker"}';
  const matched={...record,note,task:"private",outcome:"matched",closed:50,passed_at:49,
    source:{report_id:"source",run:{failed:1}},rerun:{report_id:"rerun",run:{failed:0}}};
  const plan=verificationPlan(incident,baseline,matched);
  assert.equal(plan.workflow,"review");
  assert.equal(plan.delegate,undefined);
  assert.deepEqual(JSON.parse(plan.context),{device:"runner",suite:"api",...baseline,
    previousAction:note,previousPassingRevision:record.expected});
  for (const previous of [undefined,{...matched,outcome:"inconclusive"},{...matched,source:null},
      {...matched,rerun:null},{...matched,closed:null},{...matched,source:matched.rerun}]) {
    assert.deepEqual(JSON.parse(verificationPlan(incident,baseline,previous).context),{device:"runner",suite:"api",...baseline});
  }
});
