export class RtcClient {
  constructor({ videoEl, token, onStatus, onMessage, onStats }) {
    this.videoEl = videoEl;
    this.token = token;
    this.onStatus = onStatus;
    this.onMessage = onMessage;
    this.onStats = onStats;
    this.pc = null;
    this.dc = null;
    this.reconnectTimer = null;
    this.pingTimer = null;
    this.statsTimer = null;
    this.lastPingSentAt = 0;
    this.lastRttMs = null;
    this.lastBytesReceived = 0;
    this.lastStatsAt = 0;
    this.manualClose = false;
  }

  async connect() {
    this.manualClose = false;
    clearTimeout(this.reconnectTimer);
    this._cleanupPeer();
    this.onStatus('connecting', '连接中...');

    try {
      const pc = new RTCPeerConnection({ iceServers: [] });
      this.pc = pc;

      pc.addTransceiver('video', { direction: 'recvonly' });
      pc.ontrack = (event) => {
        if (event.streams && event.streams[0]) {
          this.videoEl.srcObject = event.streams[0];
        } else {
          const stream = new MediaStream([event.track]);
          this.videoEl.srcObject = stream;
        }
        this.videoEl.play().catch(() => {});
      };

      const dc = pc.createDataChannel('control', { ordered: true });
      this.dc = dc;

      dc.onopen = () => {
        if (this.dc !== dc) return;
        clearTimeout(this.reconnectTimer);
        clearInterval(this.pingTimer);
        this.onStatus('connected', '已连接');
        setTimeout(() => {
          if (this.dc === dc && dc.readyState === 'open') {
            this.requestKeyframe();
          }
        }, 120);
        // Keep UDP/Tailscale/webrtc-rs ICE connection alive every 3s & measure RTT
        this.pingTimer = setInterval(() => {
          if (this.dc === dc && dc.readyState === 'open') {
            this.lastPingSentAt = performance.now();
            this.send({ type: 'ping' });
          }
        }, 3000);
        this.lastPingSentAt = performance.now();
        this.send({ type: 'ping' });

        // Poll WebRTC inbound video stats (FPS + bitrate) every 2s
        clearInterval(this.statsTimer);
        this.lastBytesReceived = 0;
        this.lastStatsAt = 0;
        this.statsTimer = setInterval(() => this._pollStats(pc), 2000);
      };

      dc.onclose = () => {
        if (this.dc !== dc || this.manualClose) return;
        this.onStatus('error', '控制通道已断开');
        this._scheduleAutoReconnect(3000);
      };

      dc.onmessage = (event) => {
        if (this.dc !== dc) return;
        try {
          const msg = JSON.parse(event.data);
          if (msg.type === 'pong' && this.lastPingSentAt > 0) {
            this.lastRttMs = Math.round(performance.now() - this.lastPingSentAt);
            this.onStats?.({ rttMs: this.lastRttMs });
          }
          this.onMessage(msg);
        } catch (err) {
          console.warn('Invalid host message:', err);
        }
      };

      pc.oniceconnectionstatechange = () => {
        if (this.pc !== pc) return;
        const state = pc.iceConnectionState;
        if (state === 'connected' || state === 'completed') {
          clearTimeout(this.reconnectTimer);
          if (this.dc && this.dc.readyState === 'open') {
            this.onStatus('connected', '已连接');
          } else {
            this.onStatus('connecting', '媒体已连，等待控制通道...');
          }
          this.requestKeyframe();
        } else if (state === 'disconnected') {
          // Transient on mobile/Tailscale: give ICE 10s to self-recover before tearing down
          this.onStatus('connecting', '网络波动，正在恢复...');
          this._scheduleAutoReconnect(10000);
        } else if (state === 'failed') {
          this.onStatus('error', '连接断开 (failed)');
          this._scheduleAutoReconnect(2500);
        }
      };

      const offer = await pc.createOffer();
      await pc.setLocalDescription(offer);

      // Non-Trickle ICE: wait for local candidates to finish gathering
      await new Promise((resolve) => {
        if (pc.iceGatheringState === 'complete') return resolve();
        const done = () => {
          if (pc.iceGatheringState === 'complete') {
            pc.removeEventListener('icegatheringstatechange', done);
            resolve();
          }
        };
        pc.addEventListener('icegatheringstatechange', done);
        setTimeout(resolve, 3500);
      });

      const resp = await fetch(`/api/offer?token=${encodeURIComponent(this.token)}`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          sdp: pc.localDescription.sdp,
          type: 'offer',
        }),
      });

      if (!resp.ok) {
        const text = await resp.text();
        throw new Error(`信令失败 (${resp.status}): ${text}`);
      }

      const answer = await resp.json();
      await pc.setRemoteDescription(new RTCSessionDescription(answer));
    } catch (err) {
      this.onStatus('error', err.message || '连接失败');
      this._scheduleAutoReconnect();
    }
  }

  reconnect() {
    this.connect();
  }

  disconnect() {
    this.manualClose = true;
    clearTimeout(this.reconnectTimer);
    this._cleanupPeer();
    this.onStatus('idle', '已断开');
  }

  send(payload) {
    if (!this.dc || this.dc.readyState !== 'open') return false;
    this.dc.send(JSON.stringify(payload));
    return true;
  }

  listWindows() {
    return this.send({ type: 'list_windows' });
  }

  selectWindow(hwnd) {
    return this.send({ type: 'select_window', hwnd: Number(hwnd) });
  }

  mouseClick(u, v, button = 'left', double = false) {
    return this.send({ type: 'mouse_click', u, v, button, double });
  }

  mouseScroll(u, v, dx, dy) {
    return this.send({ type: 'mouse_scroll', u, v, dx: Math.round(dx), dy: Math.round(dy) });
  }

  inputText(text) {
    return this.send({ type: 'input_text', text });
  }

  keyCombo(keys) {
    return this.send({ type: 'key_combo', keys });
  }

  requestKeyframe() {
    return this.send({ type: 'request_keyframe' });
  }

  setQuality(maxEdge, fps, bitrate) {
    return this.send({
      type: 'set_quality',
      max_edge: maxEdge,
      fps,
      bitrate,
    });
  }

  submitFeedback(note, annotations) {
    return this.send({ type: 'submit_feedback', note, annotations });
  }

  async _pollStats(pc) {
    if (this.pc !== pc || !this.onStats) return;
    try {
      const report = await pc.getStats();
      let fps = null;
      let kbps = null;
      let packetsLost = null;
      report.forEach((stat) => {
        if (stat.type === 'inbound-rtp' && stat.kind === 'video') {
          if (typeof stat.framesPerSecond === 'number') {
            fps = Math.round(stat.framesPerSecond);
          }
          if (typeof stat.packetsLost === 'number') {
            packetsLost = stat.packetsLost;
          }
          if (typeof stat.bytesReceived === 'number') {
            const now = stat.timestamp || performance.now();
            if (this.lastStatsAt > 0 && now > this.lastStatsAt) {
              const dtSec = (now - this.lastStatsAt) / 1000;
              const deltaBytes = Math.max(0, stat.bytesReceived - this.lastBytesReceived);
              kbps = Math.round((deltaBytes * 8) / dtSec / 1000);
            }
            this.lastBytesReceived = stat.bytesReceived;
            this.lastStatsAt = now;
          }
        }
      });
      this.onStats({ rttMs: this.lastRttMs, fps, kbps, packetsLost });
    } catch (_) {}
  }

  _scheduleAutoReconnect(delayMs = 3000) {
    if (this.manualClose) return;
    clearTimeout(this.reconnectTimer);
    this.reconnectTimer = setTimeout(() => {
      if (!this.manualClose) {
        this.connect();
      }
    }, delayMs);
  }

  _cleanupPeer() {
    clearInterval(this.pingTimer);
    this.pingTimer = null;
    clearInterval(this.statsTimer);
    this.statsTimer = null;
    this.lastRttMs = null;
    if (this.dc) {
      this.dc.onopen = null;
      this.dc.onclose = null;
      this.dc.onmessage = null;
      try { this.dc.close(); } catch (_) {}
      this.dc = null;
    }
    if (this.pc) {
      this.pc.ontrack = null;
      this.pc.oniceconnectionstatechange = null;
      this.pc.onicegatheringstatechange = null;
      try { this.pc.close(); } catch (_) {}
      this.pc = null;
    }
  }
}
