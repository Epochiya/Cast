<script>
  import AbPlayer from './AbPlayer.svelte';

  let { report, onUse, onRescan, onBack } = $props();

  const fmt = (v, d = 0) => (v === null || v === undefined ? '–' : Number(v).toFixed(d));
  let g = $derived(report.grades);
  let cards = $derived(
    g
      ? [
          { name: 'Noise', grade: g.noise, detail: `voice ${fmt(report.snr_db)} dB above the room` },
          {
            name: 'Room',
            grade: g.room,
            detail: report.reverb_s !== null ? `~${fmt(report.reverb_s, 2)} s of echo` : 'not enough clear speech to tell',
          },
          { name: 'Tone', grade: g.tone, detail: report.tone ? 'compared with typical speech' : 'not judged (too noisy)' },
          {
            name: 'Level',
            grade: g.level,
            detail: report.clipping ? 'clipping!' : `peaks at ${fmt(report.speech_peak_dbfs)} dBFS`,
          },
          { name: 'Mic', grade: g.mic, detail: `reaches ${fmt(report.bandwidth_hz / 1000, 1)} kHz` },
        ]
      : [],
  );
</script>

<section class="results">
  {#if !report.speech_found}
    <div class="empty">
      <h1>No result yet</h1>
      {#each report.tips as tip}
        <p>{tip}</p>
      {/each}
      <div class="actions">
        <button class="btn primary" onclick={onRescan}>Scan again</button>
        <button class="btn ghost" onclick={onBack}>Back</button>
      </div>
    </div>
  {:else}
    <div class="top">
      <div class="overall" aria-label="Overall grade {g.overall}">
        <span class="label">Overall</span>
        <span class="letter grade-{g.overall}">{g.overall}</span>
      </div>
      <div class="cards">
        {#each cards as c (c.name)}
          <div class="gcard card">
            <div class="row">
              <span class="label">{c.name}</span>
              <span class="letter small grade-{c.grade ?? 'none'}">{c.grade ?? '–'}</span>
            </div>
            <div class="detail">{c.detail}</div>
          </div>
        {/each}
      </div>
    </div>

    <AbPlayer />

    <div class="cols">
      <div class="card list">
        <div class="label">What Cast did</div>
        <ul>
          {#each report.actions as a}
            <li>{a}</li>
          {/each}
        </ul>
      </div>
      <div class="card list">
        <div class="label">Tips</div>
        {#if report.tips.length}
          <ul>
            {#each report.tips as t}
              <li>{t}</li>
            {/each}
          </ul>
        {:else}
          <p class="muted">Nothing to fix by hand. Your setup is in good shape.</p>
        {/if}
      </div>
    </div>

    <div class="actions">
      <button class="btn primary" onclick={onUse}>Use these settings</button>
      <button class="btn" onclick={onRescan}>Scan again</button>
      <button class="btn ghost" onclick={onBack}>Back</button>
    </div>
  {/if}
</section>

<style>
  .results {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 16px;
    padding: 24px 28px;
    overflow: auto;
  }
  .top {
    display: grid;
    grid-template-columns: 160px 1fr;
    gap: 16px;
  }
  .overall {
    display: grid;
    place-items: center;
    align-content: center;
    gap: 4px;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--surface);
  }
  .letter {
    font-size: 72px;
    font-weight: 700;
    line-height: 1;
  }
  .letter.small {
    font-size: 26px;
  }
  .grade-A,
  .grade-B {
    color: var(--accent);
  }
  .grade-C {
    color: var(--text);
  }
  .grade-D {
    color: var(--warn);
  }
  .grade-F {
    color: var(--danger);
  }
  .grade-none {
    color: var(--muted);
  }
  .cards {
    display: grid;
    grid-template-columns: repeat(5, 1fr);
    gap: 10px;
  }
  .gcard {
    display: grid;
    gap: 8px;
    padding: 12px;
    align-content: start;
  }
  .row {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }
  .detail {
    color: var(--text-2);
    font-size: 12.5px;
  }
  .cols {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 16px;
  }
  .list {
    padding: 16px;
  }
  ul {
    margin: 10px 0 0;
    padding-left: 18px;
    display: grid;
    gap: 8px;
    color: var(--text-2);
  }
  .muted {
    color: var(--muted);
  }
  .actions {
    display: flex;
    gap: 10px;
  }
  .empty {
    max-width: 560px;
    margin: auto;
    text-align: center;
    display: grid;
    gap: 12px;
    justify-items: center;
  }
  .empty p {
    color: var(--text-2);
  }
  @media (max-width: 900px) {
    .cards {
      grid-template-columns: repeat(3, 1fr);
    }
    .cols {
      grid-template-columns: 1fr;
    }
  }
</style>
