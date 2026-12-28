<script>
  import { onMount } from 'svelte';
  import * as api from './api.js';
  import ScanResult from './ScanResult.svelte';

  let { input, output, base, running, onStopEngine, onSave, onTune, onHome } = $props();

  let info = $state(null);
  let phase = $state('idle'); // idle | starting | quiet | reading | analyzing | listening | done | error
  let left = $state(0);
  let heard = $state({ done: 0, of: 1 }); // versions the AI has rated
  let error = $state('');
  let report = $state(null);
  let bars = $state([]); // how loud the clip is over time

  let busy = $derived(['starting', 'quiet', 'reading', 'analyzing', 'listening'].includes(phase));
  let quiet = $derived(info?.silence_secs ?? 8);
  let speech = $derived(info?.speech_secs ?? 18);
  let ring = $derived(
    phase === 'quiet' ? left / quiet : phase === 'reading' ? left / speech : phase === 'analyzing' ? 1 : phase === 'listening' ? 1 - heard.done / heard.of : 0,
  );
  let text = $derived(
    {
      idle: {
        head: ['Half a minute and Cast', 'knows', 'your mic'],
        body: `${Math.round(quiet)} seconds of silence to learn the room, then ${Math.round(speech)} of you reading. Then you choose how you want to sound.`,
      },
      starting: { head: ['Getting', 'ready.', 'Stay quiet for a moment'], body: 'Opening your microphone.' },
      quiet: {
        head: ['Stay', 'quiet.', 'Cast is learning the room'],
        body: "Don't type and don't talk. Leave the fan running if it normally runs.",
      },
      reading: { head: ['Now', 'read', 'this out loud'], body: info?.script ?? '' },
      analyzing: { head: ['Listening', 'back', 'to what it heard'], body: 'Finding your voice, the noise, the tone and the room.' },
      listening: { head: ['An AI is', 'listening', 'to your voice'], body: `It rates different versions of your recording and keeps the settings that sound best. ${heard.done} of ${heard.of} done. All on this PC.` },
      error: { head: ['The scan', "didn't", 'work'], body: error },
    }[phase],
  );

  onMount(() => {
    api.scanInfo().then((i) => (info = i));
    const offs = [
      api.on('scan-progress', (p) => {
        if (!busy) return;
        phase = p.phase;
        left = p.left ?? 0;
        if (p.phase === 'listening') heard = p;
      }),
      api.on('preview-clip', (b) => (bars = b)),
      api.on('scan-done', (d) => {
        if (!busy) return;
        report = d.report;
        error = d.error ?? 'The scan failed.';
        phase = d.report ? 'done' : 'error';
      }),
    ];
    return () => {
      offs.forEach((off) => off());
      if (busy) api.scanCancel().catch(() => {});
      api.previewClear().catch(() => {}); // the recordings don't outlive this screen
    };
  });

  async function start() {
    phase = 'starting';
    report = null;
    try {
      if (running) await onStopEngine(); // the scan needs the mic to itself
      await api.scan(input, base);
    } catch (e) {
      error = String(e);
      phase = 'error';
    }
  }
  function cancel() {
    phase = 'idle';
    api.scanCancel().catch(() => {});
  }
</script>

<div class="page">
  {#if phase !== 'done' || !report.speech_found}<h1 class="in">Mic scan</h1>{/if}

  {#if phase !== 'done'}
    <section class="hero run in" style="--d: 0.08s">
      <div class="dial">
        <svg aria-hidden="true" width="260" height="260" viewBox="0 0 260 260" fill="none">
          <circle cx="130" cy="130" r="116" stroke="rgba(255,255,255,.2)" stroke-width="13" />
          <circle class="ring" cx="130" cy="130" r="116" stroke="#fff" stroke-width="13" stroke-linecap="round" pathLength="100" stroke-dasharray="100 100" stroke-dashoffset={100 - 100 * ring} style:opacity={ring > 0 ? 1 : 0} transform="rotate(-90 130 130)" />
        </svg>
        <div class="count">
          {#if phase === 'quiet' || phase === 'reading'}
            <b class="num">{Math.ceil(left)}</b><span>{phase === 'quiet' ? 'stay quiet' : 'keep reading'}</span>
          {:else if phase === 'idle' || phase === 'error'}
            <b class="num">{Math.round(quiet + speech)}</b><span>seconds</span>
          {:else}
            <span>{phase === 'analyzing' || phase === 'listening' ? 'almost there' : 'one moment'}</span>
          {/if}
        </div>
      </div>
      <div class="copy" aria-live="polite">
        <h2>{text.head[0]} <em>{text.head[1]}</em> {text.head[2]}</h2>
        <p class:script={phase === 'reading'}>{text.body}</p>
        {#if phase === 'reading'}<p class="small">Type a few words on your keyboard while you read, so the AI learns what isn't you.</p>{/if}
        {#if busy}
          <button class="pill outline lift" onclick={cancel}>Cancel</button>
        {:else}
          <button class="pill white lift" onclick={start}>{phase === 'error' ? 'Try again' : 'Start scan'}</button>
          {#if running}<p class="small">Cast switches off for the scan, and back on when you leave this screen.</p>{/if}
        {/if}
      </div>
    </section>
  {:else if !report.speech_found}
    <section class="hero run in">
      <div class="copy">
        <h2>Cast heard <em>too little</em> of your voice</h2>
        {#each report.tips as tip (tip)}<p>{tip}</p>{/each}
        <button class="pill white lift" onclick={start}>Scan again</button>
      </div>
    </section>
  {:else}
    <ScanResult {report} {input} {output} {bars} onRecord={() => running && onStopEngine()} {onTune} {onHome} onSave={(s) => onSave(s, report)} onAgain={start} />
  {/if}
</div>

<style>
  .run {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: center;
    gap: 36px 56px;
    min-height: 520px;
    padding: 40px 36px;
  }
  .dial {
    position: relative;
    flex: none;
    width: 260px;
    height: 260px;
  }
  .ring {
    transition: stroke-dashoffset 0.25s linear;
  }
  .count {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    color: #ebe0ff;
  }
  .count b {
    font-size: 84px;
    line-height: 1;
    font-weight: 600;
    letter-spacing: -0.04em;
    color: #fff;
  }
  .copy {
    flex: 1 1 300px;
    max-width: 560px;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 16px;
  }
  .copy h2 {
    font-size: 40px;
    line-height: 1.12;
    letter-spacing: -0.03em;
    text-wrap: balance;
  }
  .copy p {
    line-height: 1.5;
    color: #f3ebff;
  }
  .copy p:not(.small) {
    font-size: 17px;
  }
  .copy p.script {
    font-size: 22px;
  }
</style>
