<script lang="ts">
  import Back from "./Back.svelte";
  import { press } from "../lib/keys";
  import type { AlbumRow } from "../lib/protocol";
  import { complete, pageSection, relatedRows, screens, topRows, type Section } from "../lib/screens.svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { app } from "../lib/store.svelte";

  // One artist's page: a header with their photo, then releases, top tracks and related artists under text tabs.
  // Held releases come first whatever their kind. Locked, nothing here offers a download or says one could be had.
  const m = $derived(app.model);
  const page = $derived(m.page);
  const releases = $derived(screens.releaseRows.map((at) => page.rows[at]).filter(Boolean));
  const held = $derived(releases.slice(0, screens.heldCount));
  const more = $derived(releases.slice(screens.heldCount));
  const hidden = $derived(page.rows.length - screens.releaseRows.length);
  const TABS: [Section, string][] = [["Releases", "Releases"], ["Top", "Top tracks"], ["Related", "Related artists"]];
  // Core's match, as `*` and `o` use, so a page opened as "Bjork" finds the library's "Björk".
  let rowAt = $state<number | null>(null);
  const artistRows = $derived(m.artists.rows);
  $effect(() => {
    const [rows, name] = [artistRows, page.name];
    // Or the last page's star and counts show until the answer comes.
    rowAt = null;
    void invoke<number | null>("artist_at", { rows, name }).then((at) => {
      if (name === app.model.page.name) rowAt = at;
    });
  });
  const row = $derived(rowAt === null ? undefined : artistRows[rowAt]);
  const photo = $derived(m.pictures[page.name]);
  const owned = $derived(held.filter(complete).length);
  const summary = $derived(row ? [
    `${row.tracks} ${row.tracks === 1 ? "track" : "tracks"} in your library`,
    owned ? `${owned} ${owned === 1 ? "album" : "albums"} owned` : "",
    held.length - owned ? `${held.length - owned} started` : "",
  ].filter(Boolean).join(" · ") : "");

  function standing(r: AlbumRow): [string, string] {
    if (r.have === 0) return ["Not here", "muted"];
    if (r.of === null) return [`${r.have} here`, "good"];
    return complete(r) ? ["Owned", "good"] : [`${r.have} of ${r.of} tracks`, "warn"];
  }
  const pct = (r: AlbumRow) => (r.of ? Math.min(100, Math.round((100 * r.have) / r.of)) : 100);
  const waiting = (list: typeof page.top | typeof page.related, asking: string, empty: string) =>
    list === null ? asking : "Err" in list ? list.Err : list.Ok.length ? null : empty;
  const said = $derived(
    screens.section === "Releases"
      ? !page.loaded ? `Asking Deezer about ${page.name}.`
        : page.error ? page.error
        : !page.rows.length ? `Deezer lists no releases for ${page.name}. Esc goes back.`
        : !releases.length ? `No albums or EPs. a shows the other ${hidden}.` : null
      : screens.section === "Top" ? waiting(page.top, `Asking Deezer for ${page.name}'s top tracks.`, "Deezer lists no top tracks.")
      : waiting(page.related, `Asking Deezer who is like ${page.name}.`, "Deezer lists nobody related."),
  );
  const missingTop = $derived(topRows().filter((t) => !t.have).length);

  // The item under the cursor stays in view as the keys walk the page.
  let list = $state<HTMLElement>();
  const at = $derived(screens.section === "Releases" ? `r${screens.release}` : screens.section === "Top" ? `t${screens.topAt}` : `x${screens.relatedAt}`);
  $effect(() => {
    void at;
    list?.querySelector(`[data-k="${at}"]`)?.scrollIntoView({ block: "nearest" });
  });
  const initial = (name: string) => [...name.trim()][0]?.toUpperCase() ?? "?";
</script>

<section class="view walled">
  <div class="look">
    <Back />
    <div class="scroll page" bind:this={list}>
      <header class="masthead">
        <span class="photo">{#if photo}<img src={photo} alt="" />{:else}{initial(page.name)}{/if}</span>
        <div class="words">
          <span class="kicker">Artist</span>
          <h1>{page.name}</h1>
          {#if row}<span class="muted">{summary}</span>{/if}
        </div>
        <div class="acts">
          <button class="pill" class:on={row?.starred} aria-pressed={!!row?.starred} disabled={m.busy} onclick={() => press("*")}>{row?.starred ? "★ Starred" : "☆ Star"}</button>
          {#if row}<button class="pill" disabled={m.busy} onclick={() => press("o")}>Show in library</button>{/if}
        </div>
      </header>

      <div class="tabs" role="tablist" aria-label="Artist">
        {#each TABS as [section, title] (section)}
          <button role="tab" aria-selected={screens.section === section} class:on={screens.section === section} onclick={() => pageSection(section)}>{title}</button>
        {/each}
        {#if m.searching}<span class="live">searching YouTube Music</span>{/if}
      </div>

      {#if said}<p class="none">{said}</p>{/if}

      {#if screens.section === "Releases"}
        {#if held.length}
          <h2>In your library</h2>
          <div class="sleeves">
            {#each held as r (r.id)}
              {@const [word, tone] = standing(r)}
              <button class="rel" class:cur={r.id === screens.release} data-k="r{r.id}" onclick={() => (screens.release = r.id)}>
                <span class="cover">{#if r.cover}<img src={r.cover} alt="" />{/if}</span>
                <b>{r.title}</b>
                <span class="bar"><i class={tone} style:width="{pct(r)}%"></i></span>
                <small class={tone}>{word}</small>
              </button>
            {/each}
          </div>
        {/if}
        {#if more.length || hidden || screens.allKinds}
          <div class="head">
            <h2>{held.length ? `More from ${page.name}` : "Releases"} <span class="muted">· {more.length}</span></h2>
            <div class="seg" role="group" aria-label="Show">
              <button class:on={!screens.allKinds} aria-pressed={!screens.allKinds} onclick={() => screens.allKinds && press("a")}>Albums and EPs</button>
              <button class:on={screens.allKinds} aria-pressed={screens.allKinds} onclick={() => !screens.allKinds && press("a")}>Everything</button>
            </div>
          </div>
          <div class="sleeves">
            {#each more as r (r.id)}
              <button class="rel" class:cur={r.id === screens.release} data-k="r{r.id}" onclick={() => (screens.release = r.id)}>
                <span class="cover">{#if r.cover}<img src={r.cover} alt="" />{/if}{#if r.new}<span class="chip">New</span>{/if}</span>
                <b>{r.title}</b>
                <small class="muted">{[r.year, r.kind].filter(Boolean).join(" · ")}</small>
              </button>
            {/each}
          </div>
        {/if}
      {:else if screens.section === "Top"}
        {#if topRows().length}
          <div class="head">
            <span class="muted">Their {topRows().length} most played on Deezer. You have {topRows().length - missingTop}.</span>
            {#if app.music && missingTop && !m.busy}<button class="go" onclick={() => press("Enter")}>Get the {missingTop} missing</button>{/if}
          </div>
          <ol class="top">
            {#each topRows() as t, i (i)}
              <li class:cur={i === screens.topAt} data-k="t{i}" role="presentation" onclick={() => (screens.topAt = i)}>
                <span class="muted">{i + 1}</span><b>{t.title}</b><span class="muted">{t.album}</span>
                <span class={t.have ? "good" : "muted"}>{t.have ? "✓ In library" : "Not here"}</span>
              </li>
            {/each}
          </ol>
        {/if}
      {:else}
        <!-- By position: Deezer can list two acts under one name. -->
        <div class="people">
          {#each relatedRows() as r, i (i)}
            <div class="person" class:cur={i === screens.relatedAt} data-k="x{i}" role="button" tabindex="-1"
              onclick={() => (screens.relatedAt = i)} ondblclick={() => !m.busy && press("Enter")} onkeydown={() => {}}>
              <span class="photo">{#if r.picture}<img src={r.picture} alt="" />{:else}{initial(r.name)}{/if}</span>
              <b>{r.name}</b>
              <small class="muted">{r.tracks ? `${r.tracks} ${r.tracks === 1 ? "track" : "tracks"} here` : "Not in your library"}</small>
            </div>
          {/each}
        </div>
      {/if}
    </div>
  </div>
</section>
