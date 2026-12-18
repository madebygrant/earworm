<script lang="ts">
  import Back from "./Back.svelte";
  import { onDestroy } from "svelte";
  import { press } from "../lib/keys";
  import { askPictures, screens, showPage } from "../lib/screens.svelte";
  import { app } from "../lib/store.svelte";
  import { send } from "../lib/ui.svelte";
  import FilterBox from "./FilterBox.svelte";

  // New releases from starred artists first, then everyone in core's order as photo cards. The star on a card
  // is `*` for that artist, and a double-click opens their page as Enter does.
  const m = $derived(app.model);
  // With each row's position, which is what core's new releases are kept by.
  const rows = $derived(screens.artistRows.map((at) => [at, m.artists.rows[at]] as const).filter(([, a]) => a));
  const fresh = $derived(m.newReleases);

  // Photos for the cards scrolled into view only, as the library asks for covers.
  const names = new Map<Element, string>();
  const io = new IntersectionObserver((entries) => {
    const seen = entries.filter((e) => e.isIntersecting && names.has(e.target)).map((e) => names.get(e.target)!);
    if (seen.length) askPictures(seen);
  });
  onDestroy(() => io.disconnect());
  function watch(node: HTMLElement, name: string) {
    names.set(node, name);
    io.observe(node);
    return { destroy: () => (io.unobserve(node), names.delete(node)) };
  }

  // By name, not through the selected row: a starred artist need not have a track here, or a row by that spelling.
  function open(name: string) {
    screens.back = [];
    showPage(name);
  }
  const star = (name: string) => !m.busy && void send({ Star: name });

  let list = $state<HTMLElement>();
  $effect(() => {
    const at = screens.artist;
    if (at) list?.querySelector(`[data-k="${CSS.escape(at)}"]`)?.scrollIntoView({ block: "nearest" });
  });
  const initial = (name: string) => [...name.trim()][0]?.toUpperCase() ?? "?";
</script>

<section class="view walled">
  <div class="look">
    <Back />
    <div class="scroll artists" bind:this={list}>
      {#if fresh.length}
        <section class="fresh">
          <h1>New from artists you star</h1>
          <div class="cards">
            <!-- By artist and id: a collaboration between two starred artists is new for each. -->
            {#each fresh as [artist, id, title] (`${artist}:${id}`)}
              {@const photo = m.pictures[artist]}
              <button class="newcard" use:watch={artist} onclick={() => open(artist)}>
                <span class="thumb">{#if photo}<img src={photo} alt="" />{:else}{initial(artist)}{/if}</span>
                <span class="words"><b>{title}</b><small>{artist}</small></span>
                <span class="chip">New</span>
              </button>
            {/each}
          </div>
        </section>
      {/if}
      <div class="toolbar">
        <h2>Artists in your library <span class="muted">· {rows.length}</span></h2>
        <span class="fill"></span>
        <div class="seg" role="group" aria-label="Show">
          <button class:on={!screens.artistStarred} aria-pressed={!screens.artistStarred} onclick={() => (screens.artistStarred = false)}>Everyone</button>
          <button class:on={screens.artistStarred} aria-pressed={screens.artistStarred} onclick={() => (screens.artistStarred = true)}>Starred</button>
        </div>
        <FilterBox placeholder="Filter artists" bind:value={screens.artistQuery} typing={screens.artistTyping} />
      </div>
      {#if rows.length}
        <div class="people">
          {#each rows as [at, a] (a.name)}
            {@const photo = m.pictures[a.name]}
            {@const news = screens.artistNew[at]?.length ?? 0}
            <div class="person" class:cur={a.name === screens.artist} data-k={a.name} use:watch={a.name} role="button" tabindex="-1"
              onclick={() => (screens.artist = a.name)} ondblclick={() => press("Enter")} onkeydown={() => {}}>
              <span class="photo">{#if photo}<img src={photo} alt="" />{:else}{initial(a.name)}{/if}</span>
              <b>{a.name}</b>
              <small>{a.tracks} {a.tracks === 1 ? "track" : "tracks"}{a.albums ? ` · ${a.albums} ${a.albums === 1 ? "album" : "albums"}` : ""}</small>
              {#if news}<span class="live">{news} new</span>{/if}
              <button class="star" class:on={a.starred} aria-pressed={a.starred} aria-label={a.starred ? `Unstar ${a.name}` : `Star ${a.name}`}
                title={a.starred ? "starred" : "star"} onclick={(e) => (e.stopPropagation(), star(a.name))}>{a.starred ? "★" : "☆"}</button>
            </div>
          {/each}
        </div>
      {:else}
        <p class="none">{!m.artists.loaded ? "Reading the artists off the tags." : screens.artistStarred && !screens.artistQuery ? "Nobody starred yet. The star on an artist's card stars them." : "No artist matches. Esc clears the filter."}</p>
      {/if}
    </div>
  </div>
</section>
