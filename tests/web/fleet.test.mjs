import { test } from "node:test";
import assert from "node:assert/strict";
import { fleetSnapshot } from "../../web/fleet.js";

test("command center orders runs and distinguishes simultaneous incidents", () => {
  const devices = [
    {id: "a", alerts:["heartbeat_overdue", {failed:"api"}], test_runs:[{finished_at:5}]},
    {id: "b", alerts:[{failed:"api"}], test_runs:[{finished_at:9}]},
    {id: "c", alerts:["quarantined"]},
  ];
  const {alerts, runs} = fleetSnapshot(devices);
  assert.equal(new Set(alerts.map(a => a.key)).size, 4);
  assert.deepEqual(alerts.map(a => a.text), ["Heartbeat overdue","api failed","api failed","Quarantined"]);
  assert.deepEqual(runs.map(r => r.device.id), ["b","a"]);
});

import { incidentHistory } from "../../web/fleet.js";
import { overview } from "../../web/advisor.js";

test("recurrence stays scoped to the exact device, alert, suite and window",()=>{
  const now=Math.floor(Date.now()/1000);
  const failure=(age,suite="api")=>({alert:{failed:suite},opened:now-age,cleared:null});
  const devices=[{id:"private-a",incidents:[failure(0),failure(30),failure(20,"ui"),failure(31*86400)],
    test_runs:[{suite:"api",failed:1,passed:1,finished_at:now}]},
    {id:"private-b",incidents:[failure(3)]}];
  const {rows,counts}=incidentHistory(devices,now);
  assert.equal(rows.length,5);
  assert.equal(counts.get(rows[0].key),2);
  assert.equal(counts.get(rows[1].key),1);
  const brief=overview(devices,[]);
  assert.equal(brief.recurringAlerts30d,1);
  assert.equal(brief.reports[0].failureOpenings30d,2);
  assert.ok(!JSON.stringify(brief).includes("private-"));
});
