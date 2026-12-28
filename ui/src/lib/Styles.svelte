<script>
  // Which styles the wheel shows. Their sound is edited on the Chain screen.
  import { tick } from 'svelte';
  import { LOOKS, READY, appLook, presetName, specId, styleIcon, summary } from './presets.js';
  import { own, isOwn } from './own.svelte.js';
  import Modal from './Modal.svelte';
  import Switch from './Switch.svelte';

  let { presetList, hasMyMic, profiles, onWheel, onNew, onEdit, onDelete, onScan, onClose } = $props();

  const MAX = 8;
  let problem = $state('');
  let busy = $state(false);
  let sure = $state(null); // the style whose Delete was clicked once

  let shown = $derived(own.wheel.filter((x) => x === 'my-mic' || presetList.some((p) => p.id === x)));
  const usedBy = (id) => (profiles?.apps ?? []).filter((r) => specId(r.preset) === id).map((r) => appLook(r.exe).name);

  async function run(work) {
    busy = true;
    problem = '';
    try {
      await work();
    } catch (e) {
      problem = String(e?.message ?? e);
    } finally {
      busy = false;
    }
  }
  const toggle = (x, on) => run(() => onWheel(on ? [...shown, x] : shown.filter((w) => w !== x)));
  async function remove(id) {
    if (sure !== id) return (sure = id);
    await run(() => onDelete(id));
    sure = null;
    await tick();
    document.getElementById('styles-title')?.focus();
  }
</script>

{#snippet item(x)}
  {@const on = shown.includes(x)}
  {@const apps = sure === x ? usedBy(x) : []}
  <div class="item">
    <svg aria-hidden="true" width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d={styleIcon(x)} /></svg>
    <span>
      {presetName(x)}
      <small aria-live="polite">
        {#if sure === x}{apps.length ? `${apps.join(' and ')} will switch to Podcast instead.` : "This can't be undone."}
        {:else if isOwn(x)}{summary(presetList.find((p) => p.id === x)?.params)}
        {:else if x === 'my-mic' && !hasMyMic}Scan your mic once to make this one.
        {:else}{LOOKS[x].blurb}{/if}
      </small>
    </span>
    {#if isOwn(x)}
      <button class="pill mini outline" onclick={() => onEdit(x)} aria-label="Edit {presetName(x)}">Edit</button>
      <button class="pill mini outline" disabled={busy} onclick={() => remove(x)} aria-label="{sure === x ? 'Delete for good:' : 'Delete'} {presetName(x)}">{sure === x ? 'Delete for good?' : 'Delete'}</button>
    {:else if x === 'my-mic' && !hasMyMic}
      <button class="pill mini outline" onclick={onScan}>Scan</button>
    {/if}
    <Switch {on} label="Show {presetName(x)} on the wheel" disabled={busy || (on ? shown.length === 1 : shown.length >= MAX)} onchange={(v) => toggle(x, v)} />
  </div>
{/snippet}

<Modal label="styles-title" onEscape={onClose}>
  <div class="dtop">
    <h2 id="styles-title" tabindex="-1" data-focus>Styles on your wheel</h2>
    <p class="small" aria-live="polite">{shown.length} of {MAX}. {shown.length >= MAX ? 'Take one off to add another.' : 'Switch on the ones you want to see.'}</p>
    {#if problem}<p class="notice bad" role="alert">{problem}</p>{/if}
  </div>
  <div class="dbody">
    <div class="group"><h3>Yours</h3>{#each ['my-mic', ...own.styles.map((s) => s.id)] as x (x)}{@render item(x)}{/each}</div>
    <div class="group"><h3>Ready-made</h3>{#each READY as x (x)}{@render item(x)}{/each}</div>
  </div>
  <div class="dfoot">
    <button class="pill outline" onclick={onNew}>New style</button>
    <button class="pill white" onclick={onClose}>Done</button>
  </div>
</Modal>

<style>
  .group {
    display: grid;
    gap: 6px;
  }
  h3 {
    margin: 0;
    font-size: 15px;
    font-weight: 600;
    color: var(--text-2);
  }
  .item {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 54px;
    padding: 4px 14px;
    border-radius: 16px;
    background: rgba(233, 218, 255, 0.1);
  }
  .item svg {
    flex: none;
  }
  .item > span {
    flex: 1;
    min-width: 0;
    display: grid;
    font-weight: 600;
    overflow-wrap: anywhere;
  }
  .item small {
    font-weight: 400;
  }
</style>
