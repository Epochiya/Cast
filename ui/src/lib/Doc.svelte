<script>
  // Shows one of the project's Markdown texts inside a popup.
  import { blocks } from './markdown.js';

  let { text, label } = $props();
</script>

{#snippet line(spans)}{#each spans as x, i (i)}{#if x.bold}<b>{x.s}</b>{:else}{x.s}{/if}{/each}{/snippet}

<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<div class="dbody doc" role="region" aria-labelledby={label} tabindex="0">
  {#each blocks(text) as b, i (i)}
    {#if b.h}<h3>{b.h}</h3>
    {:else if b.li}<ul>{#each b.li as item, k (k)}<li>{@render line(item)}</li>{/each}</ul>
    {:else}<p>{@render line(b.p)}</p>{/if}
  {/each}
</div>

<style>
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
    margin: 0;
    display: grid;
    gap: 8px;
    padding-left: 20px;
    list-style: disc;
  }
</style>
