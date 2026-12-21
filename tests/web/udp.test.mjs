import test from "node:test";
import assert from "node:assert/strict";
import { dataSdp, assembler } from "../../web/udp.js";
import { RemoteSession } from "../../web/session.js";
import { Channel, Kind } from "../../web/protocol.js";

const media = "m=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\n";
const candidate = ip => "a=candidate:7 1 udp 12 "+ip+" 49999 typ host\r\n";

test("ICE admits only bounded public UDP data candidates or isolated loopback", () => {
  const mixed = media + candidate("8.8.8.8") + candidate("127.0.0.1") +
    candidate("10.1.2.3") + candidate("192.168.0.1") + candidate("100.64.0.1") +
    candidate("169.254.169.254") + candidate("name.local") + candidate("008.8.8.8") +
    candidate("1.1.1.1").replace("udp","tcp") + candidate("1.1.1.2").replace("49999","22");
  assert.equal(dataSdp(mixed,false), media + candidate("8.8.8.8"));
  assert.equal(dataSdp(mixed,true), media + candidate("127.0.0.1"));
  for (const bad of [media.repeat(2),media+"m=audio 9 RTP/AVP 0",media+"\rjunk",
    media+"x".repeat(32768),media+candidate("8.8.8.8").repeat(9),null]) {
    assert.equal(dataSdp(bad,false),null);
  }
});

test("ordered chunks reassemble one encrypted wire envelope at a time", () => {
  const read=assembler();
  assert.equal(read(Uint8Array.of(0,1,2).buffer),null);
  assert.deepEqual(read(Uint8Array.of(1,3).buffer),Uint8Array.of(1,2,3));
  assert.deepEqual(read(Uint8Array.of(1,4).buffer),Uint8Array.of(4));
  for (const bad of ["text",new ArrayBuffer(0),new ArrayBuffer(12290),Uint8Array.of(2,1).buffer])
    assert.throws(()=>assembler()(bad));
  const huge=assembler();
  assert.throws(()=>{for(let i=0;i<1400;i++) huge(new ArrayBuffer(12289));});
});

function fixture(t) {
  let peer, closed, route;
  const sent=[], frames=[];
  const previous=[globalThis.RTCPeerConnection,globalThis.location];
  t.after(()=>{
    [globalThis.RTCPeerConnection,globalThis.location]=previous;
  });
  globalThis.location={hostname:"localhost"};
  globalThis.RTCPeerConnection=class {
    constructor({iceServers}) {
      assert.deepEqual(iceServers,[]);
      peer=this;
      this.iceGatheringState="complete";
    }
    async setRemoteDescription({sdp}) {assert.equal(sdp,media);}
    async createAnswer() {return {type:"answer",sdp:media};}
    async setLocalDescription(value) {this.localDescription=value;}
    close() {this.closed=true;}
  };
  const session=new RemoteSession({});
  Object.assign(session,{
    ws:{close:code=>{closed=code;}},state:"ready",cipher:{},
    send:(...args)=>{sent.push(args);return true;},
    sendKeepalives:()=>{},onEnvelope:bytes=>frames.push(bytes),
    emit:(event,data)=>{if(event==="latency") route=data.route;},
  });
  t.after(()=>session.cleanupSocket());
  session.tryUdp();
  const channel={label:"desqlo",ordered:true,readyState:"open",
    send:data=>sent.push(data),close:()=>{}};
  return {session,peer,channel,sent,frames,closed:()=>closed,route:()=>route};
}

test("channel and fence can arrive in either order, loss retires the session",async t=>{
  for (const fenceFirst of [true,false]) await t.test(String(fenceFirst),async sub=>{
    const f=fixture(sub);
    assert.equal(f.sent[0][1],Kind.UDP_REQUEST);
    await f.session.udp.accept(media);
    assert.deepEqual(f.sent[1],[Channel.Control,Kind.UDP_ANSWER,{sdp:media}]);
    if(fenceFirst) f.session.switchDownlink();
    f.peer.ondatachannel({channel:f.channel});
    if(!fenceFirst) f.session.switchDownlink();
    assert.equal(f.sent.at(-1),"ready");
    assert.equal(f.route(),"Direct UDP");
    f.channel.onmessage({data:Uint8Array.of(1,3).buffer});
    assert.deepEqual(f.frames,[Uint8Array.of(3)]);
    f.channel.onclose();
    assert.equal(f.closed(),4004);
    assert.equal(f.session.directDisabled,true);
  });
});

test("unavailable ICE leaves the established relay intact and logout closes peer", t=>{
  const f=fixture(t);
  f.peer.connectionState="failed";
  f.peer.onconnectionstatechange();
  assert.equal(f.closed(),undefined);
  assert.equal(f.peer.closed,true);
  f.session.tryUdp();
  const next=f.session.udp;
  f.session.cleanupSocket();
  assert.equal(next.closed,true);
  assert.equal(f.closed(),undefined);
});
