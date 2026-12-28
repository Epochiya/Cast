<script>
  // Asks for agreement to the terms before Cast opens the mic (the check itself is in terms.rs), and
  // shows both texts. `read` opens just one of them, for Settings.
  import { tick, untrack } from 'svelte';
  import terms from '../../../TERMS.md?raw';
  import privacy from '../../../PRIVACY.md?raw';
  import Modal from './Modal.svelte';

  let { updated = false, read = null, busy = false, error = '', onAgree, onQuit, onClose } = $props();
  let page = $state(untrack(() => read));
  let agreed = $state(false);

  const DOCS = { terms: ['Terms of Use', terms], privacy: ['Privacy Policy', privacy] };
  const POINTS = [
    ['M4 5h16v11H4zM9 20h6M12 16v4', 'The Cast app processes your voice on this PC. It never uploads it, and never saves recordings of it.'],
    ['M12 12a4 4 0 100-8 4 4 0 000 8M5 20c0-4 3-6 7-6s7 2 7 6', 'Cast has no account, no ads and no tracking.'],
    ['M12 3a9 9 0 100 18 9 9 0 000-18M3 12h18M12 3c5 5 5 13 0 18M12 3c-5 5-5 13 0 18', 'Cast itself goes online only if you turn on update checks or click Install VB-CABLE.'],
    ['M4 5h16v14H4zM4 9h16', 'Microsoft WebView2 draws this window. It connects to Microsoft and may send its own diagnostic data.'],
  ];

  /** The little Markdown these two files use: "## " headings, "- " lists, paragraphs, **bold**, `code`
      and links, which are written out because this window opens no web pages. */
  function blocks(text) {
    const spans = (t) =>
      t
        .replace(/\s*\n\s*/g, ' ')
        .replace(/\[([^\]]+)\]\(([^)]+)\)/g, '$1 ($2)')
        .replace(/`/g, '')
        .split('**')
        .map((s, i) => ({ s, bold: i % 2 === 1 }));
    return text
      .replace(/\r/g, '')
      .split(/\n{2,}/)
      .filter((b) => b.trim() && !b.startsWith('# '))
      .map((b) =>
        b.startsWith('## ')
          ? { h: b.slice(3).trim() }
          : b.startsWith('- ')
            ? { li: b.slice(2).split(/\n- /).map(spans) }
            : { p: spans(b.trim()) },
      );
  }
  let doc = $derived(page && { title: DOCS[page][0], blocks: blocks(DOCS[page][1]) });

  async function back() {
    if (read) return onClose();
    const from = page;
    page = null;
    await tick();
    document.querySelector(`[data-read=${from}]`)?.focus();
  }
  async function open(which) {
    page = which;
    await tick();
    document.getElementById('terms-title')?.focus();
  }
</script>

{#snippet text(spans)}{#each spans as x, i (i)}{#if x.bold}<b>{x.s}</b>{:else}{x.s}{/if}{/each}{/snippet}

<Modal label="terms-title" reader={!!page} onEscape={() => page && back()}>
  {#if doc}
    <div class="dtop"><h2 id="terms-title" tabindex="-1" data-focus>{doc.title}</h2></div>
    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
    <div class="dbody doc" role="region" aria-labelledby="terms-title" tabindex="0">
      {#each doc.blocks as b, i (i)}
        {#if b.h}<h3>{b.h}</h3>
        {:else if b.li}<ul>{#each b.li as item, k (k)}<li>{@render text(item)}</li>{/each}</ul>
        {:else}<p>{@render text(b.p)}</p>{/if}
      {/each}
    </div>
    <div class="dfoot"><button class="pill white" onclick={back}>{read ? 'Close' : 'Back'}</button></div>
  {:else}
    <div class="dtop">
      <h2 id="terms-title" tabindex="-1" data-focus>{updated ? 'The terms have changed' : 'Before Cast opens your mic'}</h2>
      <p class="lead">{updated ? 'You agreed to an older version. Cast stays off until you agree to this one. The short version:' : 'Cast stays off until you agree. The short version:'}</p>
    </div>
    <div class="dbody">
      <ul class="points">
        {#each POINTS as [icon, words] (words)}
          <li>
            <svg aria-hidden="true" width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d={icon} /></svg>
            <span>{words}</span>
          </li>
        {/each}
      </ul>
      <div class="links">
        <button class="link" data-read="terms" onclick={() => open('terms')}>Read the Terms of Use</button>
        <button class="link" data-read="privacy" onclick={() => open('privacy')}>Read the Privacy Policy</button>
      </div>
      <label class="agree"><input type="checkbox" bind:checked={agreed} /><span>I agree to the {updated ? 'new ' : ''}Terms of Use and have read the Privacy Policy</span></label>
      {#if error}<p class="notice bad" role="alert">{error}</p>{/if}
    </div>
    <div class="dfoot">
      <button class="pill outline" onclick={onQuit}>Quit Cast</button>
      <button class="pill white" disabled={!agreed || busy} onclick={onAgree}>Agree and continue</button>
    </div>
  {/if}
</Modal>

<style>
  .lead {
    color: var(--text-2);
  }
  .points,
  .doc ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .points {
    display: grid;
    gap: 12px;
  }
  .points li {
    display: grid;
    grid-template-columns: 22px 1fr;
    gap: 14px;
  }
  .points svg {
    margin-top: 1px;
    color: #cdb0ff;
  }
  .links {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 24px;
  }
  .link {
    min-height: 32px;
    padding: 0;
    border: 0;
    border-radius: 6px;
    background: none;
    color: #e4d4ff;
    font-weight: 600;
    text-decoration: underline;
    text-underline-offset: 4px;
  }
  .link:hover {
    color: #fff;
    text-decoration-thickness: 2px;
  }
  .agree {
    display: flex;
    align-items: center;
    gap: 14px;
    min-height: 56px;
    padding: 12px 16px;
    border: 1px solid rgba(255, 255, 255, 0.5);
    border-radius: 16px;
    background: rgba(12, 6, 22, 0.55);
    font-weight: 600;
    cursor: pointer;
  }
  .agree:hover {
    border-color: #fff;
  }
  .agree input {
    flex: none;
    appearance: none;
    display: grid;
    place-items: center;
    width: 26px;
    height: 26px;
    margin: 0;
    border: 2px solid #fff;
    border-radius: 8px;
    cursor: pointer;
  }
  .agree input:checked {
    background: #fff;
  }
  .agree input:checked::after {
    content: '';
    width: 13px;
    height: 7px;
    border: solid var(--ink);
    border-width: 0 0 3px 3px;
    transform: translateY(-2px) rotate(-45deg);
  }
  .doc {
    gap: 10px;
    font-size: 16px;
    line-height: 1.6;
    user-select: text;
  }
  .doc:focus-visible {
    outline-offset: -4px;
    border-radius: 14px;
  }
  .doc h3 {
    margin: 14px 0 -4px;
    font-size: 18px;
    font-weight: 600;
  }
  .doc p,
  .doc li {
    max-width: 66ch;
    overflow-wrap: anywhere;
  }
  .doc ul {
    display: grid;
    gap: 8px;
    padding-left: 20px;
    list-style: disc;
  }
  @media (forced-colors: active) {
    .agree input:checked::after {
      border-color: CanvasText;
    }
  }
</style>
