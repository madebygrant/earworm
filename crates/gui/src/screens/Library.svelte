<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { onDestroy, onMount, untrack } from "svelte";
  import { SvelteSet } from "svelte/reactivity";
  import { press } from "../lib/keys";
  import type { Attention, Shelf, Sort } from "../lib/protocol";
  import { app } from "../lib/store.svelte";
  import { findTracks, screens, showPage, startReview } from "../lib/screens.svelte";
  import { askThumbs, send, ui, working } from "../lib/ui.svelte";
  import { ago, badge, kindWord, shelfArt } from "../lib/wall";
  import Art from "./Art.svelte";
  import Icon from "./Icon.svelte";
  import Lit from "./Lit.svelte";
  import Wall from "./Wall.svelte";

  const m = $derived(app.model);
  const rows = $derived(ui.shelves.map((at) => m.library[at]).filter(Boolean));

  // Core's kinds and sorts, in its words, as `a` and `s` walk them, so a click lands on the same ones the keys do.
  let sorts = $state<[Sort, string][]>([]);
  async function walk<T>(from: T, next: (at: T) => Promise<[T, string]>): Promise<[T, string][]> {
    const out: [T, string][] = [];
    let at = from;
    do {
      const got = await next(at);
      out.push(got);
      at = got[0];
    } while (at !== from && out.length < 16);
    // The walk ends where it started, which goes first.
    return [out[out.length - 1], ...out.slice(0, -1)];
  }
  onMount(async () => {
    sorts = await walk<Sort>("Name", (sort) => invoke("next_sort", { sort }));
  });

  // Covers for the folders scrolled into view, so a big library is not one long batch the next command waits
  // behind. `wanted` is read tracked, so a folder scrolling in asks; `askThumbs` runs untracked, since it reads
  // `app.model` and every message would ask again.
  // One observer for every tile, each tile's folder looked up by its element.
  const seen = new SvelteSet<string>();
  const paths = new Map<Element, string>();
  const io = new IntersectionObserver((entries) => {
    for (const e of entries) if (e.isIntersecting && paths.has(e.target)) seen.add(paths.get(e.target)!);
  });
  onDestroy(() => io.disconnect());
  function watch(node: HTMLElement, path: string) {
    paths.set(node, path);
    io.observe(node);
    // Rows are keyed by path, so a tile's folder never changes under it and the action needs no `update`.
    return { destroy: () => (io.unobserve(node), paths.delete(node)) };
  }
  const library = $derived(m.library);
  const artwork = $derived(m.artwork);
  const busy = $derived(working());
  const wanted = $derived(library.filter((s) => seen.has(s.path)).flatMap((s) => { const a = shelfArt(s); return typeof a === "object" ? a.files : []; }));
  $effect(() => {
    void artwork;
    const files = wanted;
    if (!busy) untrack(() => askThumbs(files));
  });

  // Home is the library with nothing narrowed: what needs you and what is new come first, then everything.
  const NAMES: Record<string, string> = { null: "Your library", Album: "Albums", Playlist: "Playlists", Custom: "Mixes" };
  const home = $derived(ui.only === null && !ui.filter.trim() && !ui.byArtist);
  // Each row is tied to its folder's path from the library it was asked about, and only the newest answer is
  // kept, so a card never pairs one folder with another's problem after a delete or a reorder.
  let attention = $state<(Attention & { path: string })[]>([]);
  let asked = 0;
  $effect(() => {
    const sent = library;
    const ask = ++asked;
    void invoke<Attention[] | null>("attention", { library: sent }).then((rows) => {
      if (ask === asked) attention = (rows ?? []).flatMap((a) => (sent[a.at] ? [{ ...a, path: sent[a.at].path }] : []));
    });
  });
  function problem(a: Attention, s: Shelf): string {
    const said = [
      a.unconfirmed ? `${a.unconfirmed} unconfirmed` : "",
      a.missing ? `${a.missing} ${s.kind === "Custom" ? (a.missing === 1 ? "file" : "files") + " not found" : "not downloaded"}` : "",
      a.departed ? `${a.departed} left the playlist` : "",
    ];
    return said.filter(Boolean).join(" · ");
  }
  // One button per card, for the problem it can settle from here: a review, a download, or the folder itself.
  const fixWord = (a: Attention, s: Shelf) => (a.unconfirmed ? "Review" : a.missing && s.kind !== "Custom" && s.url ? "Download" : "Open");
  function fix(a: Attention, s: Shelf) {
    select(s);
    if (a.unconfirmed) return startReview(s.path);
    void press(fixWord(a, s) === "Download" ? "S" : "Enter");
  }

  let sorting = $state(false);
  const sortLabel = $derived(sorts.find(([s]) => s === ui.sort)?.[1] ?? "");

  // Under the folders, the tracks core's search finds for the same query, as `t` would list them.
  const HITS = 6;
  const hits = $derived(ui.filter.trim() ? screens.hits : []);
  function openHit(folder: string, file: string) {
    if (working()) return;
    // Opened from the library, so Esc comes back here rather than to the search screen.
    screens.fromFound = null;
    void send({ Open: [folder, file] });
  }

  function select(s: Shelf) {
    app.model = { ...app.model, shelf: s.path };
  }
  // One click opens, as a music app does; a right-click selects and shows the details instead.
  function open(s: Shelf) {
    select(s);
    void press("Enter");
  }
  function details(e: MouseEvent, s: Shelf) {
    e.preventDefault();
    select(s);
    ui.details = true;
  }

  // Title over artist, as a record sleeve reads; a row with no artist says how big it is instead.
  const title = (s: Shelf) => s.title || s.name;
  const under = (s: Shelf) => s.artist ?? sub(s);
  // Starred artists' releases not yet seen, named by who put them out.
  const fresh = $derived(m.newReleases);
  const freshBy = $derived([...new Set(fresh.map(([artist]) => artist))]);
  const freshSaid = $derived(freshBy.length <= 2 ? freshBy.join(" and ") : `${freshBy.slice(0, 2).join(", ")} and ${freshBy.length - 2} more`);

  function sub(s: Shelf): string {
    const n = `${s.tracks} ${s.tracks === 1 ? "track" : "tracks"}`;
    return s.kind === "Custom" || s.synced === null ? n : `${n} · ${ago(s.synced)}`;
  }
  const missing = (s: Shelf) => (s.kind !== "Custom" && s.missing > 0 ? s.missing : 0);
  // Dashed where there is no cover to wait for.
  const bare = (s: Shelf) => typeof shelfArt(s) !== "object";
</script>

<section class="view walled">
  <div class="look">
    {#if home && (attention.length || fresh.length)}
      <div class="home">
        {#if attention.length}
          <section>
            <h2>Needs attention <span class="muted">· {attention.length}</span></h2>
            <div class="cards">
              {#each attention.slice(0, 6) as a (a.path)}
                {@const s = m.library.find((x) => x.path === a.path)}
                {#if s}
                  <div class="fix">
                    <span class="sleeve" class:empty={bare(s)}><Art shelf={s} /></span>
                    <span class="words"><b>{title(s)}</b><small class="warn">{problem(a, s)}</small></span>
                    <button disabled={busy} onclick={() => fix(a, s)}>{fixWord(a, s)}</button>
                  </div>
                {/if}
              {/each}
            </div>
          </section>
        {/if}
        {#if fresh.length}
          <section>
            <h2>New from artists you star <span class="muted">· from {freshSaid}</span></h2>
            <div class="cards">
              {#each fresh.slice(0, 4) as [artist, id, name] (`${artist}:${id}`)}
                {@const photo = m.pictures[artist]}
                <button class="newcard" disabled={busy} onclick={() => ((screens.back = []), showPage(artist))}>
                  <span class="thumb">{#if photo}<img src={photo} alt="" />{:else}{[...artist][0]?.toUpperCase()}{/if}</span>
                  <span class="words"><b>{name}</b><small>{artist}</small></span>
                  <span class="chip">New</span>
                </button>
              {/each}
            </div>
          </section>
        {/if}
      </div>
    {/if}
    {#if m.library.length}
      <div class="toolbar">
        <h1>{NAMES[String(ui.only)]}</h1>
        <div class="menu">
          <button class="pick" aria-haspopup="true" aria-expanded={sorting} onclick={() => (sorting = !sorting)}><span class="muted">Sort:</span> {sortLabel}<span class="caret">▾</span></button>
          {#if sorting}
            <div class="drop" role="menu">
              {#each sorts as [sort, title] (sort)}
                <button role="menuitemradio" aria-checked={ui.sort === sort} class:on={ui.sort === sort} onclick={() => ((ui.sort = sort), (sorting = false))}>{title}</button>
              {/each}
            </div>
          {/if}
        </div>
        {#if ui.byArtist}<button class="clear" onclick={() => (ui.byArtist = null)}>{ui.byArtist[0]}'s folders ✕</button>{/if}
        <span class="fill"></span>
        <div class="seg3" role="group" aria-label="view">
          <button class:on={ui.mode === "tiles"} title="tiles" aria-pressed={ui.mode === "tiles"} onclick={() => (ui.mode = "tiles")}><Icon name="library" /></button>
          <button class:on={ui.mode === "list"} title="list" aria-pressed={ui.mode === "list"} onclick={() => (ui.mode = "list")}><Icon name="list" /></button>
        </div>
      </div>
    {/if}
    {#if rows.length}
      <Wall at={m.shelf ?? ""} list={ui.mode === "list"}>
        {#snippet head()}<tr><th></th><th>title</th><th>artist</th><th>kind</th><th>tracks</th><th>synced</th></tr>{/snippet}
        {#each rows as s (s.path)}
          {#if ui.mode === "list"}
            <tr class:cur={s.path === m.shelf} data-k={s.path} use:watch={s.path} onclick={() => open(s)} oncontextmenu={(e) => details(e, s)}>
              <td><span class="sleeve" class:empty={bare(s)}><Art shelf={s} /></span></td>
              <td><span class="t" class:live={ui.air.folder === s.path}>{#if ui.air.folder === s.path}<Icon name={m.playback.playing ? "play" : "pause"} />{" "}{/if}{title(s)}</span></td>
              <td class="a">{s.artist ?? ""}</td>
              <td class="a">{kindWord(s)}</td>
              <td>{s.tracks}{#if missing(s)} <span class="warn">{missing(s)} missing</span>{/if}</td>
              <td class="a">{s.kind === "Custom" ? "" : ago(s.synced)}</td>
            </tr>
          {:else}
            <div class="s sleeved" class:cur={s.path === m.shelf} data-k={s.path} use:watch={s.path} role="button" tabindex="-1"
              onclick={() => open(s)} oncontextmenu={(e) => details(e, s)} onkeydown={() => {}}>
              <span class="sq" class:empty={bare(s)}>
                <Art shelf={s} />
                {#if badge(s)}{@const [said, tone] = badge(s)!}<span class="st {tone}">{said}</span>{/if}
                {#if ui.air.folder === s.path}<span class="onair" title={m.playback.playing ? "Playing" : "Paused"}><Icon name={m.playback.playing ? "play" : "pause"} /></span>{/if}
              </span>
              <span class="cap">{title(s)}<small>{under(s)}</small></span>
            </div>
          {/if}
        {/each}
      </Wall>
    {:else if m.library.length && !hits.length}
      <p class="none">Nothing matches. Esc clears the search.</p>
    {:else if !m.library.length && !app.error}
      <p class="none">Nothing here yet. Add from YouTube downloads your first playlist.</p>
    {/if}
    {#if hits.length}
      <div class="hits" class:only={!rows.length}>
        <h2>Tracks <span class="muted">{hits.length > HITS ? `${HITS} of ${hits.length}` : hits.length}</span>
          {#if hits.length > HITS}<button class="more" onclick={() => void findTracks()}>All {hits.length} tracks →</button>{/if}</h2>
        {#each hits.slice(0, HITS) as h (`${h.shelf}:${h.file}`)}
          {@const shelf = m.library[h.shelf]}
          {@const file = shelf?.files[h.file]}
          {#if shelf && file}
            <button class="hit" disabled={busy} onclick={() => openHit(shelf.path, file[0])}>
              <span class="t"><Lit text={h.label} at={h.at} /></span>
              <span class="muted"><Lit text={shelf.name} at={h.folder_at} /></span>
              {#if !file[1]}<span class="warn" title="not on disk">!</span>{/if}
            </button>
          {/if}
        {/each}
      </div>
    {/if}
  </div>
</section>

<svelte:window onmousedown={(e) => sorting && !(e.target as HTMLElement).closest(".menu") && (sorting = false)} />
