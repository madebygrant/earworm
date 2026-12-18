<script lang="ts">
  import { tick } from "svelte";
  import { hints } from "../lib/bar";
  import { handleKey } from "../lib/keys";
  import { MOVE, SHEETS, SLOT_GROUPS } from "../lib/keysheet";
  import { screens } from "../lib/screens.svelte";
  import { app } from "../lib/store.svelte";

  // A row runs by pressing its key, so the palette can never do something the keyboard cannot.
  const m = $derived(app.model);
  const [title, groups] = $derived(SHEETS[m.view]);
  const NAMED: Record<string, string> = { enter: "Enter", esc: "Escape", space: " ", tab: "Tab" };
  // The first key a row lists, as an event; moving the cursor from a list it hides is no command.
  const MOVES = new Set(MOVE.map(([keys]) => keys));
  function event(keys: string): KeyboardEventInit | null {
    if (MOVES.has(keys)) return null;
    const first = keys.split(" ")[0];
    if (first.startsWith("^") && first.length === 2) return { key: first[1], ctrlKey: true };
    if (NAMED[first]) return { key: NAMED[first] };
    return /^(F\d|.)$/u.test(first) ? { key: first } : null;
  }
  type Row = { keys: string; what: string; group: string; run: KeyboardEventInit | null };
  const rows = $derived<Row[]>([
    ...hints(m).filter(([k]) => k !== "h").map(([keys, what]) => ({ keys, what, group: "Suggested", run: event(keys) })),
    ...groups.flatMap(([group, keys]) => keys.map(([k, what]) => ({ keys: k, what, group, run: event(k) }))),
  ]);
  let query = $state("");
  const shown = $derived(rows.filter((r) => !query.trim() || `${r.what} ${r.keys} ${r.group}`.toLowerCase().includes(query.trim().toLowerCase())));
  const runnable = $derived(shown.filter((r) => r.run));
  let at = $state(0);
  const cur = $derived(runnable[Math.min(at, runnable.length - 1)] ?? null);
  const legend = $derived(
    SLOT_GROUPS.map(([slot, said]) => [slot, said, m.statuses.filter((w) => w.slot === slot).map((w) => w.desktop)] as const).filter(([, , words]) => words.length),
  );

  async function run(row: Row | null) {
    if (!row?.run) return;
    screens.help = false;
    await tick();
    void handleKey(new KeyboardEvent("keydown", row.run));
  }
  // The box keeps every key, so none of them reaches the screen underneath while the palette is up.
  function key(e: KeyboardEvent) {
    e.stopPropagation();
    if (e.key === "Escape" || ((e.metaKey || e.ctrlKey) && e.key === "k")) return e.preventDefault(), void (screens.help = false);
    if (e.key === "ArrowDown") return e.preventDefault(), void (at = Math.min(at + 1, runnable.length - 1));
    if (e.key === "ArrowUp") return e.preventDefault(), void (at = Math.max(at - 1, 0));
    if (e.key === "Enter") return e.preventDefault(), void run(cur);
  }
  $effect(() => {
    void query;
    at = 0;
  });
  const focus = (node: HTMLInputElement) => node.focus();
</script>

<div class="look"><div class="scrim" role="presentation" onclick={(e) => e.target === e.currentTarget && (screens.help = false)}>
  <div class="dialog palette" role="dialog" aria-label="Commands for the {title}">
    <input use:focus bind:value={query} onkeydown={key} placeholder="Search what you can do here" aria-label="Search commands" spellcheck="false" />
    <div class="list" role="listbox" aria-label="Commands">
      {#each shown as r, i (`${r.group}:${r.keys}:${i}`)}
        {#if i === 0 || shown[i - 1].group !== r.group}<h4>{r.group}</h4>{/if}
        <button role="option" aria-selected={r === cur} class:cur={r === cur} disabled={!r.run} onclick={() => run(r)} onmouseenter={() => r.run && (at = runnable.indexOf(r))}>
          <span>{r.what}</span><kbd>{r.keys}</kbd>
        </button>
      {:else}
        <p class="none">Nothing here matches.</p>
      {/each}
      {#if m.view === "Tracks" && !query.trim()}
        <h4>What the colours say</h4>
        <div class="legend">{#each legend as [slot, said, words] (slot)}<span><span style:color="var(--{slot})">{[...new Set(words)].join(", ")}</span> {said}</span>{/each}</div>
      {/if}
    </div>
    <p class="foot"><span><kbd>↑ ↓</kbd> choose</span><span><kbd>enter</kbd> run</span><span><kbd>esc</kbd> close</span></p>
  </div>
</div></div>
