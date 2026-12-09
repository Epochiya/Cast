<script>
  import { onMount } from 'svelte';
  import * as api from './api.js';
  import Ring from './Ring.svelte';

  let { info, input, base, onDone, onBack } = $props();

  let phase = $state('starting'); // starting | quiet | reading | analyzing | error
  let left = $state(0);
  let error = $state('');

  let total = $derived(info ? info.silence_secs + info.speech_secs : 26);
  let fraction = $derived(
    phase === 'quiet'
      ? (info.silence_secs - left) / total
      : phase === 'reading'
        ? (total - left) / total
        : phase === 'analyzing'
          ? 1
          : 0,
  );

  onMount(() => {
    const offProgress = api.on('scan-progress', (p) => {
      phase = p.phase;
      left = p.left ?? 0;
    });
    const offDone = api.on('scan-done', (d) => {
      if (d.report) onDone(d.report);
      else {
        phase = 'error';
        error = d.error ?? 'The scan failed.';
      }
    });
    api.scan(input, base).catch((e) => {
      phase = 'error';
      error = String(e);
    });
    return () => {
      offProgress();
      offDone();
    };
  });
</script>

<section class="scan">
  <div class="steps" aria-hidden="true">
    <span class:active={phase === 'quiet' || phase === 'starting'}>1 · Quiet</span>
    <span class:active={phase === 'reading'}>2 · Read aloud</span>
    <span class:active={phase === 'analyzing'}>3 · Results</span>
  </div>

  {#if phase === 'error'}
    <div class="center">
      <h1>The scan couldn't run</h1>
      <div class="banner" role="alert">{error}</div>
      <button class="btn" onclick={onBack}>Back</button>
    </div>
  {:else if phase === 'reading'}
    <div class="reading">
      <Ring {fraction} size={120} stroke={8}>
        <span class="count num">{Math.ceil(left)}</span>
      </Ring>
      <div>
        <div class="label">Read this aloud, at your normal distance and voice</div>
        <p class="script">{info?.script}</p>
      </div>
    </div>
  {:else}
    <div class="center">
      <Ring {fraction}>
        {#if phase === 'quiet'}
          <div>
            <div class="count num">{Math.ceil(left)}</div>
            <div class="muted">seconds</div>
          </div>
        {:else}
          <div class="muted">{phase === 'analyzing' ? 'Listening back…' : 'Getting ready…'}</div>
        {/if}
      </Ring>
      <h1>{phase === 'analyzing' ? 'Working out what your mic needs' : 'Stay quiet for a moment'}</h1>
      <p class="muted">
        {phase === 'analyzing'
          ? 'Noise, hum, level, tone and room, from what it just heard.'
          : 'Cast is listening to your room. Keep any usual background noise going (fan, PC).'}
      </p>
    </div>
  {/if}
</section>

<style>
  .scan {
    flex: 1;
    display: flex;
    flex-direction: column;
    padding: 24px 32px 32px;
    gap: 24px;
  }
  .steps {
    display: flex;
    gap: 24px;
    color: var(--muted);
    font-weight: 600;
  }
  .steps .active {
    color: var(--accent);
  }
  .center {
    flex: 1;
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 16px;
    text-align: center;
  }
  h1 {
    margin: 8px 0 0;
    font-size: 26px;
    letter-spacing: -0.01em;
  }
  .muted {
    color: var(--muted);
    margin: 0;
  }
  .count {
    font-size: 56px;
    font-weight: 600;
    line-height: 1;
  }
  .reading {
    flex: 1;
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 32px;
    align-items: center;
    max-width: 900px;
    margin: 0 auto;
  }
  .reading .count {
    font-size: 36px;
  }
  .script {
    margin: 12px 0 0;
    font-size: 28px;
    line-height: 1.5;
    font-weight: 500;
    color: var(--text);
    user-select: text;
  }
</style>
