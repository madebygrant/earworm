<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { onMount } from "svelte";
  import type { SettingRow } from "../lib/protocol";
  import { GROUPS, screens, setSetting, settingRows } from "../lib/screens.svelte";
  import { app, pickTheme, walkTheme } from "../lib/store.svelte";

  // Four tabs, as a Mac app's settings have, over core's groups. The keys walk every row in core's order, so
  // the tab shown is the one holding the row under the cursor, and a tab clicked puts the cursor on its first.
  const TABS: [string, SettingRow["group"][]][] = [["General", ["App"]], ["Downloads", ["Downloads"]], ["Tagging", ["Identify", "Extras"]], ["Appearance", ["Appearance"]]];
  const rows = $derived(settingRows());
  const tab = $derived(TABS.find(([, groups]) => groups.includes(rows[screens.settingsAt]?.group)) ?? TABS[1]);
  const groups = $derived(
    GROUPS.filter(([group]) => tab[1].includes(group))
      .map(([group, title]) => ({ group, title, rows: rows.map((r, i) => [i, r] as const).filter(([, r]) => r.group === group) }))
      .filter((g) => g.rows.length),
  );
  function open([, groups]: [string, SettingRow["group"][]]) {
    const at = rows.findIndex((r) => groups.includes(r.group));
    if (at >= 0) screens.settingsAt = at;
  }
  let swatches = $state<[string, string, string, string][]>([]);
  let formats = $state<[string, string][]>([]);
  let players = $state<["cliamp" | "system" | "kurodeck", string][]>([]);
  onMount(async () => {
    formats = (await invoke<[string, string][] | null>("formats")) ?? [];
    players = (await invoke<["cliamp" | "system" | "kurodeck", string][] | null>("players")) ?? [];
    swatches = (await invoke<[string, string, string, string][] | null>("theme_swatches")) ?? [];
  });

  const value = (r: SettingRow) => r.value as Record<string, unknown> | "Theme";
  const flagged = (r: SettingRow) => r.source === "Flag";
  function act(i: number, r: SettingRow, to?: string) {
    screens.settingsAt = i;
    void setSetting(r, walkTheme, to);
  }
  const WHEN = { NextRun: "", Now: "", NextStart: " From the next start." };

  // The row under the cursor stays in view as the keys walk it.
  let list = $state<HTMLElement>();
  $effect(() => {
    void screens.settingsAt;
    list?.querySelector(`[data-k="${screens.settingsAt}"]`)?.scrollIntoView({ block: "nearest" });
  });
</script>

<section class="view walled">
  <div class="look">
    <div class="settings tabbed">
      <div class="scroll" bind:this={list}>
        <h1>Settings</h1>
        <div class="tabs" role="tablist" aria-label="Settings">
          {#each TABS as t (t[0])}
            <button role="tab" aria-selected={tab[0] === t[0]} class:on={tab[0] === t[0]} onclick={() => open(t)}>{t[0]}</button>
          {/each}
        </div>
        {#each groups as g (g.group)}
          <section class="card group" data-g={g.group}>
            <h2>{g.title}</h2>
            {#each g.rows as [i, r] (r.key)}
              {@const v = value(r)}
              <div class="row" class:cur={i === screens.settingsAt} data-k={i} role="presentation" onclick={() => (screens.settingsAt = i)}>
                <div class="words">
                  <div class="label">{r.label}</div>
                  <div class="help">{r.what}.{WHEN[r.when]}{#if flagged(r)}{" "}<span class="warn">Set on the command line.</span>{/if}</div>
                </div>
                {#if v === "Theme" && swatches.length}
                  <div class="swatches" role="radiogroup" aria-label={r.label}>
                    {#each swatches as [name, ground, text, accent] (name)}
                      <button role="radio" aria-checked={app.theme?.name === name} class:on={app.theme?.name === name} onclick={() => ((screens.settingsAt = i), void pickTheme(name))}>
                        <span class="chip" style:background={ground} style:color={text}><i style:background={accent}></i>Aa</span>{name}
                      </button>
                    {/each}
                  </div>
                {:else if v === "Theme"}
                  <span class="muted">{app.theme?.name ?? ""}</span>
                  <button class="plain" onclick={() => act(i, r)}>Next theme</button>
                {:else if "Switch" in v}
                  <button class="switch" role="switch" aria-checked={!!v.Switch} aria-label={r.label} disabled={flagged(r)} onclick={() => act(i, r)}><i></i></button>
                {:else if "Format" in v}
                  <div class="seg" role="radiogroup" aria-label={r.label}>
                    {#each formats as [name] (name)}
                      <button role="radio" aria-checked={v.Format === name} class:on={v.Format === name} class="caps" disabled={flagged(r)} onclick={() => v.Format !== name && act(i, r, name)}>{name}</button>
                    {/each}
                  </div>
                {:else if "Player" in v}
                  <div class="seg" role="radiogroup" aria-label={r.label}>
                    {#each players as [choice, label] (choice)}
                      <button role="radio" aria-checked={v.Player === choice} class:on={v.Player === choice} disabled={flagged(r)} onclick={() => v.Player !== choice && act(i, r, choice)}>{label}</button>
                    {/each}
                  </div>
                {:else}
                  <button class="plain" onclick={() => act(i, r)}>{String(Object.values(v)[0] ?? "") || "none"}</button>
                {/if}
              </div>
            {/each}
          </section>
        {/each}
      </div>
    </div>
  </div>
</section>
