<script>
  // The last seconds of sound as bars: the raw mic in grey, Cast's output in violet over it.
  // Drawn only while there is something moving and the window is visible.
  let { wave, running, bypass, muted } = $props();
  let canvas;
  const STEP = 7;
  const PER_SEC = 15;

  function draw(now) {
    const w = canvas.clientWidth;
    const h = canvas.clientHeight;
    if (!w) return;
    const dpr = Math.min(2, window.devicePixelRatio || 1);
    if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
      canvas.width = Math.round(w * dpr);
      canvas.height = Math.round(h * dpr);
    }
    const g = canvas.getContext('2d');
    g.setTransform(dpr, 0, 0, dpr, 0, 0);
    g.clearRect(0, 0, w, h);
    const size = wave.in.length;
    const slide = running ? Math.min(1, ((now - wave.at) / 1000) * PER_SEC) * STEP : 0;
    const bars = (list, color) => {
      g.fillStyle = color;
      g.beginPath();
      for (let i = 0; i < size; i++) {
        const x = w - i * STEP - slide;
        if (x < -4) break;
        const k = wave.n - 1 - i;
        const len = Math.max(3, (k < 0 ? 0 : list[k % size]) * Math.min(h, 190) * 0.94);
        g.roundRect(x, (h - len) / 2, 4, len, 2);
      }
      g.fill();
    };
    const clean = running && !bypass;
    bars(wave.in, clean ? 'rgba(255,255,255,.2)' : running ? '#d9ccec' : 'rgba(255,255,255,.2)');
    if (clean && !muted) bars(wave.out, '#ad78ff');
  }

  $effect(() => {
    void [running, bypass, muted]; // `running` is only read inside frame(), which $effect does not track
    let raf = 0;
    const frame = (t) => {
      draw(t);
      if (running) raf = requestAnimationFrame(frame);
    };
    raf = requestAnimationFrame(frame);
    const ro = new ResizeObserver(() => draw(performance.now()));
    ro.observe(canvas);
    return () => {
      cancelAnimationFrame(raf);
      ro.disconnect();
    };
  });
</script>

<canvas bind:this={canvas} aria-label="Live waveform: the raw mic in grey, the cleaned voice in violet"></canvas>

<style>
  canvas {
    position: absolute;
    inset: 0;
    display: block;
    width: 100%;
    height: 100%;
  }
</style>
