<script>
  // The top of the Chain screen: which style is being changed, its name and icon, Save and Undo.
  import { untrack } from 'svelte';
  import { ICONS, presetName, styleIcon } from './presets.js';
  import { own, isOwn } from './own.svelte.js';

  /** fresh: a new style is being made from the sound that is on now; a string is a name for it. */
  let { styleId, changed, fresh, onSave, onUndo, onNew } = $props();

  let saved = $derived(own.styles.find((s) => s.id === styleId));
  // A ready-made style is never altered: its changes become a new style.
  let making = $derived(fresh || (changed && !isOwn(styleId)));
  let name = $state('');
  let icon = $state('star');
  let picking = $state(false);
  let problem = $state('');
  let busy = $state(false);
  let field = $state();

  function fill() {
    name = making ? (typeof fresh === 'string' ? fresh : '') : (saved?.name ?? '');
    icon = making ? 'star' : saved && ICONS[saved.icon] ? saved.icon : 'star';
    picking = false;
    problem = '';
  }
  $effect(() => {
    void [styleId, making, saved, fresh];
    untrack(fill);
  });
  $effect(() => {
    if (fresh) field?.focus();
  });
  let dirty = $derived(making || changed || (!!saved && (name.trim() !== saved.name || icon !== saved.icon)));

  async function save(e) {
    e.preventDefault();
    if (!name.trim()) {
      problem = 'Give your style a name first.';
      return field.focus();
    }
    busy = true;
    problem = '';
    try {
      await onSave({ id: making ? null : styleId, name, icon });
    } catch (err) {
      problem = String(err?.message ?? err);
    } finally {
      busy = false;
    }
  }
  function undo() {
    fill();
    onUndo();
  }
</script>

{#snippet glyph(d)}<svg aria-hidden="true" width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path {d} /></svg>{/snippet}

<form class="card in" onsubmit={save} aria-label="Style">
  <div class="main">
    {#if making || saved}
      <button class="icon" type="button" aria-expanded={picking} aria-label="Change the icon" onclick={() => (picking = !picking)}>{@render glyph(ICONS[icon])}</button>
      <input class="input" bind:this={field} bind:value={name} oninput={() => (problem = '')} maxlength="20" autocomplete="off" spellcheck="false" aria-label="Style name" placeholder="Name your style" />
    {:else}
      <span class="icon">{@render glyph(styleIcon(styleId))}</span>
      <b>{presetName(styleId)}</b>
    {/if}
    <span class="small what">
      {#if typeof fresh === 'string'}From your scan. Shape it below.
      {:else if fresh}A copy of what you hear now. Shape it below.
      {:else if making}Your changes to {presetName(styleId)}. Saving makes a new style.
      {:else if dirty}Changed, not saved
      {:else if saved}Your style
      {:else}Change anything below to make your own version.{/if}
    </span>
    {#if dirty}
      <button class="pill outline" type="button" onclick={undo}>{fresh && !changed ? 'Cancel' : 'Undo'}</button>
      {#if !making && changed}<button class="pill outline" type="button" onclick={onNew}>Save as new</button>{/if}
      <button class="pill white" disabled={busy}>{making ? 'Save as a new style' : `Save changes to "${saved.name}"`}</button>
    {:else}
      <button class="pill outline" type="button" onclick={onNew}>New style</button>
    {/if}
  </div>
  {#if picking}
    <fieldset>
      <legend class="sr">Icon</legend>
      {#each Object.entries(ICONS) as [k, d] (k)}
        <label>{@render glyph(d)}<input type="radio" name="icon" value={k} bind:group={icon} aria-label={k} /></label>
      {/each}
    </fieldset>
  {/if}
  {#if problem}<p class="notice bad" role="alert">{problem}</p>{/if}
</form>

<style>
  form {
    display: grid;
    gap: 12px;
    padding: 14px 18px;
  }
  .main {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px 12px;
  }
  .icon,
  fieldset label {
    position: relative;
    flex: none;
    display: grid;
    place-items: center;
    width: 46px;
    height: 46px;
    padding: 0;
    border: 1px solid rgba(255, 255, 255, 0.4);
    border-radius: 50%;
    background: rgba(20, 4, 56, 0.55);
  }
  button.icon:hover {
    border-color: #fff;
  }
  b {
    font-size: 18px;
  }
  .input {
    flex: 0 1 230px;
    width: auto;
    min-width: 150px;
    border-color: rgba(255, 255, 255, 0.45);
    font-size: 17px;
    font-weight: 600;
  }
  .what {
    flex: 1 1 170px;
  }
  fieldset {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin: 0;
    padding: 0;
    border: 0;
  }
  fieldset input {
    position: absolute;
    inset: 0;
    margin: 0;
    opacity: 0;
    cursor: pointer;
  }
  fieldset label:has(:checked) {
    background: #fff;
    color: #5a1fc7;
  }
  fieldset label:has(:focus-visible) {
    outline: 2px solid #fff;
    outline-offset: 2px;
  }
</style>
