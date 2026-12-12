import { test } from "node:test";
import assert from "node:assert/strict";
import { AetherPanel } from "../../web/aether.js";
import { RemoteSession } from "../../web/session.js";
import { Channel, Kind } from "../../web/protocol.js";

test("observer suppresses input, shell and file traffic before encryption", () => {
  const session = { ready: true, emit() {} };
  RemoteSession.prototype.dispatchPacket.call(session, {
    channel: Channel.Control, kind: Kind.SESSION_INFO, meta: { capabilities: ["desktop", "observer"] },
  });
  assert.equal(session.observer, true);
  for (const channel of [Channel.Input, Channel.Shell, Channel.Files]) {
    assert.equal(RemoteSession.prototype.send.call(session, channel, 1), false);
  }
});

test("approval stays pending until the host confirms its decision", () => {
  const panel = Object.create(AetherPanel.prototype);
  const messages = [];
  Object.assign(panel, {
    session: { ready: true, send() {} },
    toast: message => messages.push(message),
    render() {}, renderApprovals() {}, refresh() {},
  });
  panel.handlePacket({
    channel: Channel.Semantic, kind: Kind.SEMANTIC_QUERY_RESULT,
    meta: { tasks: [{task_id: "task"}], approvals: [{approval_id: "a"}] },
  });
  assert.equal(panel.activeTasks.length, 1);
  panel.sendApprovalDecision("a", true);
  assert.deepEqual(messages, []);
  const respond = meta => panel.handlePacket({ channel: Channel.Action, kind: Kind.APPROVAL_DECISION, meta });
  respond({ok: false, error: "Rejected"});
  assert.equal(panel.pendingApprovals.length, 1);
  respond({ok: true, approval: {approval_id: "a", decision: true}});
  assert.deepEqual(panel.pendingApprovals, []);
  assert.deepEqual(messages, ["Rejected", "Task resumed."]);
});
