<script lang="ts">
  import { back as backOf, free as isFree, goLibrary } from "../lib/back";
  import type { IconName } from "../lib/icons";
  import { press } from "../lib/keys";
  import { settledCount } from "../lib/reducer";
  import { leaveSettings, openQueue, screens } from "../lib/screens.svelte";
  import { app } from "../lib/store.svelte";
  import { running, send, ui, working } from "../lib/ui.svelte";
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
  // The library's stage is only ever "library", which the pill already says.
  const WORD: Partial<Record<string, string>> = { Library: "", Found: "search", Playlist: "custom playlist", Pick: "pick tracks", Artists: "", Artist: "", Settings: "", Queue: "" };
  const word = $derived(m.flash ?? (m.busy ? undefined : WORD[m.view]) ?? m.stage);
  const count = $derived(m.view !== "Tracks" || !m.tracks.length ? "" : `${settledCount(m)} of ${m.tracks.length}`);

  type Pill = { name: string; icon: IconName; on: boolean; go: (() => void) | null };
  // Each pill presses the key that screen answers, so a click is never something the keyboard cannot do.
  // The run's chip opens its folder, as Enter on that folder in the library does.
  // A question, a focused box or the pick gate has the keys, and Esc there means something else entirely.
  const free = $derived(isFree());
  // Settings sits over another screen, so a pill there is judged from that screen and leaves settings first.
  const at = $derived(m.view === "Settings" ? screens.settingsBack : m.view);
  const library = $derived(free && at === "Library");
  const narrowed = $derived(!!(ui.only || ui.filter || ui.byArtist));
  // Only where Esc lands on the library: on a run it first clears a filter or marks, and is refused while working.
  const toLibrary = $derived(
    free && (["Found", "Artists", "Playlist"].includes(at) || (at === "Artist" && !m.searching) || (at === "Library" && (narrowed || m.view === "Settings"))
      || (at === "Tracks" && !ui.filter && !m.review && !m.marked.length && !working() && m.library.length > 0)),
  );
  const out = (go: () => void) => () => {
    if (m.view === "Settings") leaveSettings();
    // Back on the library, the Library pill has arrived; anywhere else it still has to press Esc.
    if (go === toLib && app.model.view === "Library" && !narrowed) return;
    go();
  };
  // On the library the pill's Esc clears the narrowing; from anywhere else it goes straight there, since Esc
  // could stop on the way, at an artists query or the search a folder was opened from.
  const toLib = async () => (app.model.view === "Library" ? press("Escape") : goLibrary());
  // The header's search and Add playlist are the library's `/` and `n`, from wherever the library can be reached.
  const reach = $derived(library || toLibrary);
  async function viaLibrary(then: () => void) {
    if (app.model.view === "Settings") leaveSettings();
    if (app.model.view !== "Library") await toLib();
    if (app.model.view === "Library") then();
  }
  const back = $derived(backOf());

  // The last download, as a chip rather than a pill: a run is started by syncing a link, never gone to,
  // so the chip appears once there is one and leads back to its folder from anywhere else.
  const run = $derived(m.run && (!m.run.done || m.library.some((s) => s.path === m.run!.folder) || m.folder === m.run.folder) ? m.run : null);
  const runHere = $derived(!!run && at === "Tracks" && m.folder === run.folder);
  // Lit, the chip names the folder and counts it, so the crumb says only what the run is doing.
  const runOn = $derived((runHere && m.view !== "Settings") || running());
  const runGo = $derived(
    !run || !free || runOn ? null
    : runHere ? leaveSettings
    : working() || !run.folder ? null
    : () => {
        if (m.view === "Settings") leaveSettings();
        void send({ Open: [run.folder!, null] });
      },
  );
  const live = $derived(!!run && !run.done && m.folder === run.folder && m.tracks.length > 0);
  const runSaid = $derived(
    !run ? "" : live ? `${settledCount(m)} of ${m.tracks.length}` : !run.done ? "starting"
    : !run.ok ? "failed" : run.failed ? `${run.failed} failed` : run.look ? `${run.look} to look at` : "done",
  );
  const runTone = $derived(run?.done && (!run.ok || run.failed) ? "error" : run?.done && run.look ? "warn" : "");

  const pills = $derived<Pill[]>([
    // A folder opened from the library is the library's; only the run's own folder is the chip's.
    { name: "Library", icon: "library", on: m.view === "Found" || (m.view === "Library" && ui.only !== "Custom") || (m.view === "Tracks" && m.tracks.length > 0 && !runOn), go: toLibrary ? out(toLib) : null },
    { name: "Artists", icon: "artists", on: m.view === "Artists" || m.view === "Artist", go: library ? out(() => press("b")) : null },
    { name: "Playlists", icon: "playlists", on: m.view === "Playlist" || m.view === "Pick" || (m.view === "Library" && ui.only === "Custom"), go: library ? out(showCustom) : null },
  ]);
  const settingsGo = $derived(m.view === "Settings" ? (free ? leaveSettings : null) : free && m.view !== "Pick" ? () => press(",") : null);
  // Before a link has any tracks, no pill is lit and the screen is the run's.
  const here = $derived(runOn ? "Run" : m.view === "Queue" ? "Queue" : m.view === "Settings" ? "Settings" : (pills.find((p) => p.on)?.name ?? (m.view === "Tracks" ? "Run" : "Library")));
  // The pill already names the screen, so its own word is not said again.
  const said = $derived(word.toLowerCase() === here.toLowerCase() ? "" : word);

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
  const hint = $derived(ui.byArtist ? `${ui.byArtist[0]}'s folders` : "Search albums, playlists and tracks");
  let box = $state<HTMLInputElement>();
  // The keys say when the box has them: `/` focuses it, and Enter or Esc hands them back to the screen.
  $effect(() => {
    if (!box) return;
    if (ui.typing) box.focus();
    else if (document.activeElement === box) box.blur();
  });

  // `a` walks the kinds to the same place; the pill goes straight there.
  function showCustom() {
    ui.only = "Custom";
  }
</script>

<svelte:window onresize={measure} />

<div class="look">
  <header data-tauri-drag-region>
    <div class="logo" data-tauri-drag-region><i></i>earworm</div>
    <div class="crumb" data-tauri-drag-region>
      <div class="line" data-tauri-drag-region>
        {#if runOn}
          <span class="where">{word || "Run"}</span>
        {:else}
          <!-- The crumb's first word goes back where the back link does, when there is somewhere to go. -->
          <span class="where">{#if open && back}<button class="up" onclick={back.go}>{back.label}</button>{:else}{here}{/if}{#if open}{" / "}<b>{open}</b>{/if}{#if said}{" · "}{said}{/if}</span>
        {/if}
        {#if busy && !m.flash}<span class="spin">{SPIN[tick % SPIN.length]}</span>{/if}
        {#if count && !runOn}<span class="count">{count}</span>{/if}
      </div>
      {#if brief}<div class="brief" bind:this={briefEl} style:visibility={fits ? "visible" : "hidden"} style:height={fits ? null : "0"}>{brief}</div>{/if}
    </div>
    <nav class="pills" aria-label="Screens">
      {#each pills as p (p.name)}
        <button class:on={p.on} aria-current={p.on} title={p.name} disabled={!p.go && !p.on} onclick={() => p.go?.()}><Icon name={p.icon} /><span>{p.name}</span></button>
      {/each}
    </nav>
    <div class="tools">
      {#if run}
        <button class="run" class:on={runOn} aria-current={runOn} title={runOn ? "this run" : `back to the run: ${run.name}`} disabled={!runGo && !runOn} onclick={() => runGo?.()}>
          <Icon name="run" /><span class="name">{run.name}</span><span class="said {runTone}">{runSaid}</span>
          {#if live}<span class="progress"><i style:width="{(100 * settledCount(m)) / m.tracks.length}%"></i></span>{/if}
        </button>
      {/if}
      <!-- The queue's chip: `Q` from the keyboard, a click from the mouse, and gone when nothing waits. -->
      {#if m.queue.length || m.view === "Queue"}
        <button class="run" class:on={m.view === "Queue"} aria-current={m.view === "Queue"} title="links waiting to download" disabled={!free} onclick={() => (m.view === "Queue" ? null : openQueue())}>
          <Icon name="link" /><span class="name">Queue</span><span class="said">{m.queue.length} waiting</span>
        </button>
      {/if}
      {#if searching}
        <label class="search on"><Icon name="search" /><input bind:this={box} bind:value={ui.filter} placeholder={hint} spellcheck="false"
          aria-label="Search albums, playlists and tracks" onfocus={() => (ui.typing = true)} onblur={() => (ui.typing = false)} />
          {#if ui.filter}<button class="x" aria-label="Clear the search" onclick={() => ((ui.filter = ""), (ui.typing = false))}>✕</button>{/if}</label>
      {:else}
        <button class="search" disabled={!reach} onclick={() => void viaLibrary(() => (ui.typing = true))}><Icon name="search" /><span>{hint}</span></button>
      {/if}
      <button class="add" disabled={!reach || working()} onclick={() => void viaLibrary(() => void press("n"))}><Icon name="plus" /><span>Add playlist</span></button>
      <button class="icon" class:on={m.view === "Settings"} title="Settings" aria-label="Settings" aria-current={m.view === "Settings"} disabled={!settingsGo} onclick={() => settingsGo?.()}><Icon name="settings" /></button>
    </div>
  </header>
</div>
