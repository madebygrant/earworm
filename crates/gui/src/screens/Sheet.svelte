<script lang="ts" module>
  import type { IconName } from "../lib/icons";

  // An icon with its name as the hover title, the value, and a colour for a status.
  export type Field = { icon: IconName; name: string; value: string; tone?: string };
  // The key a button stands for, so a click and the key are one action. The first is the likely one.
  export type Act = { key: string; icon: IconName; word: string };
</script>

<script lang="ts">
  import type { Snippet } from "svelte";
  import Icon from "./Icon.svelte";

  interface Props {
    title: string;
    why?: string;
    // The reason line in the status's colour, which is how much to trust it.
    tone?: string;
    picture?: Snippet;
    // Art fills the picture box edge to edge; a placeholder sits in a dashed one.
    art?: boolean;
    fields?: Field[];
    acts?: Act[];
    // Quiet text buttons under the rest, for what is rarely wanted: a rename, a removal (`danger`).
    links?: (Act & { danger?: boolean })[];
    // A line under the title, such as the artist.
    sub?: string;
    extra?: Snippet;
    press: (key: string) => void;
  }
  let { title, why = "", tone, picture, art = false, fields = [], acts = [], links = [], sub = "", extra, press }: Props = $props();
</script>

<div class="look">
  <aside class="sheet"><div class="in">
    {#if picture}<div class="big" class:art>{@render picture()}</div>{/if}
    <h3>{title}</h3>
    {#if sub}<p class="sub">{sub}</p>{/if}
    {#if why}<p class="why" style:color={tone}>{why}</p>{/if}
    {#if fields.length}
      <dl>
        {#each fields as f (f.name)}
          <dt title={f.name}><Icon name={f.icon} /></dt><dd style:color={f.tone}>{f.value}</dd>
        {/each}
      </dl>
    {/if}
    {@render extra?.()}
    {#if acts.length}
      <div class="acts">
        {#each acts as a, i (a.key)}
          <button class:go={i === 0} onclick={() => press(a.key)}><Icon name={a.icon} />{a.word}</button>
        {/each}
      </div>
    {/if}
    {#if links.length}
      <div class="links">
        {#each links as a (a.key)}<button class:danger={a.danger} onclick={() => press(a.key)}>{a.word}</button>{/each}
      </div>
    {/if}
  </div></aside>
</div>
