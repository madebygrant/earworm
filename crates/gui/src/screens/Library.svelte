<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { onDestroy, onMount, untrack } from "svelte";
  import { SvelteSet } from "svelte/reactivity";
  import { press } from "../lib/keys";
  import type { Kind, Shelf, Sort } from "../lib/protocol";
  import { app } from "../lib/store.svelte";
  import { findTracks, screens } from "../lib/screens.svelte";
  import { askThumbs, send, ui, working } from "../lib/ui.svelte";
  import { ago, badge, kindWord, shelfArt } from "../lib/wall";
  import Art from "./Art.svelte";
  import Icon from "./Icon.svelte";
  import Lit from "./Lit.svelte";
  import Wall from "./Wall.svelte";

  const m = $derived(app.model);
  const rows = $derived(ui.shelves.map((at) => m.library[at]).filter(Boolean));

  // Core's kinds and sorts, in its words, as `a` and `s` walk them, so a click lands on the same ones the keys do.
  let kinds = $state<[Kind | null, string][]>([]);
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
    kinds = await walk<Kind | null>(null, (only) => invoke("next_kind", { only }));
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
    {#if fresh.length && !ui.filter}
      <button class="banner" disabled={busy} onclick={() => press("b")}>
        <i aria-hidden="true"></i>
        <span><b>{fresh.length} new {fresh.length === 1 ? "release" : "releases"}</b> <span class="muted">from {freshSaid}, {freshBy.length === 1 ? "an artist" : "artists"} you star</span></span>
        <span class="go">See them →</span>
      </button>
    {/if}
    {#if m.library.length}
      <div class="toolbar">
        <h1>Library</h1>
        <span class="label">Show</span>
        <div class="seg" role="group" aria-label="Show">
          {#each kinds as [kind, title] (title)}
            <button class:on={ui.only === kind} aria-pressed={ui.only === kind} onclick={() => (ui.only = kind)}>{title}</button>
          {/each}
        </div>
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
              <td><span class="t">{title(s)}</span></td>
              <td class="a">{s.artist ?? ""}</td>
              <td class="a">{kindWord(s)}</td>
              <td>{s.tracks}{#if missing(s)} <span class="warn">{missing(s)} missing</span>{/if}</td>
              <td class="a">{s.kind === "Custom" ? "" : ago(s.synced)}</td>
            </tr>
          {:else}
            <div class="s" class:empty={bare(s)} class:cur={s.path === m.shelf} data-k={s.path} use:watch={s.path} role="button" tabindex="-1"
              onclick={() => open(s)} oncontextmenu={(e) => details(e, s)} onkeydown={() => {}}>
              <Art shelf={s} />
              {#if badge(s)}{@const [said, tone] = badge(s)!}<span class="st {tone}">{said}</span>{/if}
              <div class="cap">{title(s)}<small>{under(s)}</small></div>
            </div>
          {/if}
        {/each}
      </Wall>
    {:else if m.library.length && !hits.length}
      <p class="none">Nothing matches. Esc clears the search.</p>
    {:else if !m.library.length && !app.error}
      <p class="none">No folders yet. Add playlist syncs a new link.</p>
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
