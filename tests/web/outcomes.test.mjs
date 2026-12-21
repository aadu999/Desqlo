import {test} from "node:test";
import assert from "node:assert/strict";
import {snapshot,reviewDraft,reviewable,reviewers,totals} from "../../web/outcomes.js";

const result=(text,state="completed")=>({host:{device:{id:"host"}},tool:"codex",result:{textContent:text},synced:true,state,code:0});

test("task totals depend on process state, never terminal content",()=>{
  const jobs=["completed","cancelled","failed","running","starting","unknown"].map(s=>result("Success",s));
  assert.deepEqual(totals([...jobs,{...jobs[0],code:null}]),{finished:1,pending:1,active:1,attention:4});
  assert.equal(reviewable({...jobs[0],synced:false}),false);
  assert.equal(reviewable(jobs[3]),false);
  assert.throws(()=>reviewDraft(Array(5).fill(jobs[0])));
});

test("review drafts quote untrusted output, bound bytes and omit device metadata",()=>{
  const job=result('😀'.repeat(3000)+'\u202e\r\n"\\\u0000tail');
  const draft=reviewDraft(Array(4).fill(job));
  assert.ok(Buffer.byteLength(draft)<8192);
  assert.doesNotMatch(draft,/[\u202e\r\n\0]|host|codex|�/);
  assert.equal(draft.match(/tail only/g).length,4);
  assert.match(draft,/tail"$/);
});

test("review excludes each source slot by device and tool even on reconnect",()=>{
  const j=result("a");
  const other={...j,tool:"claude"};
  const remote={...j,host:{device:{id:"other"}}};
  assert.deepEqual(reviewers([structuredClone(j),other,remote],[j]),[other,remote]);
  assert.deepEqual(reviewers([j,other,remote],[j,other]),[remote]);
});

test("exports only explicit fields and records operator judgment separately",()=>{
  const job={...result("ok"),prompt:"sensitive prompt",id:"abc",trimmed:true};
  const file=snapshot([job],"Needs changes","rerun failed");
  assert.equal(file.results[0].exit,0);
  assert.equal(file.results[0].trimmed,true);
  assert.equal(file.decision,"Needs changes");
  assert.ok(!JSON.stringify(file).includes("sensitive prompt"));
  assert.throws(()=>snapshot([job],"verified",""));
});

test("aliases of a device cannot act as another copy of its own tool",()=>{
  const source=result("first");
  source.host.device.ed25519_pk_b64="fixture";
  const alias=structuredClone(source);
  alias.host.device.id="alias";
  assert.deepEqual(reviewers([alias],[source]),[]);
});
