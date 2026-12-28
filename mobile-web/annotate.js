export class BugAnnotator {
  constructor({ overlayEl, canvasEl, videoEl, noteEl, onSubmit }) {
    this.overlayEl = overlayEl;
    this.canvasEl = canvasEl;
    this.videoEl = videoEl;
    this.noteEl = noteEl;
    this.onSubmit = onSubmit;
    this.ctx = canvasEl.getContext('2d');

    this.snapshotCanvas = document.createElement('canvas');
    this.boxes = []; // normalized { type: 'rect', u, v, w, h }
    this.drawing = false;
    this.startPt = null;
    this.currentPt = null;

    this._bindCanvas();
  }

  open() {
    const vw = this.videoEl.videoWidth;
    const vh = this.videoEl.videoHeight;
    if (!vw || !vh) {
      return false;
    }

    this.snapshotCanvas.width = vw;
    this.snapshotCanvas.height = vh;
    const sctx = this.snapshotCanvas.getContext('2d');
    sctx.drawImage(this.videoEl, 0, 0, vw, vh);

    this.canvasEl.width = vw;
    this.canvasEl.height = vh;
    this.boxes = [];
    this.noteEl.value = '';
    this.overlayEl.classList.remove('hidden');
    this._redraw();
    return true;
  }

  close() {
    this.overlayEl.classList.add('hidden');
  }

  undo() {
    this.boxes.pop();
    this._redraw();
  }

  clear() {
    this.boxes = [];
    this._redraw();
  }

  submit() {
    const note = this.noteEl.value.trim();
    if (!note && this.boxes.length === 0) {
      return false;
    }
    this.onSubmit(note || '(仅红框标注)', [...this.boxes]);
    this.close();
    return true;
  }

  _clientToCanvasNorm(clientX, clientY) {
    const rect = this.canvasEl.getBoundingClientRect();
    const u = Math.min(1, Math.max(0, (clientX - rect.left) / rect.width));
    const v = Math.min(1, Math.max(0, (clientY - rect.top) / rect.height));
    return { u, v };
  }

  _redraw() {
    const { width, height } = this.canvasEl;
    const ctx = this.ctx;
    ctx.clearRect(0, 0, width, height);
    ctx.drawImage(this.snapshotCanvas, 0, 0, width, height);

    const strokeW = Math.max(3, Math.round(Math.max(width, height) / 320));
    ctx.lineWidth = strokeW;
    ctx.strokeStyle = '#ff2d55';
    ctx.fillStyle = 'rgba(255, 45, 85, 0.14)';

    const drawBox = (b) => {
      const x = b.u * width;
      const y = b.v * height;
      const w = b.w * width;
      const h = b.h * height;
      ctx.fillRect(x, y, w, h);
      ctx.strokeRect(x, y, w, h);
    };

    for (const b of this.boxes) {
      drawBox(b);
    }

    if (this.drawing && this.startPt && this.currentPt) {
      const u = Math.min(this.startPt.u, this.currentPt.u);
      const v = Math.min(this.startPt.v, this.currentPt.v);
      const w = Math.abs(this.currentPt.u - this.startPt.u);
      const h = Math.abs(this.currentPt.v - this.startPt.v);
      drawBox({ u, v, w, h });
    }
  }

  _bindCanvas() {
    const c = this.canvasEl;
    c.addEventListener('pointerdown', (e) => {
      c.setPointerCapture(e.pointerId);
      this.drawing = true;
      this.startPt = this._clientToCanvasNorm(e.clientX, e.clientY);
      this.currentPt = this.startPt;
      this._redraw();
    });

    c.addEventListener('pointermove', (e) => {
      if (!this.drawing) return;
      this.currentPt = this._clientToCanvasNorm(e.clientX, e.clientY);
      this._redraw();
    });

    const finish = () => {
      if (!this.drawing || !this.startPt || !this.currentPt) return;
      this.drawing = false;
      const u = Math.min(this.startPt.u, this.currentPt.u);
      const v = Math.min(this.startPt.v, this.currentPt.v);
      const w = Math.abs(this.currentPt.u - this.startPt.u);
      const h = Math.abs(this.currentPt.v - this.startPt.v);
      if (w >= 0.01 && h >= 0.01) {
        this.boxes.push({ type: 'rect', u, v, w, h });
      }
      this.startPt = null;
      this.currentPt = null;
      this._redraw();
    };

    c.addEventListener('pointerup', finish);
    c.addEventListener('pointercancel', finish);
  }
}
