<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { free as isFree, reachable, viaLibrary } from "../lib/back";
  import type { IconName } from "../lib/icons";
  import { press } from "../lib/keys";
  import type { Attention, Kind } from "../lib/protocol";
  import { settledCount } from "../lib/reducer";
  import { leaveSettings, openQueue, screens } from "../lib/screens.svelte";
  import { app } from "../lib/store.svelte";
  import { running, send, ui, working } from "../lib/ui.svelte";
  import Icon from "./Icon.svelte";

  // Each item does what a key does: `a` walks the kinds, `b` the artists, `Q` the queue, `,` settings.
  const m = $derived(app.model);
  const free = $derived(isFree());
  const reach = $derived(reachable());
  const at = $derived(m.view === "Settings" ? screens.settingsBack : m.view);
  const onLibrary = $derived((m.view === "Library" || m.view === "Found") && !running());

  const count = (kind: Kind | null) => m.library.filter((s) => (kind === null ? true : kind === "Playlist" ? !["Album", "Custom"].includes(s.kind ?? "") : s.kind === kind)).length;
  type Item = { name: string; icon: IconName; only: Kind | null; n: number };
  const kinds = $derived<Item[]>([
    { name: "Home", icon: "library", only: null, n: 0 },
    { name: "Albums", icon: "album", only: "Album", n: count("Album") },
    { name: "Playlists", icon: "playlist", only: "Playlist", n: count("Playlist") },
    { name: "Mixes", icon: "custom", only: "Custom", n: count("Custom") },
  ]);
  const show = (only: Kind | null) => void viaLibrary(() => ((ui.only = only), (ui.byArtist = null)));

  // Core's attention list, counted here; the library is where each problem is fixed.
  let attention = $state<Attention[]>([]);
  const library = $derived(m.library);
  $effect(() => {
    void invoke<Attention[] | null>("attention", { library }).then((rows) => (attention = rows ?? []));
  });
  // Albums and playlists that want you, as Home lists them, not the tracks inside them.
  const problems = $derived(attention.length);

  // The last download reopens its folder, as Enter on it in the library does.
  const run = $derived(m.run && (!m.run.done || m.library.some((s) => s.path === m.run!.folder) || m.folder === m.run.folder) ? m.run : null);
  const runHere = $derived(!!run && at === "Tracks" && m.folder === run.folder);
  const live = $derived(!!run && !run.done && m.folder === run.folder && m.tracks.length > 0);
  const runSaid = $derived(
    !run ? "" : live ? `${settledCount(m)} of ${m.tracks.length}` : !run.done ? "starting"
    : !run.ok ? "failed" : run.failed ? `${run.failed} failed` : run.look ? `${run.look} to review` : "done",
  );
  // The run being downloaded is still in `tracks` under the queue or settings, so going back to it is a view
  // change; a finished one is opened from disk, which waits until nothing is working.
  const runOpen = $derived(!!run && m.folder === run.folder && m.tracks.length > 0);
  function openRun() {
    if (!run) return;
    if (app.model.view === "Settings") leaveSettings();
    if (runOpen) return void (app.model = { ...app.model, view: "Tracks" });
    if (!working() && run.folder) void send({ Open: [run.folder, null] });
  }

  const add = () => void viaLibrary(() => void press("n"));
  const toArtists = () => void viaLibrary(() => void press("b"));
  const toQueue = () => (m.view === "Settings" ? (leaveSettings(), openQueue()) : openQueue());
  const toSettings = () => (m.view === "Settings" ? leaveSettings() : press(","));
</script>

<div class="look">
  <nav class="side" aria-label="earworm">
    <div class="logo" data-tauri-drag-region><i></i>earworm</div>
    <button class="add" disabled={!reach || working()} onclick={add}><Icon name="plus" /><span>Add from YouTube</span></button>

    <h2>Your music</h2>
    {#each kinds as k (k.name)}
      <button class:on={onLibrary && ui.only === k.only} aria-current={onLibrary && ui.only === k.only} disabled={!reach} onclick={() => show(k.only)}>
        <Icon name={k.icon} /><span class="name">{k.name}</span>{#if k.n}<span class="n">{k.n}</span>{/if}
      </button>
    {/each}
    <button class:on={at === "Artists" || at === "Artist"} aria-current={at === "Artists" || at === "Artist"} disabled={!reach} onclick={toArtists}>
      <Icon name="artists" /><span class="name">Artists</span>
    </button>

    <h2>Activity</h2>
    <button class:on={m.view === "Queue"} aria-current={m.view === "Queue"} disabled={!free || m.view === "Pick"} onclick={toQueue}>
      <Icon name="link" /><span class="name">Downloads</span>{#if working() && m.tracks.length}<span class="dot" aria-label="downloading"></span>{/if}{#if m.queue.length}<span class="n">{m.queue.length}</span>{/if}
    </button>
    {#if run}
      <button class="sub" class:on={runHere || running()} disabled={!free || (working() && !runOpen)} onclick={openRun} title={run.name}>
        <span class="name">{run.name}</span><span class="n" class:warn={run.done && run.look} class:error={run.done && (!run.ok || run.failed)}>{runSaid}</span>
      </button>
    {/if}
    <button disabled={!reach} onclick={() => show(null)}>
      <Icon name="missing" /><span class="name">Needs attention</span>{#if problems}<span class="badge">{problems}</span>{/if}
    </button>

    <span class="fill"></span>
    <button class:on={m.view === "Settings"} aria-current={m.view === "Settings"} disabled={!free || m.view === "Pick" || m.picking !== null} onclick={toSettings}>
      <Icon name="settings" /><span class="name">Settings</span>
    </button>
  </nav>
</div>
