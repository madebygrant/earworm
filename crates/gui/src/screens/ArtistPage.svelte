<script lang="ts">
  import { press } from "../lib/keys";
  import type { AlbumRow } from "../lib/protocol";
  import { askSides, complete, pageSection, relatedRows, screens, topRows, type Section } from "../lib/screens.svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { untrack } from "svelte";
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
  const loaded = $derived(page.loaded);
  $effect(() => {
    if (loaded) untrack(askSides);
  });
  // What each sleeve says you hold: all of it, some of it, or that it is new. Nothing for a release not here.
  function holds(r: AlbumRow): [string, string] | null {
    if (r.have === 0) return r.new ? ["New", "live"] : null;
    if (r.of === null) return [`${r.have} here`, "good"];
    return complete(r) ? ["Have it", "good"] : [`${r.have} of ${r.of}`, "warn"];
  }
  const sideSaid = (list: { Ok: unknown[] } | { Err: string } | null, asking: string, empty: string) =>
    list === null ? asking : "Err" in list ? list.Err : list.Ok.length ? null : empty;
</script>

<section class="view walled">
  <div class="look">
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

      {#if m.searching}<p class="live">Searching YouTube Music…</p>{/if}
      <div class="sides">
        <section class="disc" class:on={screens.section === "Releases"}>
          <div class="head">
            <h2>Discography <span class="muted">· {releases.length}</span></h2>
            <div class="seg" role="group" aria-label="Show">
              <button class:on={!screens.allKinds} aria-pressed={!screens.allKinds} onclick={() => screens.allKinds && press("a")}>Albums and EPs</button>
              <button class:on={screens.allKinds} aria-pressed={screens.allKinds} onclick={() => !screens.allKinds && press("a")}>Everything{#if hidden && !screens.allKinds}{" "}<span class="muted">+{hidden}</span>{/if}</button>
            </div>
          </div>
          {#if screens.section === "Releases" && said}<p class="none">{said}</p>{/if}
          <div class="sleeves">
            {#each releases as r (r.id)}
              {@const mark = holds(r)}
              <button class="rel" class:cur={r.id === screens.release} class:unheld={r.have === 0} data-k="r{r.id}" onclick={() => ((screens.section = "Releases"), (screens.release = r.id))}>
                <span class="cover">{#if r.cover}<img src={r.cover} alt="" />{/if}{#if mark}<span class="chip {mark[1]}">{mark[0]}</span>{/if}</span>
                <b>{r.title}</b>
                <small class="muted">{[r.year, r.kind].filter(Boolean).join(" · ")}</small>
              </button>
            {/each}
          </div>
        </section>
        <aside>
          <section class:on={screens.section === "Top"}>
            <div class="head">
              <h2>Top tracks</h2>
              {#if app.music && missingTop && !m.busy}<button class="more" onclick={() => ((screens.section = "Top"), press("Enter"))}>Get the {missingTop} missing</button>{/if}
            </div>
            {#if sideSaid(page.top, "Asking Deezer…", "Deezer lists none.")}<p class="muted">{sideSaid(page.top, "Asking Deezer…", "Deezer lists none.")}</p>{/if}
            <ol class="top">
              {#each topRows() as t, i (i)}
                <li class:cur={screens.section === "Top" && i === screens.topAt} data-k="t{i}" role="presentation" onclick={() => ((screens.section = "Top"), (screens.topAt = i))}>
                  <span class="muted">{i + 1}</span><b>{t.title}</b>
                  <span class={t.have ? "good" : "muted"}>{t.have ? "✓ In your library" : "Not here"}</span>
                </li>
              {/each}
            </ol>
          </section>
          <section class:on={screens.section === "Related"}>
            <h2>Sounds like</h2>
            {#if sideSaid(page.related, "Asking Deezer…", "Deezer lists nobody.")}<p class="muted">{sideSaid(page.related, "Asking Deezer…", "Deezer lists nobody.")}</p>{/if}
            <!-- By position: Deezer can list two acts under one name. -->
            <div class="people small">
              {#each relatedRows() as r, i (i)}
                <div class="person" class:cur={screens.section === "Related" && i === screens.relatedAt} data-k="x{i}" role="button" tabindex="-1"
                  onclick={() => ((screens.section = "Related"), (screens.relatedAt = i))} ondblclick={() => !m.busy && press("Enter")} onkeydown={() => {}}>
                  <span class="photo">{#if r.picture}<img src={r.picture} alt="" />{:else}{initial(r.name)}{/if}</span>
                  <b>{r.name}</b>
                </div>
              {/each}
            </div>
          </section>
        </aside>
      </div>
    </div>
  </div>
</section>
