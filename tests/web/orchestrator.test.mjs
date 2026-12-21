import { test } from "node:test";
import assert from "node:assert/strict";
import { balance, localDraft } from "../../web/orchestrator.js";
import { AllocationPanel, checkPlan } from "../../web/allocation.js";

function machine(id, occupied=0, persistent=true) {
  const host={device:{id},agents:{sessions:{size:occupied},feed:persistent}};
  return ["codex","claude"].map(tool=>({key:id+"/"+tool,tool,host}));
}

test("local planning covers all roles on a small pool and caps large pools",()=>{
  const one=localDraft("Fix the failing job",1);
  assert.equal(one.length,1);
  assert.match(one[0],/Reproduction .* Diagnosis .* Regression .* Mitigation /);
  assert.equal(localDraft("Prepare a release",20).length,4);
  assert.match(localDraft("Ship the update",2)[1],/Compatibility .* Recovery /);
  assert.match(localDraft("Improve navigation",3)[1],/Validation/);
  const parts=localDraft("Audit forms\r\nand labels",2);
  assert.ok(parts.every(part=>part.includes("Analyze only") && part.endsWith("Audit forms and labels")));
});

test("reject missing capacity, invalid text and oversized drafts before replacing rows",()=>{
  for (const goal of [" ", "a\0b", "界".repeat(2001)]) assert.throws(()=>localDraft(goal,2));
  assert.throws(()=>localDraft("release",0));
  const slots=machine("A");
  const rows=localDraft("界".repeat(2000),1).map(prompt=>({key:slots[0].key,prompt}));
  assert.doesNotThrow(()=>checkPlan(rows,slots));
});

test("rebalance spreads hosts and tools, prefers idle hosts and never duplicates slots",()=>{
  const slots=[...machine("a",1),...machine("b"),...machine("c",0,false)];
  const result=balance(slots,8);
  assert.deepEqual(result.slice(0,3),["b/codex","c/claude","a/codex"]);
  assert.equal(new Set(result).size,6);
  assert.deepEqual(balance(slots,8),result);
  assert.deepEqual(balance([slots[0],slots[0]],2),["a/codex"]);
  assert.deepEqual(balance([],1),[]);
});

test("lost and duplicate selections block review until an explicit rebalance",()=>{
  const slots=machine("a");
  const panel=Object.assign(Object.create(AllocationPanel.prototype),{
    slots:()=>slots, rows:["first","second"].map(value=>({
      key:"a/codex",select:{value:"a/codex"},text:{value},
    })),preflight:{},review:{},rebalance:{},version:1,
    refresh(){for(const row of this.rows) row.select.value=row.key; this.checkDraft(slots);},
  });
  panel.checkDraft(slots);
  assert.ok(panel.review.disabled);
  panel.balanceRows();
  assert.equal(panel.review.disabled,false);
  assert.match(panel.preflight.textContent,/Shared workspace/);
  assert.deepEqual(panel.rows.map(row=>row.text.value),["first","second"]);
  panel.checkDraft(machine("other"));
  assert.ok(panel.review.disabled);
  assert.deepEqual(panel.rows.map(row=>row.key),["a/codex","a/claude"]);
  panel.checkDraft([]);
  assert.ok(panel.rebalance.disabled);
});
