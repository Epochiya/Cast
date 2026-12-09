<script>
  // Two live lanes, mic (raw) on top and Cast (processed) below, drawn as mirrored level
  // envelopes over the last ~8 s. Canvas + requestAnimationFrame; data arrives at ~30 Hz.
  let { history, running } = $props();
  let canvas;

  const FLOOR = -60;
  const LANES = [
    { key: 'in', label: 'Mic', color: [126, 134, 148] },
    { key: 'out', label: 'Cast', color: [45, 212, 191] },
  ];

  function level(db) {
    return Math.max(0, Math.min(1, (db - FLOOR) / -FLOOR));
  }

  function drawLane(ctx, buf, pos, top, height, width, [r, g, b]) {
    const n = buf.length;
    const mid = top + height / 2;
    const half = height / 2 - 2;
    // Guide line at -12 dBFS (where speech peaks should sit).
    const guide = level(-12) * half;
    ctx.strokeStyle = 'rgba(255,255,255,0.06)';
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(0, mid - guide);
    ctx.lineTo(width, mid - guide);
    ctx.moveTo(0, mid + guide);
    ctx.lineTo(width, mid + guide);
    ctx.stroke();

    ctx.beginPath();
    for (let i = 0; i < n; i++) {
      const x = (i / (n - 1)) * width;
      const y = mid - level(buf[(pos + i) % n]) * half;
      i === 0 ? ctx.moveTo(x, y) : ctx.lineTo(x, y);
    }
    for (let i = n - 1; i >= 0; i--) {
      const x = (i / (n - 1)) * width;
      ctx.lineTo(x, mid + level(buf[(pos + i) % n]) * half);
    }
    ctx.closePath();
    const grad = ctx.createLinearGradient(0, 0, width, 0);
    grad.addColorStop(0, `rgba(${r},${g},${b},0.05)`);
    grad.addColorStop(1, `rgba(${r},${g},${b},0.55)`);
    ctx.fillStyle = grad;
    ctx.fill();
  }

  $effect(() => {
    const ctx = canvas.getContext('2d');
    let raf = 0;
    const draw = () => {
      const dpr = window.devicePixelRatio || 1;
      const w = canvas.clientWidth;
      const h = canvas.clientHeight;
      if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
        canvas.width = Math.round(w * dpr);
        canvas.height = Math.round(h * dpr);
      }
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.clearRect(0, 0, w, h);
      const laneH = (h - 12) / 2;
      LANES.forEach((lane, i) => drawLane(ctx, history[lane.key], history.pos, i * (laneH + 12), laneH, w, lane.color));
      raf = requestAnimationFrame(draw);
    };
    draw();
    return () => cancelAnimationFrame(raf);
  });
</script>

<div class="meters" class:idle={!running}>
  <canvas bind:this={canvas} aria-label="Live levels: microphone above, Cast output below"></canvas>
  <span class="tag top">Mic</span>
  <span class="tag bottom">Cast</span>
</div>

<style>
  .meters {
    position: relative;
    flex: 1;
    min-height: 180px;
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    background: linear-gradient(180deg, var(--surface-2), var(--surface));
    overflow: hidden;
  }
  .meters.idle {
    opacity: 0.55;
  }
  canvas {
    position: absolute;
    inset: 10px 0;
    width: 100%;
    height: calc(100% - 20px);
  }
  .tag {
    position: absolute;
    left: 12px;
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--muted);
  }
  .tag.top {
    top: 10px;
  }
  .tag.bottom {
    top: calc(50% + 6px);
    color: var(--accent);
  }
</style>
