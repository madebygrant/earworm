<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { answerPick, app } from "../lib/store.svelte";
  import { names, ui } from "../lib/ui.svelte";
  import FilterBox from "./FilterBox.svelte";
  import Icon from "./Icon.svelte";
  import Wall from "./Wall.svelte";

  // The pick gate's list, with Download and Take none in its toolbar. Always rows: a tile has nothing to show
  // before the download.
  const m = $derived(app.model);
  const shown = $derived(ui.rows.map((at) => m.tracks[at]).filter(Boolean));
  const cursor = $derived(m.cursor);
  const marked = $derived(m.marked);

  // What core ticks when the gate opens is what is new; the rest is already here, under core's rule.
  let fresh = $state(0);
  $effect(() => {
    const [tracks, held] = [m.tracks, m.pickHeld];
    void invoke<number[] | null>("gate_marks", { tracks, held }).then((ticked) => (fresh = ticked?.length ?? 0));
  });
  const have = $derived(m.tracks.length - fresh);
  function note(status: string, twin: string | null): string {
    if (status === "Have") return "already have";
    if (status === "Gone") return "left the playlist";
    return twin ? `≈ ${twin}` : "";
  }
  interface Props {
    press: (key: string) => void;
  }
  let { press }: Props = $props();
</script>

<section class="view walled">
  <div class="look">
    <!-- What the link holds, what is already here, and where it goes, before anything downloads. -->
    <header class="pickhead">
      <span class="kicker">{m.kindGuess === "Album" ? "Album" : "Playlist"} · {m.tracks.length} {m.tracks.length === 1 ? "video" : "videos"}</span>
      <h1>{m.playlist || "From YouTube"}</h1>
      <span class="muted">{fresh} new to you{#if have}{" · "}<span class="text">{have} already in your library</span>{/if} · saved as {m.settings.format.toUpperCase()} in {app.setup?.dir ?? "your library folder"}</span>
    </header>
    <div class="toolbar">
      <span class="sum"><b>{marked.length}</b> of {m.tracks.length} ticked · untick what you don't want</span>
      <span class="fill"></span>
      <FilterBox placeholder="filter tracks" bind:value={ui.filter} typing={ui.typing} count={ui.filter ? `${shown.length} of ${m.tracks.length}` : ""} />
      <button class="go plain" onclick={() => answerPick([])}>Take none</button>
      <button class="go" onclick={() => press("Enter")}><Icon name="open" />Download {marked.length}</button>
    </div>
    <Wall at={String(cursor ?? "")} list>
      {#snippet head()}<tr><th></th><th>#</th><th>track</th><th></th></tr>{/snippet}
      {#each shown as t (t.index)}
        {@const [title, artist] = names(t)}
        {@const on = marked.includes(t.index)}
        <tr class:cur={t.index === cursor} class:off={!on} data-k={t.index}
          onclick={() => { app.model = { ...app.model, cursor: t.index }; press(" "); }}>
          <td><span class="tick" class:on>{#if on}<Icon name="mark" />{/if}</span></td>
          <td class="a">{t.index}</td>
          <td><div class="t">{title}</div>{#if artist}<div class="a">{artist}</div>{/if}</td>
          <td class="a" class:twin={!!t.twin}>{note(t.status, t.twin)}</td>
        </tr>
      {/each}
    </Wall>
  </div>
</section>
