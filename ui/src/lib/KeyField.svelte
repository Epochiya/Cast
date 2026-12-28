<script>
  /** Click, then press the keys. Escape keeps the old ones, Backspace clears. */
  let { value = '', label, onchange } = $props();
  let listening = $state(false);
  let held = $state('');

  const MODS = { Control: 'Ctrl', Shift: 'Shift', Alt: 'Alt', Meta: 'Super' };
  const mods = (e) => [e.ctrlKey && 'Ctrl', e.altKey && 'Alt', e.shiftKey && 'Shift', e.metaKey && 'Super'].filter(Boolean);

  function key(e) {
    if (!listening) return;
    if (e.key === 'Tab') return;
    e.preventDefault();
    e.stopPropagation();
    if (e.key in MODS) {
      held = [...mods(e), '…'].join('+');
      return;
    }
    const bare = mods(e).length === 0;
    if (bare && e.key === 'Escape') return stop();
    stop();
    if (bare && (e.key === 'Backspace' || e.key === 'Delete')) return onchange('');
    // `code` names the physical key ("KeyM", "Digit1", "F9"), which is what the hotkey parser reads.
    onchange([...mods(e), e.code.replace(/^(Key|Digit)/, '')].join('+'));
  }
  function stop() {
    listening = false;
    held = '';
  }
</script>

<button class:set={value && !listening} class:listening aria-label="{label}: {value || 'not set'}. Click to change" onclick={() => (listening = true)} onkeydown={key} onblur={stop}>
  {listening ? held || 'Press keys' : value || 'Not set'}
</button>

<style>
  button {
    min-height: 34px;
    padding: 6px 13px;
    border: 1px solid rgba(255, 255, 255, 0.2);
    border-radius: 11px;
    background: transparent;
    color: var(--text-2);
    font-size: 14px;
    font-weight: 600;
    white-space: nowrap;
  }
  .set {
    background: #fff;
    border-color: #fff;
    color: var(--ink);
  }
  .listening {
    border-color: var(--violet);
    background: rgba(157, 92, 255, 0.3);
    color: #fff;
  }
</style>
