<script lang="ts">
  import Back from "./Back.svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { onMount } from "svelte";
  import type { SettingRow } from "../lib/protocol";
  import { GROUPS, screens, setSetting, settingRows } from "../lib/screens.svelte";
  import { app, walkTheme } from "../lib/store.svelte";

  // Grouped as the config is, each row in words with its control. A click sets the cursor and does what Enter
  // does there, or names a format or player outright; every change still goes through the worker.
  const rows = $derived(settingRows());
  const groups = $derived(GROUPS.map(([group, title]) => ({ group, title, rows: rows.map((r, i) => [i, r] as const).filter(([, r]) => r.group === group) })).filter((g) => g.rows.length));
  let formats = $state<[string, string][]>([]);
  let players = $state<["cliamp" | "system" | "kurodeck", string][]>([]);
  onMount(async () => {
    formats = (await invoke<[string, string][] | null>("formats")) ?? [];
    players = (await invoke<["cliamp" | "system" | "kurodeck", string][] | null>("players")) ?? [];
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
  function jump(group: string) {
    list?.querySelector(`[data-g="${group}"]`)?.scrollIntoView({ block: "start", behavior: "smooth" });
  }
</script>

<section class="view walled">
  <div class="look">
    <Back />
    <div class="settings">
      <nav aria-label="Settings sections">
        {#each groups as g (g.group)}
          <button class:on={rows[screens.settingsAt]?.group === g.group} onclick={() => jump(g.group)}>{g.title}</button>
        {/each}
      </nav>
      <div class="scroll" bind:this={list}>
        <h1>Settings</h1>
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
                {#if v === "Theme"}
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
