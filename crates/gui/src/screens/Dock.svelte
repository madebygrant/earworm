<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { kurodeckOff, playerName } from "../lib/bar";
  import type { Status } from "../lib/protocol";
  import { settledCount } from "../lib/reducer";
  import { screens } from "../lib/screens.svelte";
  import { app } from "../lib/store.svelte";
  import { label, names, running, send, tone, word, working } from "../lib/ui.svelte";
  import { press } from "../lib/keys";
  import Icon from "./Icon.svelte";

  const m = $derived(app.model);
  let tally = $state<{ status: Status; n: number }[]>([]);
  const tracks = $derived(m.tracks);
  let asked = 0;
  $effect(() => {
    const id = ++asked;
    void invoke<[Status, number][] | null>("counts", { tracks }).then((counts) => {
      if (id === asked) tally = (counts ?? []).map(([status, n]) => ({ status, n }));
    });
  });
  const missing = $derived(m.library.reduce((n, s) => n + (s.kind === "Custom" ? 0 : s.missing), 0));
  const off = $derived(kurodeckOff(m));
  const active = $derived(tracks.find((t) => word(t.status)?.in_hand) ?? null);
  const following = $derived(m.follow && working() && m.view === "Tracks");
  const progress = $derived(running() ? settledCount(m) / tracks.length : null);
  // cliamp and Kurodeck can be paused from here; the system's player runs on its own.
  const player = $derived(m.playback.player === "Running");
  // Off during a run or a question: the worker would take the toggle only once it is free.
  const toggles = $derived(!working() && !m.prompt && m.picking === null && m.playback.pausable);
  const logError = $derived(m.logs.some((l) => l.includes("ERROR")));
  // The desktop's words, and only for what is news, as the tracklist says them: a settled track is just a track.
  const said = (status: Status) => (word(status)?.desktop ?? label(status)).toLowerCase();
  const news = $derived(tally.filter((t) => !word(t.status)?.quiet));
</script>

<div class="look">
  <footer class="dock">
    <div class="now">
      {#if progress !== null}
        <div class="line">
          <b>{m.playlist || "Downloading"}</b>
          {#if active}<span><span style:color={tone(active.status)}>{said(active.status)}</span> {names(active)[0]}</span>{/if}
          <span class="fill"></span>
          {#if following}<span class="muted">following</span>{/if}
          <span class="muted">{settledCount(m)} of {tracks.length}</span>
        </div>
        <span class="progress" role="progressbar" aria-valuenow={Math.round(progress * 100)}><i style:width="{progress * 100}%"></i></span>
      {:else if m.view === "Tracks" || m.picking !== null}
        <div class="line">
          {#if m.picking !== null}<span class="live">{m.marked.length} selected</span>{/if}
          {#if m.picking === null}<span>{tracks.length} {tracks.length === 1 ? "track" : "tracks"}</span>{/if}
          {#each news as t (t.status)}<span style:color={tone(t.status)}>{t.n} {said(t.status)}</span>{/each}
          {#if m.marked.length && m.picking === null}<span class="live">{m.marked.length} marked</span>{/if}
        </div>
      {:else if m.view === "Artist" && screens.section === "Releases" && m.page.loaded}
        {@const shown = screens.releaseRows.map((at) => m.page.rows[at]).filter(Boolean)}
        {@const owned = shown.filter((r) => r.have > 0 && r.of !== null && r.have >= r.of).length}
        {@const none = shown.filter((r) => r.have === 0).length}
        <div class="line"><span class="good">{owned} owned</span><span class="warn">{shown.length - owned - none} partial</span><span class="muted">{none} not here</span></div>
      {:else}
        <div class="line muted">{m.library.length} albums and playlists{#if missing}{" · "}<span class="warn">{missing} not downloaded</span>{/if}</div>
      {/if}
    </div>
    <!-- `l`, offered where a run's output is and anywhere once it holds an error, as the hint strip did. -->
    {#if m.view !== "Pick" && (logError || (m.view === "Tracks" && m.logs.length))}
      <button class="log" class:warn={logError} onclick={() => void press("l")}>{logError ? "The log has errors" : "Log"}</button>
    {/if}
    <div class="player">
      {#if player}
        <button class="round" aria-label={m.playback.playing ? "Pause" : "Play"} disabled={!toggles} onclick={() => void send("Toggle")}><Icon name={m.playback.playing ? "pause" : "play"} /></button>
        <div class="said"><b>{m.playback.track ?? "Nothing playing"}</b><span class="muted">in {playerName(m.playback)}</span></div>
      {:else if off}
        <span class="muted">Kurodeck is off</span>
      {/if}
    </div>
  </footer>
</div>
