<script>
  // "What's new": the changelog entries since the version this PC last ran. Same text as on GitHub.
  import Doc from './Doc.svelte';
  import Modal from './Modal.svelte';

  let { text, onClose } = $props();
</script>

<Modal label="news-title" onEscape={onClose}>
  <div class="dtop"><h2 id="news-title" tabindex="-1" data-focus>What's new in Cast</h2></div>
  <Doc {text} label="news-title" />
  <div class="dfoot"><button class="pill white" onclick={onClose}>Got it</button></div>
</Modal>
