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

test("workspace readiness waits for encrypted host permissions on each connection", () => {
  const session = new RemoteSession({});
  const events = [];
  session.emit = name => events.push([name, session.observer]);
  session.sendKeepalives = () => {};
  for (const observer of [false, true]) {
    session.state = "handshaking";
    session.cipher = {};
    assert.equal(session.ready, false);
    assert.equal(session.send(Channel.Shell, 1), false);
    session.dispatchPacket({
      channel: Channel.Control, kind: Kind.SESSION_INFO,
      meta: {capabilities: observer ? ["observer"] : ["shell"]},
    });
    assert.deepEqual(events.splice(0), [["status", observer], ["info", observer], ["ready", observer]]);
    assert.equal(session.ready, true);
    session.cleanupSocket();
    assert.equal(session.ready, false);
  }
});

test("agentic view follows coding tools and descendants without matching system agents", async () => {
  const {agenticProcesses} = await import("../../web/aether.js");
  const rows = [
    {pid:1,parent:0,name:"launchd"},
    {pid:2,parent:1,name:"desqlo-agent"},
    {pid:3,parent:2,name:"ps"},
    {pid:4,parent:5,name:"python"},
    {pid:5,parent:6,name:"zsh"},
    {pid:6,parent:2,name:"Codex"},
    {pid:7,parent:1,name:"SecurityAgent"},
    {pid:8,parent:9,name:"claude"},
    {pid:9,parent:8,name:"node"},
    {pid:10,parent:1,name:"agy"},
    {pid:11,parent:1,name:"Antigravity IDE"},
  ];
  assert.deepEqual(agenticProcesses(rows).map(p=>p.pid), [2,4,5,6,8,9,10,11]);
});
