import {test} from "node:test";
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import {resolveIncident,nextCheck,freshness,latest} from "../../web/incident.js";

const fixture=JSON.parse(readFileSync(new URL("../fixtures/incident.json",import.meta.url)));
const {now,opened,baseline,comparison}=fixture;
const a={id:"pi-a",online:true,reports:[baseline],incidents:[{opened,alert:{failed:"E"},failure:baseline}]};
const b={id:"pi-b",label:"Pi B",online:true,reports:[comparison]};
const incident=resolveIncident([a],[a.id,"E",opened]);

test("restore one exact incident only",()=>{
  assert.equal(incident.failure,baseline);
  for(const key of [[a.id,"e",opened],[b.id,"E",opened],[a.id,"E",opened+1],null]){
    assert.equal(resolveIncident([a],key),undefined);
  }
  assert.equal(resolveIncident([{...a,incidents:[...a.incidents,...a.incidents]}],[a.id,"E",opened]),undefined);
});
test("cross-check requires fresh, comparable counts and qualifies provenance",()=>{
  const {check,limits}=nextCheck(incident,[a,b],now);
  assert.match(check,/Run E on Pi B/);
  assert.match(limits,/runner and fixture are unknown/);
  for(const record of ["future","future_at_receipt","incomplete","wrong_count","skipped"]){
    const row=fixture.cases.find(c=>c.name===record).reports[0];
    assert.doesNotMatch(nextCheck(incident,[a,{...b,reports:[row]}],now).check,/Run E/);
  }
  assert.equal(freshness(baseline,now+86400),"Report stale");
  assert.equal(freshness({...baseline,received_at:null},now),"Timing unknown");
});
test("a repeated report differs from tied summaries",()=>{
  const reports=fixture.cases.find(c=>c.name==="ambiguous").reports.map((r,i)=>({...r,report_id:String(i)}));
  assert.equal(latest({reports},"E").ambiguous,true);
  assert.equal(latest({reports:[reports[0],reports[0]]},"E").ambiguous,false);
});
test("cross-check explains only missing combinations on online benches",()=>{
  const cross={...comparison,run:{...comparison.run,revision:baseline.run.revision}};
  const explain=(reports,online=true)=>nextCheck(incident,[a,{...b,reports,online}],now);
  const initial=explain([comparison]);
  assert.deepEqual(initial.plan.matrix.map(c=>c.state),["Fail","Missing","Missing","Pass"]);
  assert.equal(initial.plan.next.device,b.id);
  const updated=explain([comparison,cross]);
  assert.equal(updated.plan.next.device,a.id);
  assert.equal(updated.plan.next.revision,comparison.run.revision);
  assert.equal(explain([comparison],false).plan.next.device,a.id);
  const conflict=explain([comparison,cross,baseline]);
  assert.equal(conflict.plan.next,null);
  assert.match(conflict.check,/Conflicting results/);
  assert.equal(explain([{...comparison,received_at:null}]).plan,undefined);
  assert.equal(nextCheck(incident,[a,b],now+86400).plan,undefined);
});

test("build names remain distinct when ten leading characters match",()=>{
  const rev=baseline.run.revision.slice(0,-1)+"b";
  const peer={...b,reports:[{...comparison,run:{...comparison.run,revision:rev}}]};
  const {check,reference}=nextCheck(incident,[a,peer],now);
  assert.ok(check.includes(baseline.run.revision));
  assert.ok(reference.includes(rev));
});
