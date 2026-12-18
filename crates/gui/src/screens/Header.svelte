<script lang="ts">
  import { back as backOf, reachable, viaLibrary } from "../lib/back";
  import { settledCount } from "../lib/reducer";
  import { enqueue, screens } from "../lib/screens.svelte";
  import { app } from "../lib/store.svelte";
  import { running, ui, working } from "../lib/ui.svelte";
  import Icon from "./Icon.svelte";

  const SPIN = "⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏";
  let tick = $state(0);
  // On its own derived, or every message would clear the interval before it fired and freeze the spinner.
  const busy = $derived(working());
  $effect(() => {
    if (!busy) return;
    const timer = setInterval(() => tick++, 90);
    return () => clearInterval(timer);
  });

  const m = $derived(app.model);
  // What is open, never what is selected: the library's cursor is the sheet's business.
  const open = $derived(
    m.view === "Library" ? ""
    : m.view === "Playlist" ? m.custom.name
    : m.view === "Pick" ? screens.pick.name
    : m.view === "Artist" ? m.page.name
    : ["Found", "Artists", "Settings", "Queue"].includes(m.view) ? ""
    : m.playlist,
  );
  // A screen's own word, which a message from a key always shows over: a refusal hidden by it reads as a dead key.
  // The library's stage is only ever "library", which the sidebar already says.
  const WORD: Partial<Record<string, string>> = { Library: "", Found: "search", Playlist: "custom playlist", Pick: "pick tracks", Artists: "", Artist: "", Settings: "", Queue: "" };
  const word = $derived(m.flash ?? (m.busy ? undefined : WORD[m.view]) ?? m.stage);
  const count = $derived(m.view !== "Tracks" || !m.tracks.length ? "" : `${settledCount(m)} of ${m.tracks.length}`);

  const reach = $derived(reachable());
  const KINDS: Record<string, string> = { null: "Home", Album: "Albums", Playlist: "Playlists", Custom: "Mixes" };
  // The sidebar says which screen is up too; the crumb adds what is open in it.
  const here = $derived(
    running() ? "Downloading"
    : m.view === "Library" ? KINDS[String(ui.only)]
    : ({ Found: "Search", Artists: "Artists", Artist: "Artists", Playlist: "Mixes", Pick: "Mixes", Settings: "Settings", Queue: "Downloads", Tracks: "Library" } as Record<string, string>)[m.view] ?? "",
  );
  const said = $derived(word.toLowerCase() === here.toLowerCase() ? "" : word);
  // The step Esc takes, as a click: the sidebar jumps to the top of a section, this goes back one.
  const back = $derived(backOf());

  // Under the crumb: a finished run's settings (a running one has them on its card), or where an empty
  // library will fill. Dropped whole rather than cut, since half a description of the run is a wrong one.
  const brief = $derived(
    !m.library.length && !m.tracks.length ? `${app.setup?.dir ?? ""} · nothing synced yet`
    : m.view === "Tracks" && !running() ? m.settings.brief.map(([name, value]) => `${name} ${value}`).join(" · ")
    : "",
  );
  let briefEl = $state<HTMLElement>();
  let fits = $state(true);
  function measure() {
    fits = true;
    requestAnimationFrame(() => (fits = !!briefEl && briefEl.scrollWidth <= briefEl.clientWidth));
  }
  $effect(() => {
    void brief;
    measure();
  });

  // One search for the library: on the library and the search screen it is `ui.filter` itself, which `/` and
  // `t` type into, and anywhere else a button that goes to the library first.
  const searching = $derived(!m.prompt && !screens.artistTyping && m.picking === null && (m.view === "Library" || m.view === "Found"));
  const hint = $derived(ui.byArtist ? `${ui.byArtist[0]}'s folders` : "Search, or paste a YouTube link");
  // A link pasted into the search is a download, as a paste anywhere else in the window is.
  function paste(e: ClipboardEvent) {
    const text = e.clipboardData?.getData("text") ?? "";
    if (!/https?:\/\/\S*(youtube\.com|youtu\.be)/i.test(text)) return;
    e.preventDefault();
    void enqueue(text);
  }
  let box = $state<HTMLInputElement>();
  // The keys say when the box has them: `/` focuses it, and Enter or Esc hands them back to the screen.
  $effect(() => {
    if (!box) return;
    if (ui.typing) box.focus();
    else if (document.activeElement === box) box.blur();
  });

</script>

<svelte:window onresize={measure} />

<div class="look">
  <header data-tauri-drag-region>
    <div class="crumb" data-tauri-drag-region>
      <div class="line" data-tauri-drag-region>
        {#if back}<button class="up" onclick={back.go}>‹ {back.label}</button>{/if}
        <span class="where">{here}{#if open}{" / "}<b>{open}</b>{/if}{#if said}{" · "}{said}{/if}</span>
        {#if busy && !m.flash}<span class="spin">{SPIN[tick % SPIN.length]}</span>{/if}
        {#if count}<span class="count">{count}</span>{/if}
      </div>
      {#if brief}<div class="brief" bind:this={briefEl} style:visibility={fits ? "visible" : "hidden"} style:height={fits ? null : "0"}>{brief}</div>{/if}
    </div>
    <div class="tools">
      {#if searching}
        <label class="search on"><Icon name="search" /><input bind:this={box} bind:value={ui.filter} placeholder={hint} spellcheck="false"
          aria-label="Search your music, or paste a YouTube link" onpaste={paste} onfocus={() => (ui.typing = true)} onblur={() => (ui.typing = false)} />
          {#if ui.filter}<button class="x" aria-label="Clear the search" onclick={() => ((ui.filter = ""), (ui.typing = false))}>✕</button>{/if}<kbd class="hint">⌘K</kbd></label>
      {:else}
        <button class="search" disabled={!reach} onclick={() => void viaLibrary(() => (ui.typing = true))}><Icon name="search" /><span>{hint}</span></button>
      {/if}
      <button class="icon" class:on={ui.details} aria-pressed={ui.details} title="Details (⌘I)" aria-label="Details" onclick={() => (ui.details = !ui.details)}><span aria-hidden="true">i</span></button>
    </div>
  </header>
</div>
