import { test } from "node:test";
import assert from "node:assert/strict";
import { splitWork, checkPlan } from "../../web/allocation.js";

test("one instruction per line, with explicit bounds",()=>{
  assert.deepEqual(splitWork("  audit\r\n\nreview  "),["audit","review"]);
  for(const text of [" ", "run\x00tool", "界".repeat(3000), "task\n".repeat(13)]) assert.throws(()=>splitWork(text));
});

test("one assignment per verified idle terminal, without implicit fallbacks",()=>{
  const slots=[{key:"one/codex"},{key:"two/codex"},{key:"one/claude"}];
  const rows=slots.map(({key})=>({key,prompt:key}));
  assert.deepEqual(checkPlan(rows,slots),rows);
  assert.throws(()=>checkPlan(rows,slots.slice(1)));
  assert.throws(()=>checkPlan([rows[0],rows[0]],slots));
  assert.throws(()=>checkPlan([],slots));
});
