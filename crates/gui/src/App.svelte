<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { onMount, untrack } from "svelte";
  import { clearFilter, handleKey, press, windowPaste } from "./lib/keys";
  import type { Shelf } from "./lib/protocol";
  import { firstScreen, settledCount } from "./lib/reducer";
  import { app, boot, hooks } from "./lib/store.svelte";
  import { quit, running as isRunning, trackRows, ui } from "./lib/ui.svelte";
  import * as sc from "./lib/screens.svelte";
  import { screens } from "./lib/screens.svelte";
  import ArtistPage from "./screens/ArtistPage.svelte";
  import Artists from "./screens/Artists.svelte";
  import Console from "./screens/Console.svelte";
  import Custom from "./screens/Custom.svelte";
  import Detail from "./screens/Detail.svelte";
  import Discard from "./screens/Discard.svelte";
  import Help from "./screens/Help.svelte";
  import Picker from "./screens/Picker.svelte";
  import Search from "./screens/Search.svelte";
  import Settings from "./screens/Settings.svelte";
  import Secret from "./screens/Secret.svelte";
  import Toast from "./screens/Toast.svelte";
  import Dialog from "./screens/Dialog.svelte";
  import FirstLaunch from "./screens/FirstLaunch.svelte";
  import Dock from "./screens/Dock.svelte";
  import Header from "./screens/Header.svelte";
  import Sidebar from "./screens/Sidebar.svelte";
  import Pick from "./screens/Pick.svelte";
  import Quit from "./screens/Quit.svelte";
  import Run from "./screens/Run.svelte";
  import Library from "./screens/Library.svelte";
  import Room from "./screens/Room.svelte";
  import Review from "./screens/Review.svelte";
  import Queue from "./screens/Queue.svelte";
  import ClearQueue from "./screens/ClearQueue.svelte";
  import sprite from "./icons.svg?raw";

  const m = $derived(app.model);
  const tracks = $derived(m.tracks);
  const library = $derived(m.library);
  const first = $derived(firstScreen(m) ? m.prompt!.prompt : null);
  const dialog = $derived(m.prompt && !first ? m.prompt.prompt : null);
  // The details drawer has something to show; a run in progress shows its own card instead.
  const running = $derived(!first && isRunning());
  const detail = $derived(
    !first && !running &&
      (m.view === "Tracks" ? m.tracks.length > 0
      : m.view === "Library" ? m.library.length > 0
      : m.view === "Found" ? screens.hits.length > 0
      : m.view === "Playlist" ? m.custom.rows.length > 0
      : m.view === "Artists" ? screens.artistRows.length > 0
      : m.view === "Pick" || m.view === "Artist"),
  );

  // A drawer with nothing to show is closed, or its Esc would swallow the key on a screen that draws none.
  $effect(() => {
    if (!detail && ui.details) ui.details = false;
  });
  // A review asked for from the library starts once the folder it opened has settled.
  // Given up once the Open has finished anywhere but that folder's tracks, so a failed one cannot start a review
  // later on its own.
  $effect(() => {
    const [want, folder, done, n, view, busy] = [screens.reviewFor, m.folder, m.done, tracks.length, m.view, m.busy];
    if (!want) return;
    if (view === "Tracks" && folder === want && done !== null && n) untrack(() => ((screens.reviewFor = null), sc.startReview()));
    else if (!busy && view !== "Tracks") screens.reviewFor = null;
  });
  // A review belongs to one folder's rows: another playlist starting, or the rows going, ends it.
  $effect(() => {
    const [review, folder, n] = [screens.review, m.folder, tracks.length];
    if (review && (folder !== review.folder || !n)) untrack(sc.endReview);
  });
  // One answer to "what is on air" for every screen, from core, which folds the forms a name can be written in.
  let airAsked = 0;
  $effect(() => {
    const [playback, library, folder, tracks] = [m.playback, m.library, m.folder, m.tracks];
    const folders = [...library.map((s) => s.path), ...(folder ? [folder] : [])];
    const ask = ++airAsked;
    void invoke<[number | null, number | null] | null>("on_air", { playback, folders, tracks }).then((got) => {
      if (ask !== airAsked) return;
      const [at, track] = got ?? [null, null];
      ui.air = { folder: at === null ? null : folders[at], track };
    });
  });
  // `N` named a list: the worker carries on and the picker is the page's, so it opens here, once.
  $effect(() => {
    const name = m.pickTracks;
    if (name === null) return;
    untrack(() => {
      app.model = { ...app.model, pickTracks: null };
      sc.openPicker(name);
    });
  });
  // Core's answers for each screen's list, asked again only when what they read changes. Untracked, or the
  // state a refresh reads and then writes would make the effect its own trigger.
  const view = $derived(m.view);
  $effect(() => {
    void [library, ui.filter, ui.only];
    // The library lists the same hits under its folders.
    if (view === "Found" || (view === "Library" && ui.filter.trim())) untrack(() => void sc.searchRefresh());
  });
  $effect(() => {
    void library;
    if (view === "Pick") untrack(() => void sc.pickRefresh());
  });
  const artistRows = $derived(m.artists.rows);
  const newReleases = $derived(m.newReleases);
  $effect(() => {
    void [artistRows, screens.artistQuery, screens.artistStarred, newReleases];
    untrack(() => void sc.artistsRefresh());
  });
  const releases = $derived(m.page.rows);
  $effect(() => {
    void [releases, screens.allKinds];
    untrack(() => void sc.releasesRefresh());
  });
  // What could earn an achievement changed; a toast waits for a calm screen.
  // A string of what the rules read, so a progress tick, which changes no status, asks nothing.
  const facts = $derived(
    JSON.stringify([library.map((s) => [s.path, s.tracks, s.kind, s.url !== null]), tracks.map((t) => t.status), m.done, m.resting, m.playback]),
  );
  $effect(() => {
    void facts;
    untrack(() => void sc.checkPrizes());
  });
  $effect(() => {
    void [screens.waiting.length, sc.calm()];
    untrack(() => sc.showPrizes());
  });

  // Core's answers to what each list shows, asked again only when what they depend on changes. A reply is
  // kept only while it still answers the latest question.
  // Each input derived on its own, so a log line or a progress tick does not ask again.
  const review = $derived(m.review);
  let asked = 0;
  $effect(() => {
    const [t, filter, id] = [tracks, ui.filter, ++asked];
    void trackRows(t, filter, review).then((rows) => {
      if (id === asked) ui.rows = rows;
    });
  });
  let askedShelves = 0;
  $effect(() => {
    const [lib, filter, only, sort, folders, id] = [library, ui.filter, ui.only, ui.sort, ui.byArtist?.[1] ?? null, ++askedShelves];
    void invoke<number[]>("shelf_rows", { library: lib, filter, only, folders, sort }).then((rows) => {
      if (id === askedShelves) ui.shelves = rows;
    });
  });

  // A cursor on a row nobody can see is a selection every key still acts on, so it goes to one that shows.
  $effect(() => {
    const shown = ui.rows.map((at) => tracks[at]?.index).filter((i): i is number => i !== undefined);
    const at = app.model.cursor;
    if (!shown.length || (at !== null && shown.includes(at))) return;
    const nearest = at === null ? shown[0] : shown.reduce((a, b) => (Math.abs(b - at) < Math.abs(a - at) ? b : a));
    app.model = { ...app.model, cursor: nearest };
  });
  $effect(() => {
    const paths = ui.shelves.map((at) => library[at]?.path);
    if (paths.length && !paths.includes(app.model.shelf ?? "")) app.model = { ...app.model, shelf: paths[0] ?? null };
  });

  // The window title follows the run, so a window you aren't looking at says how far it got.
  // Derived as a string, so the window is told only when the words change.
  const title = $derived.by(() => {
    const where = m.view === "Library" ? (library.find((s: Shelf) => s.path === m.shelf)?.name ?? "") : m.playlist;
    const how = m.view === "Library" || !tracks.length ? "" : m.done !== null ? m.stage : `${settledCount(m)}/${tracks.length}`;
    return ["earworm", where, how].filter(Boolean).join(" · ");
  });
  $effect(() => {
    void getCurrentWindow().setTitle(title);
  });

  // Cancelling the first URL prompt ends the session, as it does in the terminal.
  $effect(() => {
    if (m.quit) void quit();
  });

  hooks.restart = clearFilter;

  onMount(() => void boot());

  // Dev builds report what is on screen, for checks that cannot take a screenshot.
  $effect(() => {
    if (!import.meta.env.DEV) return;
    const report = {
      view: m.view,
      first: !!first,
      dialog: dialog ? Object.keys(dialog)[0] : null,
      note: m.prompt ? (Object.values(m.prompt.prompt)[0] as { note: string }).note : null,
      picking: m.picking !== null,
      wall: ui.shelves.map((at) => library[at]?.name),
      selected: library.find((s) => s.path === m.shelf)?.name ?? null,
      tracks: tracks.map((t) => `${t.index}:${t.status}`).join(" "),
      shown: ui.rows.length,
      mode: ui.mode,
      quitting: ui.quitting,
      help: screens.help,
      toast: screens.toast?.prizes.map((p) => p.id) ?? null,
      secret: screens.secret?.art ?? null,
      hits: screens.hits.length,
      found: screens.found?.[1] ?? null,
      pick: m.view === "Pick" ? { name: screens.pick.name, rows: screens.pick.rows.length, marks: screens.pick.marks.length, add: screens.pick.add, remove: screens.pick.remove } : null,
      custom: m.view === "Playlist" ? m.custom.rows.map((r) => r.label) : null,
      artists: m.view === "Artists" || m.view === "Artist" ? screens.artistRows.length : null,
      artist: screens.artist,
      page: m.view === "Artist" ? { name: m.page.name, section: screens.section, releases: screens.releaseRows.length, error: m.page.error } : null,
      settingsAt: m.view === "Settings" ? sc.settingRows()[screens.settingsAt]?.key : null,
      queue: m.queue,
      details: ui.details,
      byArtist: ui.byArtist?.[0] ?? null,
      filter: ui.filter,
      marked: m.marked,
      theme: app.theme?.name ?? null,
      accent: app.theme ? getComputedStyle(document.documentElement).getPropertyValue("--accent").trim() : null,
      header: m.flash ?? m.stage,
      error: app.error,
    };
    void invoke("probe", { report });
  });
</script>

<!-- A click never leaves a button holding the focus, or the next space or Enter would press it again. -->
<svelte:window onkeydown={handleKey} onpaste={windowPaste} onmousedown={(e) => (e.target as HTMLElement).closest("button") && e.preventDefault()} />

<!-- Once, for every Icon's <use>; positioned out of the body's grid. -->
{@html sprite}

<div class="shell stage">
<Sidebar />
<div class="column">
<Header />

<!-- A right-click shows what it was on in the drawer; a screen whose click opens instead handles its own. -->
<main class="app" oncontextmenu={(e) => {
  const on = (e.target as HTMLElement).closest<HTMLElement>("[data-k]");
  if (!on || e.defaultPrevented) return;
  e.preventDefault();
  // A click at the pick gate ticks the track, so the cursor is set instead: details must never change what
  // downloads.
  if (m.view === "Pick") app.model = { ...app.model, cursor: Number(on.dataset.k) };
  else on.click();
  ui.details = true;
}}>
  {#if app.error}
    <section class="view"><div class="fail"><h1>earworm could not start</h1><pre>{app.error}</pre></div></section>
  {:else if first}
    <FirstLaunch prompt={first as Extract<typeof first, { Input: unknown }>} />
  {:else if m.picking !== null}
    <Pick {press} />
  {:else if m.view === "Found"}
    <Search />
  {:else if m.view === "Playlist"}
    <Custom />
  {:else if m.view === "Pick"}
    <Picker />
  {:else if m.view === "Artists"}
    <Artists />
  {:else if m.view === "Artist"}
    <ArtistPage />
  {:else if m.view === "Settings"}
    <Settings />
  {:else if m.view === "Queue"}
    <Queue />
  {:else if running}
    <Room />
  {:else if m.view === "Tracks" && m.tracks.length}
    <Run />
  {:else}
    <Library />
  {/if}
</main>

<Dock />
</div>
</div>
{#if detail && ui.details}<div class="drawer"><Detail {press} /></div>{/if}

{#if dialog}<Dialog prompt={dialog} />{/if}
{#if ui.quitting}<Quit />{/if}
{#if screens.review && !dialog}<Review />{/if}
{#if screens.help}<Help />{/if}
{#if screens.discard}<Discard />{/if}
{#if screens.clearing}<ClearQueue />{/if}
<Toast />
{#if screens.secret}<Secret found={screens.secret} />{/if}
<Console />
