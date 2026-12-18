<script lang="ts">
  import { back } from "../lib/back";

  const to = $derived(back());
</script>

{#if to}<button class="back" onclick={to.go}>← {to.label}</button>{/if}
