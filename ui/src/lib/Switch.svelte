<script>
  /** On/off switch. `label` is what a screen reader says. */
  let { on = false, label, onchange, small = false, disabled = false } = $props();
</script>

<button type="button" role="switch" aria-checked={on} aria-label={label} class:small {disabled} onclick={() => onchange(!on)}>
  <span class="track" class:on><span class="knob"></span></span>
</button>

<style>
  button {
    --w: 52px;
    --h: 30px;
    flex: none;
    display: grid;
    place-items: center;
    width: var(--w);
    min-height: 44px;
    padding: 0;
    border: 0;
    border-radius: 15px;
    background: transparent;
  }
  button.small {
    --w: 44px;
    --h: 26px;
  }
  .track {
    display: block;
    width: var(--w);
    height: var(--h);
    padding: 4px;
    border-radius: 15px;
    background: var(--track-off, rgba(255, 255, 255, 0.2));
    transition: background 0.25s;
  }
  .track.on {
    background: var(--violet);
  }
  .knob {
    display: block;
    height: 100%;
    aspect-ratio: 1;
    border-radius: 50%;
    background: #fff;
    transition: transform 0.3s cubic-bezier(0.2, 0.8, 0.2, 1);
  }
  .on .knob {
    transform: translateX(calc(var(--w) - var(--h)));
  }
</style>
