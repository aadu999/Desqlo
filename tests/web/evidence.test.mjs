import test from "node:test";
import assert from "node:assert/strict";
import {estimateReview,workersFor,finding,incidentSteps,reportLines,reviewStatus,reviewProgress,reportSummary} from "../../web/evidence.js";

const reports=[{ref:"R1"},{ref:"R2"}];
const key={device:"A",suite:"integration",opened:123};
const evidence={snapshot:{...key,reports},packet:{reports}};
const task={mission:"m",role:"review",evidence,status:"completed"};
const supported={verdict:"supported",reason:"Check both builds",next_check:"Run X",evidence_refs:["R1","R2"]};
const model=(name,role="analysis")=>({name,role,state:"Recently polled"});
const models=[model("rev"),model("bench"),model("judge","review"),model("alt")];
const routing={daily_cents:100,spent_cents:70,workers:models.slice(0,3).map(m=>({...m,cents:12}))};
const data={models,routing};

test("reviews belong to one opening, never another machine, suite or recurrence",()=>{
  const rows=[task,{...task,mission:null},{...task,evidence:null}];
  assert.deepEqual(incidentSteps(rows,key),[task]);
  for(const changed of [{device:"B"},{suite:"smoke"},{opened:124}])
    assert.deepEqual(incidentSteps(rows,{...key,...changed}),[]);
});

test("pin recently available workers and estimate all claims against policy",()=>{
  assert.deepEqual(estimateReview(data,["rev"],"judge"),{cents:24,left:30,allowed:true});
  assert.deepEqual(estimateReview(data,["rev","bench"],"judge"),{cents:36,left:30,allowed:false});
  for(const list of [[],["rev","rev"],["judge"],["alt"],["rev","bench","alt"]])
    assert.equal(estimateReview(data,list,"judge"),null);
  assert.equal(estimateReview(data,["rev"],"bench"),null);
  assert.equal(workersFor({models}).analysts.length,0);
  for(const state of ["Busy","Stalled","No recent poll"])
    assert.equal(estimateReview({routing,models:[models[2],{...models[0],state}]},["rev"],"judge"),null);
});

test("only supported, completed reviews with known source references can advise",()=>{
  const read=(patch,status="completed")=>finding({...task,status,result:JSON.stringify({...supported,...patch})});
  assert.deepEqual(read({}),supported);
  for(const verdict of ["insufficient","reject"]){
    assert.equal(read({verdict}),null);
    assert.equal(read({verdict},"failed").verdict,verdict);
  }
  for(const status of ["failed","running","cancelled","waiting"]) assert.equal(read({},status),null);
  for(const evidence_refs of [[],["R2"],["R1","R1"],["R1","R3"],null]) assert.equal(read({evidence_refs}),null);
  for(const patch of [{verdict:"unverified"},{reason:""},{next_check:false}]) assert.equal(read(patch),null);
  assert.equal(finding({...task,result:"provider error"}),null);
  const analysis={hypothesis:"Build",next_check:"Try Y",expected_outcomes:"A fails",missing_evidence:"Runner",evidence_refs:["R1"]};
  const row={...task,role:"analysis",result:JSON.stringify(analysis)};
  assert.deepEqual(finding(row),analysis);
  assert.equal(finding({...row,role:"review"}),null);
  assert.equal(finding({...row,status:"failed"}),null);
});

test("show all frozen reports, including contrary host results outside AI references",()=>{
  assert.deepEqual(reportLines({reports:[
    {ref:"R1",host:"H1",build:"B1",passed:9,failed:1,skipped:0},
    {ref:"R2",host:"H2",build:"B1",passed:10,failed:0,skipped:0}
  ]}),["R1 H1/B1 · 9 passed · 1 failed · 0 skipped","R2 H2/B1 · 10 passed · 0 failed · 0 skipped"]);
});

test("a negative reviewer decision is reviewed while a worker error stays failed",()=>{
  for(const verdict of ["insufficient","reject"]){
    const result=JSON.stringify({...supported,verdict});
    assert.equal(reviewStatus({...task,status:"failed",result}),"reviewed");
    assert.equal(reviewStatus({...task,evidence:null,status:"failed",result}),"failed");
  }
  assert.equal(reviewStatus({...task,status:"failed",result:"Request failed"}),"failed");
});

test("timeline reports finished steps separately from the reviewer's actual decision",()=>{
  const analyst={role:"analysis",status:"running"};
  const waiting={...task,status:"waiting"};
  assert.deepEqual(reviewProgress([analyst,waiting]),{finished:0,total:2,label:"Analyzing reports"});
  assert.equal(reviewProgress([{...waiting,blocked:true},{...analyst,status:"failed"}]).label,"Review blocked");
  assert.equal(reviewProgress([{...analyst,stalled:true},waiting]).label,"Needs attention");
  assert.equal(reviewProgress([{...task,status:"running"}]).label,"Reviewing findings");
  assert.equal(reviewProgress([{...task,status:"cancelled"}]).label,"Stopped");
  assert.equal(reviewProgress([{...task,status:"failed",result:"invalid"}]).label,"Worker failed");
  const dissent={...task,status:"failed",result:JSON.stringify({...supported,verdict:"reject"})};
  assert.deepEqual(reviewProgress([{...analyst,status:"completed"},dissent]),{finished:2,total:2,label:"Rejected"});
  assert.equal(reviewProgress([task]).label,"No verified decision");
});

test("preview cards keep aliases, counts and exact relative seconds separate from local evidence",()=>{
  const row={ref:"R1",host:"H1",build:"B1",passed:9,failed:1,skipped:3,age_seconds:0,
    delay_seconds:151,device:"private-host",revision:"private-build"};
  assert.deepEqual(reportSummary(row),{ref:"R1",identity:"H1 / B1",timing:"Age 0 s · Delay 151 s",
    counts:[{kind:"passed",value:9},{kind:"failed",value:1},{kind:"skipped",value:3}],total:13});
  assert.equal(reportSummary({...row,passed:0,failed:0,skipped:0}).total,0);
});
