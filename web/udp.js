// The authenticated relay carries all signaling, credentials and viewer input.
// ICE may optimize only the flow of already encrypted agent replies.
function allowed(ip, local) {
  if (local) return ip === "127.0.0.1";
  const parts = ip.split(".");
  if (parts.length !== 4 || parts.some(x => !/^(0|[1-9]\d{0,2})$/.test(x) || +x > 255)) return false;
  const [a,b,c] = parts.map(Number);
  return a > 0 && a < 224 && a !== 10 && a !== 127 &&
    !(a === 100 && b >= 64 && b <= 127) && !(a === 169 && b === 254) &&
    !(a === 172 && b >= 16 && b <= 31) &&
    !(a === 192 && (b === 168 || (b === 0 && (c === 0 || c === 2)) || (b === 88 && c === 99))) &&
    !(a === 198 && (b === 18 || b === 19 || (b === 51 && c === 100))) &&
    !(a === 203 && b === 0 && c === 113);
}

// Rebuild candidate lines in a canonical form before handing SDP to the browser.
// Reject mixed media and suppress DNS, private network and TCP candidates.
export function dataSdp(sdp, local) {
  if (typeof sdp !== "string" || sdp.length > 32768 || /[^\x20-\x7e\r\n]|\r(?!\n)/.test(sdp)) return null;
  const result = [];
  let media = 0, candidates = 0;
  for (const line of sdp.split(/\r?\n/)) {
    if (!line) continue;
    if (line.startsWith("m=")) {
      if (++media !== 1 || !/^m=application [1-9]\d{0,4} UDP\/DTLS\/SCTP webrtc-datachannel$/.test(line)) return null;
    } else if (/^a=candidate:/i.test(line)) {
      const parts = line.match(/^a=candidate:([a-z0-9+\/]{1,32}) 1 udp (\d{1,10}) ([\d.]+) (\d{1,5}) typ (srflx|host)(?: |$)/i);
      if (!parts || !allowed(parts[3], local) || +parts[4] < 1024 || +parts[4] > 65535) continue;
      if (++candidates > 8) return null;
      result.push(`a=candidate:${parts[1]} 1 udp ${parts[2]} ${parts[3]} ${Number(parts[4])} typ ${parts[5]}`);
      continue;
    } else if (line.startsWith("c=")) {
      result.push("c=IN IP4 0.0.0.0");
      continue;
    } else if (!/^(?:[vost]=|a=(?:group|mid|msid-semantic|ice-ufrag|ice-pwd|ice-options|fingerprint|setup|sctp-port|max-message-size|sendrecv|end-of-candidates)(?::|$))/.test(line)) {
      continue;
    }
    result.push(line);
  }
  return media === 1 ? result.join("\r\n")+"\r\n" : null;
}

export function assembler() {
  let chunks = [], total = 0;
  return data => {
    if (!(data instanceof ArrayBuffer) || data.byteLength < 2 || data.byteLength > 12289) throw Error("Invalid UDP chunk");
    const flag = new Uint8Array(data)[0];
    total += data.byteLength - 1;
    if (flag > 1 || total > 16*1024*1024 || chunks.length >= 2048) throw Error("Invalid UDP envelope");
    chunks.push(new Uint8Array(data,1));
    if (!flag) return null;
    const bytes = new Uint8Array(total);
    let offset = 0;
    for (const chunk of chunks) { bytes.set(chunk, offset); offset += chunk.length; }
    chunks = [];
    total = 0;
    return bytes;
  };
}

export class UdpDownlink {
  constructor(onAnswer, onEnvelope, onClose) {
    const host = location.hostname;
    this.local = host === "localhost" || host === "127.0.0.1" || host === "[::1]";
    this.pc = new RTCPeerConnection({iceServers:this.local ? [] : [{urls:"stun:"+host+":3478"}]});
    this.onClose = onClose;
    this.onAnswer = onAnswer;
    this.timeout = setTimeout(()=>this.close(), 15000);
    this.pc.onconnectionstatechange = () => {
      if (["closed","disconnected","failed"].includes(this.pc.connectionState)) this.close();
    };
    this.pc.ondatachannel = ({channel}) => {
      if (this.closed || this.channel || channel.label !== "desqlo" || !channel.ordered ||
          channel.maxRetransmits != null || channel.maxPacketLifeTime != null) {
        channel.close();
        this.close();
        return;
      }
      this.channel = channel;
      channel.binaryType = "arraybuffer";
      channel.onclose = channel.onerror = () => this.close();
      channel.onopen = () => this.activate();
      const consume = assembler();
      channel.onmessage = ({data}) => {
        if (this.closed || !this.active) return this.close();
        try {
          const bytes = consume(data);
          if (bytes) onEnvelope(bytes);
        } catch { this.close(); }
      };
      this.activate();
    };
  }

  async accept(offer) {
    const sdp = dataSdp(offer, this.local);
    if (!sdp || this.started) return this.close();
    this.started = true;
    try {
      await this.pc.setRemoteDescription({type:"offer",sdp});
      await this.pc.setLocalDescription(await this.pc.createAnswer());
      if (this.closed) return;
      if (this.pc.iceGatheringState !== "complete") {
        await new Promise(resolve => {
          this.finish = resolve;
          this.gather = setTimeout(resolve, 3000);
          this.pc.onicegatheringstatechange = () => {
            if (this.pc.iceGatheringState === "complete") resolve();
          };
        });
        clearTimeout(this.gather);
      }
      if (this.closed) return;
      const answer = dataSdp(this.pc.localDescription.sdp, this.local);
      if (!answer || !this.onAnswer(answer)) this.close();
    } catch { this.close(); }
  }

  // SCTP and the encrypted WebSocket fence can arrive in either order.
  activate() {
    if (this.closed || this.active || !this.fenced || this.channel?.readyState !== "open") return;
    try {
      this.channel.send("ready");
      this.active = true;
      clearTimeout(this.timeout);
    } catch { this.close(); }
  }
  close() {
    if (this.closed) return;
    this.closed = true;
    clearTimeout(this.timeout);
    clearTimeout(this.gather);
    this.finish?.();
    this.pc.close();
    this.onClose();
  }
}
