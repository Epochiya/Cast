<script>
  // A popup in front of everything. The browser's own modal dialog keeps the rest of the window
  // unreachable and keeps the focus inside; afterwards it goes back to where it was.
  let { label, onEscape, reader = false, children } = $props();
  let el;

  $effect(() => {
    const dialog = el;
    const before = document.activeElement;
    dialog.showModal();
    dialog.querySelector('[data-focus]')?.focus();
    return () => {
      dialog.close();
      before?.focus(); // the browser doesn't when the popup is already gone from the page
    };
  });
  function onkeydown(e) {
    if (e.key !== 'Escape') return;
    e.preventDefault();
    onEscape?.();
  }
</script>

<dialog bind:this={el} class:reader aria-labelledby={label} closedby="none" {onkeydown} oncancel={(e) => e.preventDefault()}>
  {@render children()}
</dialog>

<style>
  dialog {
    width: min(620px, calc(100vw - 40px));
    max-width: none;
    max-height: calc(100vh - 40px);
    padding: 0;
    overflow: hidden;
    border: 1px solid rgba(255, 255, 255, 0.2);
    border-radius: 28px;
    background: linear-gradient(rgba(30, 15, 54, 0.84), rgba(30, 15, 54, 0.84)), url('../assets/room-glass.svg') center / cover fixed;
    color: var(--text);
    box-shadow: 0 24px 60px rgba(0, 0, 0, 0.5);
    animation: rise 0.35s var(--ease);
  }
  dialog[open] {
    display: flex;
    flex-direction: column;
  }
  dialog.reader {
    height: min(700px, calc(100vh - 40px));
  }
  dialog::backdrop {
    background: rgba(5, 2, 12, 0.74);
  }
  @keyframes rise {
    from {
      opacity: 0;
      transform: translateY(14px);
    }
  }
  dialog :global {
    form {
      flex: 1 1 auto;
      min-height: 0;
      display: flex;
      flex-direction: column;
    }
    h2 {
      font-size: 27px;
      line-height: 1.18;
      letter-spacing: -0.02em;
      text-wrap: balance;
    }
    h2:focus {
      outline: none;
    }
    :focus-visible {
      outline: 3px solid #fff;
      outline-offset: 3px;
    }
    .dtop {
      flex: none;
      display: grid;
      gap: 6px;
      padding: 26px 30px 12px;
    }
    .dbody {
      flex: 1 1 auto;
      min-height: 0;
      overflow: auto;
      display: grid;
      align-content: start;
      gap: 18px;
      padding: 8px 30px 18px;
      scrollbar-width: thin;
      scrollbar-color: rgba(255, 255, 255, 0.5) transparent;
    }
    .dfoot {
      flex: none;
      display: flex;
      flex-wrap: wrap;
      justify-content: flex-end;
      gap: 10px;
      padding: 14px 30px 22px;
      border-top: 1px solid rgba(255, 255, 255, 0.16);
    }
    .pill:disabled {
      border: 1px dashed rgba(255, 255, 255, 0.5);
      background: transparent;
      color: #cbbde0;
      opacity: 1;
      cursor: not-allowed;
    }
  }
  @media (max-height: 640px) {
    dialog :global(.dtop) {
      padding-top: 20px;
    }
    dialog :global(.dbody) {
      gap: 13px;
    }
    dialog :global(.dfoot) {
      padding: 12px 30px 16px;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    dialog {
      animation: none;
    }
  }
</style>
