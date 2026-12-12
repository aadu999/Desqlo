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
