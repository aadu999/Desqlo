import test from "node:test";
import assert from "node:assert/strict";
import { RemoteSession } from "../../web/session.js";
import { Channel, Kind } from "../../web/protocol.js";

test("network samples are bounded, correlated and reset between sessions", () => {
  const session = new RemoteSession({});
  let last;
  session.emit = (_, data) => { last = data; };
  const pong = id => session.dispatchPacket({
    channel: Channel.Control, kind: Kind.KEEPALIVE_PONG, meta:{t:id},
  });
  pong(99);
  assert.equal(last, undefined);
  for (let i=0;i<40;i++) {
    session.probes.set(i,performance.now()-i);
    pong(i);
  }
  assert.equal(last.count,24);
  assert.equal(last.route,"Relay");
  assert.ok(last.p95 >= 38);
  const recorded = last;
  pong(39);
  assert.equal(last,recorded);
  session.cleanupSocket();
  assert.equal(session.samples.length,0);
});

test("only observer offers are handled, without publishing tickets to panels", () => {
  const session = new RemoteSession({});
  let offers = 0;
  session.tryDownlink = () => offers++;
  session.emit = (_, info) => assert.equal(Object.hasOwn(info,"direct"),false);
  for (const capabilities of [["shell"],["observer"]]) {
    session.dispatchPacket({channel:Channel.Control,kind:Kind.SESSION_INFO,
      meta:{capabilities,direct:{ticket:"test"}}});
  }
  assert.equal(offers,1);
});

test("lost candidate before barrier forces a fresh relay handshake on late switch", () => {
  const session = new RemoteSession({});
  let closed;
  session.ws = {close:code=>{closed=code;}};
  session.switchDownlink();
  assert.equal(closed,4004);
  assert.equal(session.directDisabled,true);
  session.cleanupSocket();
  assert.equal(session.directDisabled,true);
});
