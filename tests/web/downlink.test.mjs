import test from "node:test";
import assert from "node:assert/strict";
import { approvedDownlink, RemoteSession } from "../../web/session.js";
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

test("fleet routes require the active observer's pinned identity", () => {
  const device = {fingerprint:"alice",online:true,capabilities:["observer"],
    direct_url:"wss://lab.example/desqlo/downlink"};
  assert.equal(approvedDownlink(device,"alice"),device.direct_url);
  assert.equal(approvedDownlink(device,"bob"),null);
  for (const change of [{online:false},{quarantined:true},{capabilities:["shell"]},
    {direct_url:"ws://lab.example/desqlo/downlink"},{direct_url:"wss://lab.example/other"},
    {direct_url:"wss://lab.example/desqlo/downlink?token=x"}]) {
    assert.equal(approvedDownlink({...device,...change},"alice"),null);
  }
  const session = new RemoteSession({directUrl:device.direct_url});
  session.tryDownlink({url:"wss://other.example/desqlo/downlink",ticket:"a".repeat(43)});
  assert.equal(session.direct,null);
});

test("encrypted throughput uses elapsed time and resets after socket loss", () => {
  const s = new RemoteSession({});
  s.resetTraffic(0);
  Object.assign(s,{inBytes:4096, outBytes:1024, frameAcks:60});
  s.measureTraffic(500);
  assert.equal(s.rates,null);
  s.measureTraffic(2000);
  assert.deepEqual(s.rates,{down:2048, up:512, fps:30});
  s.cleanupSocket();
  assert.equal(s.rates,null);
  assert.equal(s.inBytes,0);
});

test("network recovery only wakes a pending retry, never a stopped or taken-over session", () => {
  const s = new RemoteSession({});
  let retries=0;
  s.reconnectNow=()=>retries++;
  for(const state of ["takeover","fatal","needs-action","ready","waiting"]) {
    s.state=state;
    s.online();
  }
  s.stopped=true;
  s.online();
  assert.equal(retries,1);
});
