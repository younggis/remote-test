export class RtcClient {
  constructor({ videoEl, token, onStatus, onMessage }) {
    this.videoEl = videoEl;
    this.token = token;
    this.onStatus = onStatus;
    this.onMessage = onMessage;
    this.pc = null;
    this.dc = null;
    this.reconnectTimer = null;
    this.pingTimer = null;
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
        // Keep UDP/Tailscale/webrtc-rs ICE connection alive every 3s
        this.pingTimer = setInterval(() => {
          if (this.dc === dc && dc.readyState === 'open') {
            this.send({ type: 'ping' });
          }
        }, 3000);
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

  submitFeedback(note, annotations) {
    return this.send({ type: 'submit_feedback', note, annotations });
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
