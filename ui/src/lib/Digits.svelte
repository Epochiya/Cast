<script>
  // A number whose digits roll to their new value. Decorative: the parent carries the text label.
  let { value } = $props();
  const COLUMN = '0\n1\n2\n3\n4\n5\n6\n7\n8\n9';
  let chars = $derived([...String(value)]);
</script>

<span class="digits" aria-hidden="true">
  {#each chars as c, i (chars.length - i)}
    <span class="slot">
      {#if /\d/.test(c)}
        <span class="col" style:transform="translateY(-{c}em)">{COLUMN}</span>
      {:else}
        <span class="col">{c}</span>
      {/if}
    </span>
  {/each}
</span>

<style>
  .digits {
    display: flex;
    line-height: 1;
    letter-spacing: -0.03em;
    font-variant-numeric: tabular-nums;
  }
  .slot,
  .col {
    display: block;
  }
  .slot {
    height: 1em;
    overflow: hidden;
  }
  .col {
    white-space: pre;
    line-height: 1;
    transition: transform 0.45s cubic-bezier(0.3, 0.8, 0.2, 1);
  }
</style>
