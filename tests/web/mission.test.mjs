import { test } from "node:test";
import assert from "node:assert/strict";
import { estimate, roster } from "../../web/mission.js";

test("mission defaults prefer recently polling workers of the selected role without changing registration order",()=>{
  const models=[
    {name:"busy",role:"analysis",state:"Busy",last_poll:99},
    {name:"reviewer",role:"review",state:"Recently polled",last_poll:99},
    {name:"stalled",role:"analysis",state:"Stalled"},
    {name:"older",role:"analysis",state:"Recently polled",last_poll:5},
    {name:"recent",role:"analysis",state:"Recently polled",last_poll:10},
    {name:"absent",role:"analysis",state:"No recent poll"},
  ];
  assert.deepEqual(roster(models,"analysis").map(m=>m.name),["recent","older","busy","absent","stalled"]);
  assert.deepEqual(roster(models,"review").map(m=>m.name),["reviewer"]);
  assert.equal(models[0].name,"busy");
});

test("mission estimate charges once for review and counts each analyst step",()=>{
  assert.equal(estimate(2,"0.15","0.10"),0.25);
  assert.equal(estimate(3,"0.12","0.25"),0.49);
  assert.equal(estimate(4,"0.0001","0.0050"),0.0053);
  assert.equal(estimate(4,"0","0"),0);
  assert.equal(estimate(4,"0.1","0.25",true),0.65);
  for (const rate of ["", "-1", "0.00001", "Infinity", "1e3", "oops"]) {
    assert.equal(estimate(3,rate,"1"),null);
  }
  assert.equal(estimate(5,"1","1"),null);
});

test("owner ratings break availability ties only after three ratings",()=>{
  const active={role:"analysis",state:"Recently polled",last_poll:10};
  const models=[
    {...active,name:"unrated",last_poll:30},
    {...active,name:"early",rated:2,helpful:2,last_poll:20},
    {...active,name:"trusted",rated:4,helpful:3},
    {...active,name:"weak",rated:4,helpful:1,last_poll:90},
    {...active,name:"offline",state:"No recent poll",rated:10,helpful:10}
  ];
  assert.deepEqual(roster(models,"analysis").map(m=>m.name),["trusted","unrated","early","weak","offline"]);
});
