<script lang="ts">
  import { convertFileSrc } from "@tauri-apps/api/core";
  import { endReview, reviewOthers, reviewStep, reviewTrack, reviewType, reviewUse, screens } from "../lib/screens.svelte";
  import { app } from "../lib/store.svelte";
  import { label, tone } from "../lib/ui.svelte";

  const m = $derived(app.model);
  const r = $derived(screens.review!);
  const t = $derived(reviewTrack());
  const answer = $derived(t && m.candidates?.index === t.index ? m.candidates.rows : null);
  const others = $derived((void answer, reviewOthers()));
  const thumb = $derived(t?.path ? m.thumbs[t.path] : undefined);
  const why = $derived(t?.note || (t ? `${label(t.status)} · ${t.source || "no source"}` : ""));
</script>

<div class="look"><div class="review" role="dialog" aria-label="Review unconfirmed tracks">
  <header>
    <button class="plain" onclick={endReview}>Done</button>
    <div class="title"><b>Reviewing {m.playlist}</b><span class="muted">Tracks nothing could confirm. Your choice is written into the file.</span></div>
    <span class="fill"></span>
    <div class="steps" aria-hidden="true">{#each r.indices as _, i (i)}<i class:done={i < r.at} class:now={i === r.at}></i>{/each}</div>
    <span class="count">{r.at + 1} of {r.indices.length}</span>
  </header>

  {#if t}
    <div class="pair">
      <section>
        <h2>What YouTube called it</h2>
        <div class="card">
          <b class="was">{t.was || t.name}</b>
          <span class="muted">{Math.floor(t.duration / 60)}:{String(t.duration % 60).padStart(2, "0")}{#if t.path} · {t.path.split("/").pop()}{/if}</span>
        </div>
      </section>
      <span class="arrow" aria-hidden="true">→</span>
      <section>
        <h2>What earworm made of it</h2>
        <div class="card found">
          <div class="match">
            <span class="cover">{#if thumb}<img src={convertFileSrc(thumb)} alt="" />{/if}</span>
            <div class="words">
              <span class="name">{t.title || "No title"}</span>
              <span>{t.artist || "No artist"}</span>
              <span class="muted">{[t.album, t.year].filter(Boolean).join(" · ")}</span>
            </div>
          </div>
          <p class="why" style:color={tone(t.status)}>{why}</p>
          <div class="acts">
            <button class="go" disabled={m.busy} onclick={() => reviewUse()}>Use this</button>
            <button class="plain" disabled={m.busy} onclick={reviewType}>Type it myself</button>
            <button class="plain" onclick={() => reviewStep(1)}>Skip</button>
          </div>
          <span class="keys muted">Return uses it · E types it · → skips</span>
        </div>

        <h3>Or one of these</h3>
        {#if !answer}
          <p class="muted">Asking Deezer…</p>
        {:else if "Err" in answer}
          <p class="muted">{answer.Err}</p>
        {:else if !others.length}
          <p class="muted">Deezer has nothing else for it.</p>
        {:else}
          <div class="alts">
            {#each others as c, i (`${c.title}:${c.album}:${i}`)}
              <button disabled={m.busy} onclick={() => reviewUse(c)}>
                <span class="cover">{#if c.cover}<img src={c.cover} alt="" />{/if}</span>
                <span class="words"><b>{c.title}</b><small class="muted">{[c.artist, c.album].filter(Boolean).join(" · ")}</small></span>
                <span class="muted">Use {i + 1}</span>
              </button>
            {/each}
          </div>
        {/if}
      </section>
    </div>
  {/if}
</div></div>
