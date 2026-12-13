import test from "node:test";
import assert from "node:assert/strict";
import { outlook, spend, permitted } from "../../web/supervision.js";

test("risk outlook counts shared downstream work once and preserves independent review",()=>{
  const task={id:"a",role:"analysis",status:"running",mission:"m",assignee:"first"};
  const child=(id,...depends_on)=>({id,depends_on,status:"waiting",target:"second",mission:"m"});
  const tasks=[child("b","a"),child("c","a"),child("d","b","c"),task];
  const models=["first","second","available","preferred"].map(name=>({name,role:"analysis",state:"Recently polled"}));
  Object.assign(models[3],{rated:6,helpful:6});
  const risks={a:"stalled",b:"blocked",gone:"stalled"};
  const alerts=outlook({tasks,models,risks});
  assert.deepEqual(alerts.map(a=>a.impact),[3,1]);
  assert.equal(alerts[0].alternate.name,"preferred");
  assert.equal(alerts[1].alternate,false);
  models[3].state="Busy";
  models[2].role="review";
  assert.equal(outlook({tasks,models,risks})[0].alternate,undefined);
});

test("UTC windows charge only counted claims and reject missing or invalid prices",()=>{
  const usage=[{day:23,role:"review",claims:7},{day:24,role:"review",claims:1},{day:30,role:"analysis",claims:3},{day:31,role:"analysis",claims:9}];
  const rates={analysis:"0.0234",review:"0.1"};
  assert.deepEqual(spend(usage,30,7,rates),{analysis:3,review:1,usd:0.1702});
  assert.equal(spend(usage,30,1,{analysis:"0.0234"}).usd,0.0702);
  for (const analysis of ["","-1","Infinity","1e3","0.00123"]) {
    assert.equal(spend(usage,30,7,{...rates,analysis}).usd,null);
  }
});

test("routing distinguishes exhausted allowances from disallowed identities",()=>{
  const models=["low","high","different"].map(name=>({name,role:"analysis",state:"Recently polled"}));
  const routing={daily_cents:100,spent_cents:90,workers:[
    {name:"low",role:"analysis",cents:10},{name:"high",role:"analysis",cents:20},
    {name:"different",role:"review",cents:1}
  ]};
  assert.deepEqual(permitted(models,routing).map(m=>m.name),["low","high"]);
  const task={id:"a",role:"analysis",status:"waiting",target:"high"};
  const data={tasks:[task],models,routing};
  const [risk]=outlook(data);
  assert.equal(risk.reason,"budget");
  assert.equal(risk.alternate.name,"low");
  task.target="different";
  assert.equal(outlook(data)[0].reason,"policy");
  task.target=null;
  assert.deepEqual(outlook(data),[]);
  routing.spent_cents=100;
  assert.equal(outlook(data)[0].alternate,undefined);
  task.scheduled=true;
  assert.deepEqual(outlook(data),[]);
});
