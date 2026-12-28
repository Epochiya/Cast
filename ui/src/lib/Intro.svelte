<script>
  // The first-launch opening, over Home. App.svelte decides when it plays; opening.rs keeps the mic closed.
  import { onMount } from 'svelte';
  import { playIntro } from './intro.js';

  /** onReady gets the running opening (or null if it can't play here). */
  let { onReady, onEnd, onQuiet } = $props();
  let box, cv;
  let play = $state.raw(null);
  let muted = $state(false);
  let landed = $state(false);

  onMount(() => {
    box.focus({ preventScroll: true });
    // Two frames later, so the dark cover is on screen while the graphics card gets ready.
    let raf = requestAnimationFrame(() => (raf = requestAnimationFrame(() => {
      play = playIntro({ box, cv, ring: document.getElementById('live-ring'), onLand: () => (landed = true), onEnd, onQuiet });
      onReady(play);
      if (!play) {
        onQuiet();
        onEnd();
      }
    })));
    return () => cancelAnimationFrame(raf);
  });
  function mute() {
    muted = !muted;
    play.mute(muted);
  }
</script>

<div class="opening" bind:this={box} tabindex="-1" role="dialog" aria-label="Cast's opening">
  <canvas bind:this={cv} aria-hidden="true"></canvas>
  {#if play && !landed}
    <div class="ctl">
      <button class="pill outline" aria-pressed={muted} onclick={mute}>{muted ? 'Unmute' : 'Mute'}</button>
      <button class="pill outline" onclick={() => play.skip()}>Skip</button>
    </div>
  {/if}
</div>

<style>
  .opening {
    position: fixed;
    inset: 0;
    z-index: 50;
    overflow: hidden;
    background: #040108;
    outline: none;
  }
  canvas {
    position: absolute;
    inset: 0;
    display: block;
    width: 100%;
    height: 100%;
  }
  .ctl {
    position: absolute;
    top: 24px;
    right: 24px;
    display: flex;
    gap: 10px;
  }
  .ctl .pill {
    background: rgba(8, 3, 16, 0.6);
  }
</style>
