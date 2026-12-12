import { test } from "node:test";
import assert from "node:assert/strict";
import { roster } from "../../web/mission.js";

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
