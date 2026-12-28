<script>
  import Digits from './Digits.svelte';
  /** value: number or null when there is nothing to show; points: its recent history. */
  let { label, value, unit, points = [], hot = false, delay = '0s' } = $props();

  let line = $derived.by(() => {
    if (points.length < 2) return 'M1 13h60';
    const lo = Math.min(...points);
    const span = Math.max(4, Math.max(...points) - lo); // small wobbles stay small
    return points
      .map((v, i) => `${i ? 'L' : 'M'}${(1 + (i / (points.length - 1)) * 60).toFixed(1)} ${(23 - ((v - lo) / span) * 20).toFixed(1)}`)
      .join('');
  });
  let text = $derived(value == null ? '--' : String(Math.round(value)).replace('-', '−'));
</script>

<section class="in" class:hot aria-label="{label}: {value == null ? 'no reading' : `${Math.round(value)} ${unit}`}" style:--d={delay}>
  <div class="top">
    <span>{label}</span>
    <svg aria-hidden="true" width="62" height="26" viewBox="0 0 62 26" fill="none" stroke={hot ? '#fff' : '#c9a6ff'} stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d={line} /></svg>
  </div>
  <div class="value" aria-hidden="true"><Digits value={text} /><span>{unit}</span></div>
</section>

<style>
  section {
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    gap: 12px;
    min-height: 112px;
    padding: 16px 18px;
    border-radius: 22px;
    background: var(--card);
    border: 1px solid var(--line);
  }
  .hot {
    background: var(--violet-hero);
  }
  .top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    font-weight: 600;
  }
  .value {
    display: flex;
    align-items: baseline;
    gap: 6px;
    font-size: 36px;
    font-weight: 600;
  }
  .value > span {
    font-size: 15px;
    font-weight: 400;
    color: var(--text-2);
  }
</style>
