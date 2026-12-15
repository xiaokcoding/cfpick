<script lang="ts">
  import { store } from '../lib/store.svelte';
</script>

<div id="toast" class:on={store.toastVisible} role="status" aria-live="polite">{store.toastMsg}</div>
