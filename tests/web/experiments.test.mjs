import {test} from "node:test";
import assert from "node:assert/strict";
import {comparisons} from "../../web/experiments.js";

const a = "a".repeat(40), b = "b".repeat(64);
const run = (id,revision,failed=0) => ({
  suite:"ui", device:{id,online:true},revision,failed,passed:50-failed,skipped:0,finished_at:99999
});
const failure = run("A",a,1), control = run("B",b);
const check = (...extra) => comparisons(failure,[failure,control,...extra],100000)[0];

test("each predicted outcome rules out half the remaining patterns",()=>{
  const {next} = check();
  assert.equal(next.device,"B");
  assert.deepEqual(next.passRulesOut,["Revision alone","Either factor"]);
  assert.deepEqual(next.failRulesOut,["Host alone","Only this pairing"]);
  for (const x of [0,1]) for (const y of [0,1]) {
    const first = check(run("B",a,x));
    assert.equal(first.remaining.length,2);
    assert.equal(first.next.device,"A");
    const end = check(run("B",a,x),run("A",b,y));
    assert.equal(end.next,null);
    assert.deepEqual(end.remaining,[["Only this pairing","Host alone","Revision alone","Either factor"][2*x+y]]);
    assert.ok(!(y ? first.next.failRulesOut : first.next.passRulesOut).includes(end.remaining[0]));
  }
});
test("contradictions on any cell prevent recommendations",()=>{
  for (const row of [run("A",a),run("B",b,1),{...run("B",a),skipped:1},{...run("A",b),passed:1}]) {
    assert.equal(check(row).conflict,true);
    assert.equal(check(row).next,null);
  }
});
test("controls require comparable recent evidence and distinct host and revision",()=>{
  for(const change of [{suite:"other"},{revision:a},{revision:null},{device:failure.device},
    {passed:49},{finished_at:100001},{finished_at:1},{device:{id:"B",quarantined:true}}]) {
    assert.deepEqual(comparisons(failure,[failure,{...control,...change}],100000),[]);
  }
  const offline = {...control,device:{id:"B",online:false}};
  assert.equal(comparisons(failure,[failure,offline],100000)[0].next.device,"A");
});

import {overview} from "../../web/advisor.js";

test("fleet preview keeps private fields local and prioritizes the latest failures",()=>{
  const reports = Array.from({length:15},(_,i)=>({...run("sensitive",a),suite:"suite"+i}));
  reports.push({...run("sensitive",b,1),suite:"suite14",finished_at:100000});
  const brief=overview([{id:"sensitive",label:"sensitive",hostname:"sensitive",online:true,
    alerts:["sensitive"],test_runs:reports}], [{title:"sensitive",instructions:"sensitive",status:"waiting",blocked:true}]);
  assert.equal(brief.omitted,3);
  assert.equal(brief.reports[0].suite,"suite14");
  assert.equal(brief.reports[0].failed,1);
  assert.equal(brief.work.blocked,1);
  assert.ok(!JSON.stringify(brief).includes("sensitive"));
  assert.ok(!JSON.stringify(brief).includes(b));
});
