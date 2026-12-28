<script>
  // Two clicks to give an app its own style: which app (from the ones that are open), which style.
  import { onMount, tick, untrack } from 'svelte';
  import * as api from './api.js';
  import { ICONS, LOOKS, READY, appLook, presetName, rememberApp, specId, styleIcon } from './presets.js';
  import { own } from './own.svelte.js';
  import Modal from './Modal.svelte';

  /** exe: the app to change; null = add one. */
  let { exe = null, profiles, hasMyMic, onProfiles, onClose } = $props();

  let app = $state(untrack(() => exe)); // the app being given a style
  let open = $state(null);
  let problem = $state('');
  let busy = $state(false);

  const same = (a, b) => a.toLowerCase() === b.toLowerCase();
  let rule = $derived(app && profiles.apps.find((r) => same(r.exe, app)));
  let current = $derived(rule && specId(rule.preset));
  let free = $derived((open ?? []).filter((a) => !profiles.apps.some((r) => same(r.exe, a.exe))));
  let groups = $derived([
    ['Yours', [...(hasMyMic ? ['my-mic'] : []), ...own.styles.map((s) => s.id)]],
    ['Ready-made', READY],
    ['No Cast', ['off']],
  ]);

  // An app opened while this is on screen shows up by itself.
  onMount(() => {
    const look = () => app || api.listApps().then((a) => (open = a)).catch((e) => (problem = String(e)));
    look();
    const timer = setInterval(look, 2000);
    return () => clearInterval(timer);
  });

  async function choose(a) {
    rememberApp(a.exe, a.name);
    app = a.exe;
    problem = '';
    await tick();
    document.getElementById('app-title')?.focus();
  }
  async function run(work) {
    busy = true;
    problem = '';
    try {
      onProfiles(await work());
      onClose();
    } catch (e) {
      problem = String(e);
    } finally {
      busy = false;
    }
  }
  const setStyle = (id) =>
    run(async () => {
      const p = await api.setAppRule(app, id);
      return p.auto ? p : api.setAuto(true);
    });
</script>

<Modal label="app-title" onEscape={onClose}>
  <div class="dtop">
    <h2 id="app-title" tabindex="-1" data-focus>{app ? `Which style for ${appLook(app).name}?` : 'Which app?'}</h2>
    <p class="small">{app ? 'Click one and you are done.' : 'These are open now. Not here? Open the app and it shows up.'}</p>
    {#if problem}<p class="notice bad" role="alert">{problem}</p>{/if}
  </div>
  <div class="dbody">
    {#if app}
      {#each groups as [title, ids] (title)}
        {#if ids.length}
          <div class="group">
            <h3>{title}</h3>
            <div class="pair">
              {#each ids as id (id)}
                <button class="choice" class:on={current === id} aria-pressed={current === id} disabled={busy} onclick={() => setStyle(id)}>
                  <svg aria-hidden="true" width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d={LOOKS[id]?.icon ?? styleIcon(id) ?? ICONS.star} /></svg>
                  <span>{id === 'off' ? 'Raw mic' : presetName(id)}</span>
                </button>
              {/each}
            </div>
          </div>
        {/if}
      {/each}
    {:else if open === null}
      <p>Looking for open apps</p>
    {:else}
      <div class="pair">
        {#each free as a (a.exe)}
          {@const look = appLook(a.exe, a.name)}
          <button class="choice" onclick={() => choose(a)}>
            <i style:background={look.color}>{look.letter}</i>
            <span>{look.name}{#if a.using_mic}<small>Using a mic now</small>{/if}</span>
          </button>
        {:else}
          <p>No other apps are open. Open the one you want and it shows up here.</p>
        {/each}
      </div>
    {/if}
  </div>
  <div class="dfoot">
    {#if rule}<button class="pill outline remove" disabled={busy} onclick={() => run(() => api.removeAppRule(rule.exe))}>Remove app</button>{/if}
    <button class="pill outline" onclick={onClose}>Cancel</button>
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
  .pair {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
    gap: 8px;
  }
  .choice {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 56px;
    padding: 6px 14px;
    border: 1px solid transparent;
    border-radius: 16px;
    background: rgba(233, 218, 255, 0.1);
    text-align: left;
    font-weight: 600;
  }
  .choice:hover {
    border-color: rgba(255, 255, 255, 0.6);
  }
  .choice.on {
    background: #fff;
    color: var(--ink);
  }
  .choice span {
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .choice small {
    display: block;
    font-weight: 400;
  }
  .choice svg {
    flex: none;
  }
  i {
    flex: none;
    display: grid;
    place-items: center;
    width: 36px;
    height: 36px;
    border-radius: 11px;
    color: #fff;
    font-style: normal;
    font-weight: 700;
  }
  .remove {
    margin-right: auto;
  }
</style>
