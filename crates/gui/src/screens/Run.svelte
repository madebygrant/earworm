<script lang="ts">
  import { convertFileSrc } from "@tauri-apps/api/core";
  import { untrack } from "svelte";
  import { press } from "../lib/keys";
  import type { Track } from "../lib/protocol";
  import { app } from "../lib/store.svelte";
  import { startReview } from "../lib/screens.svelte";
  import { markSeen, seen } from "../lib/tips";
  import { clock } from "../lib/run";
  import { ago } from "../lib/wall";
  import { askThumbs, canCommand, label, names, REVEAL, send, tone, ui, word, working } from "../lib/ui.svelte";
  import Art from "./Art.svelte";
  import FilterBox from "./FilterBox.svelte";
  import Icon from "./Icon.svelte";
  import TrackRow from "./TrackRow.svelte";
  import Wall from "./Wall.svelte";

  const m = $derived(app.model);
  const shown = $derived(ui.rows.map((at) => m.tracks[at]).filter(Boolean));
  const slot = (t: Track) => word(t.status)?.slot ?? "text";
  const thumb = (t: Track) => (t.path ? (m.thumbs[t.path] ?? null) : null);

  function pick(t: Track) {
    app.model = { ...app.model, cursor: t.index, follow: false };
  }

  // Covers once nothing else is running: the worker serves these between commands, never during a run.
  const tracks = $derived(m.tracks);
  const done = $derived(m.done !== null && !working());
  const artwork = $derived(m.artwork);
  $effect(() => {
    void artwork;
    if (!done) return;
    const want = tracks.filter((t) => t.path && word(t.status)?.settled).map((t) => t.path!);
    untrack(() => askThumbs(want));
  });

  // Once, on the first download to finish with tracks to fix: where they are and the keys that fix them.
  let tip = $state(!seen("first-run"));
  const fix = $derived(m.run && m.run.done && m.run.ok && m.folder === m.run.folder ? m.run.look + m.run.failed : 0);
  const showTip = $derived(tip && done && fix > 0);
  function gotIt() {
    tip = false;
    markSeen("first-run");
  }
  // Pressing `v` is doing what the tip says, so it has been read. `review` on its own, or every message re-runs this.
  const review = $derived(m.review);
  $effect(() => {
    if (review && showTip) gotIt();
  });

  const narrowed = $derived(!!ui.filter || m.review);

  // An album reads as a record: its sleeve and what can be done with it, then a numbered tracklist. A playlist
  // keeps the wall, since each of its tracks has its own sleeve.
  const shelf = $derived(m.library.find((s) => s.path === m.folder) ?? null);
  const album = $derived(shelf?.kind === "Album");
  const unconfirmed = $derived(m.tracks.filter((t) => word(t.status)?.unconfirmed).length);
  const failed = $derived(m.tracks.filter((t) => t.status === "Failed").length);
  const minutes = $derived(Math.round(m.tracks.reduce((n, t) => n + t.duration, 0) / 60));
  const meta = $derived(shelf ? [shelf.year, `${m.tracks.length} ${m.tracks.length === 1 ? "track" : "tracks"}`, minutes ? `${minutes} min` : null, shelf.synced ? `synced ${ago(shelf.synced)}` : "never synced"].filter(Boolean).join(" · ") : "");
  const can = $derived(canCommand());
  // A track's state only when it is wrong, in the desktop's words.
  // This album is what the player has loaded, so its Play pauses and resumes rather than starting it again.
  const onAir = $derived(!!shelf && m.playback.pausable && m.playback.folder === shelf.path);
  // The row whose file the player has loaded, and whether it is playing or paused there.
  const air = (t: Track): "playing" | "paused" | null =>
    !!t.path && t.path === m.playback.file && m.playback.player === "Running" ? (m.playback.playing ? "playing" : "paused") : null;
  const flag = (t: Track) => (word(t.status)?.quiet ? "" : (word(t.status)?.desktop ?? label(t.status)));
  const errorLine = (line: string) => (line.includes("ERROR") ? "error" : line.includes("WARNING") ? "warn" : "");
  const pad = (n: number) => String(n).padStart(2, "0");
</script>

<section class="view walled">
  <div class="look">
    {#if album && shelf}
      <header class="masthead album">
        <span class="sleeve"><Art {shelf} /></span>
        <div class="words">
          <span class="kicker">Album</span>
          <h1>{shelf.title || shelf.name}</h1>
          <div>{#if shelf.artist}<b>{shelf.artist}</b>{" · "}{/if}<span class="muted">{meta}</span></div>
          <div class="acts">
            {#if onAir}
              <button class="go" disabled={!can} onclick={() => void send("Toggle")}><Icon name={m.playback.playing ? "pause" : "play"} />{m.playback.playing ? "Pause" : "Resume"}</button>
            {:else if m.playback.playable}<button class="go" disabled={!can} onclick={() => press("p")}><Icon name="play" />Play</button>{/if}
            <button class="pill" disabled={!can} onclick={() => press("S")}>{shelf.url ? "Check for new tracks" : "Link to YouTube…"}</button>
            <button class="pill" disabled={!can} onclick={() => void send({ Reveal: shelf.path })}>{REVEAL}</button>
            <button class="pill" disabled={!can} onclick={() => void send({ Export: { Folder: shelf.path } })}>Export</button>
          </div>
        </div>
      </header>
      {#if unconfirmed && done}
        <div class="look-bar">
          <b>{unconfirmed} {unconfirmed === 1 ? "track wasn't" : "tracks weren't"} confirmed.</b>
          <span class="muted">Their tags are earworm's best guess from the video titles.</span>
          <button class="go" disabled={!can} onclick={() => startReview()}>Review {unconfirmed} {unconfirmed === 1 ? "track" : "tracks"}</button>
        </div>
      {/if}
      {#if failed && done}
        <div class="look-bar bad">
          <b>{failed} {failed === 1 ? "download" : "downloads"} failed.</b>
          <span class="muted">The log says why.</span>
          <button disabled={!can} onclick={() => press("r")}>Retry</button>
        </div>
      {/if}
      {#if ui.typing || ui.filter}
        <div class="toolbar"><FilterBox bind:value={ui.filter} typing={ui.typing} placeholder="filter tracks" count={narrowed ? `${shown.length} of ${m.tracks.length}` : ""} /></div>
      {/if}
    {:else}
    <div class="toolbar">
      <div class="seg" role="group" aria-label="Show">
        <button class:on={!m.review} aria-pressed={!m.review} disabled={ui.typing} onclick={() => m.review && press("v")}>All</button>
        <button class:on={m.review} aria-pressed={m.review} disabled={ui.typing} onclick={() => !m.review && press("v")}>Unconfirmed</button>
      </div>
      <div class="seg3" role="group" aria-label="view">
        <button class:on={ui.mode === "tiles"} title="tiles" aria-pressed={ui.mode === "tiles"} onclick={() => (ui.mode = "tiles")}><Icon name="library" /></button>
        <button class:on={ui.mode === "list"} title="list" aria-pressed={ui.mode === "list"} onclick={() => (ui.mode = "list")}><Icon name="list" /></button>
      </div>
      <button class="pill" disabled={ui.typing} onclick={() => press("n")}>Next unconfirmed</button>
      <FilterBox bind:value={ui.filter} typing={ui.typing} placeholder="filter tracks" count={narrowed ? `${shown.length} of ${m.tracks.length}` : ""} />
    </div>
    {/if}
    {#if showTip}
      <div class="card tip">
        <div>
          <b>{fix} {fix === 1 ? "track wants" : "tracks want"} a look.</b>
          The lookups could not confirm {fix === 1 ? "it" : "them"}. Show just those, then on each one search again or fix the tags by hand.
          <div class="foot">
            <span><kbd>v</kbd>worth a look</span><span><kbd>n</kbd>next one</span><span><kbd>T</kbd>search again</span><span><kbd>e</kbd>edit tags</span>
            {#if m.run?.failed}<span><kbd>r</kbd>retry the failed</span>{/if}
          </div>
        </div>
        <button onclick={gotIt}>Got it</button>
      </div>
    {/if}
    {#if shown.length && album}
      <Wall at={String(m.cursor ?? "")} list>
        {#snippet head()}<tr><th>#</th><th>Title</th><th></th><th class="n">Time</th></tr>{/snippet}
        {#each shown as t (t.index)}
          {@const [title, artist] = names(t)}
          {@const on = air(t)}
          <tr class="tracklist" class:cur={t.index === m.cursor} class:onair={!!on} data-k={t.index} onclick={() => pick(t)}>
            <td class="a">{#if on}<span class="air" title={on === "playing" ? "Playing" : "Paused"}><Icon name={on === "playing" ? "play" : "pause"} /></span>{:else if m.marked.includes(t.index)}<span title="marked"><Icon name="mark" /></span>{:else}{t.index}{/if}</td>
            <td><span class="t">{title}</span>{#if artist && artist !== shelf?.artist} <span class="a">{artist}</span>{/if}</td>
            <td class="status" style:color={tone(t.status)}>{flag(t)}</td>
            <td class="a n">{clock(t.duration)}</td>
          </tr>
        {/each}
      </Wall>
    {:else if shown.length}
      <Wall at={String(m.cursor ?? "")} list={ui.mode === "list"}>
        {#snippet head()}<tr><th>#</th><th></th><th>track</th><th>confidence</th><th>status</th><th>source</th><th>length</th></tr>{/snippet}
        {#each shown as t (t.index)}
          {@const [title, artist] = names(t)}
          {@const marked = m.marked.includes(t.index)}
          {#if ui.mode === "list"}
            <TrackRow num={t.index} word={flag(t)} color={tone(t.status)} {title} {artist} source={t.source}
              score={t.score} duration={t.duration} thumb={thumb(t)} cur={t.index === m.cursor} {marked} air={air(t)} onpick={() => pick(t)} />
          {:else}
            {@const art = thumb(t)}
            {@const on = air(t)}
            <div class="s" class:empty={!art} class:error={slot(t) === "error"} class:gone={t.status === "Gone"} class:cur={t.index === m.cursor} class:onair={!!on}
              data-k={t.index} role="button" tabindex="-1" onclick={() => pick(t)} onkeydown={() => {}}>
              {#if art}<img src={convertFileSrc(art)} alt="" />{:else}{slot(t) === "error" ? "!" : pad(t.index)}{/if}
              {#if flag(t)}<span class="st {slot(t)}">{flag(t)}</span>{/if}
              {#if on}<span class="kind air" title={on === "playing" ? "Playing" : "Paused"}><Icon name={on === "playing" ? "play" : "pause"} /></span>
              {:else if marked}<span class="kind" title="marked"><Icon name="mark" /></span>{/if}
              <div class="cap">{title}<small>{artist}</small></div>
            </div>
          {/if}
        {/each}
      </Wall>
    {:else}
      <p class="none">Nothing here matches. Esc clears it.</p>
    {/if}
  </div>
  {#if ui.logs}
    <div class="log" class:tall={ui.logsTall}>
      {#each m.logs as line, i (i)}<div class={errorLine(line)}>{line}</div>{/each}
    </div>
  {/if}
</section>
