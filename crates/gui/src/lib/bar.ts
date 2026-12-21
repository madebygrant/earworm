// The bar's hints per screen, a key and a word each: the few a screen is for, then `h` for the rest. Every key is
// one the screen's `h` sheet lists.
import type { Playback } from "./protocol";
import { firstScreen, type State } from "./reducer";
import { canGet, relatedRows, screens, topRows } from "./screens.svelte";
import { app } from "./store.svelte";
import { running, working } from "./ui.svelte";

const PASTE = typeof navigator !== "undefined" && navigator.platform.startsWith("Mac") ? "⌘v" : "^v";

export function hints(m: State): [string, string][] {
  if (firstScreen(m)) return [["enter", "sync"], [PASTE, "paste"], ["esc", "quit"]];
  const keys = screenKeys(m);
  // The log is hinted where a run's output is, or anywhere once it holds an error. The picker types `l`.
  const error = m.logs.some((l) => l.includes("ERROR"));
  if (m.view !== "Pick" && (error || (m.view === "Tracks" && m.logs.length))) keys.unshift(["l", error ? "! log" : "log"]);
  // The pick gate has no sheet, and the picker's is F1.
  if (m.picking === null && m.view !== "Pick") keys.push(["h", "all keys"]);
  return keys;
}

// Play goes while Kurodeck is closed, so the bar says why: not before the first poll, nor while working, when the
// worker is not polling and the answer is stale.
export function playerName(p: Playback): string {
  return p.from === "kurodeck" ? "Kurodeck" : "cliamp";
}

export function kurodeckOff(m: State): boolean {
  const kurodeck = m.settings.rows.some((r) => r.key === "player" && (r.value as { Player?: string }).Player === "kurodeck");
  return kurodeck && m.polled && !m.playback.playable && !working();
}

function screenKeys(m: State): [string, string][] {
  if (m.picking !== null) return [["space", "mark"], ["m", "same status"], ["a", "all"], ["i", "invert"], ["enter", "download"], ["esc", "none"]];
  if (m.view === "Library") return [["enter", "open"], ["n", "add playlist"], ["/", "search"], ["t", "all tracks"]];
  if (m.view === "Found") return [["enter", "open its folder"], ["tab", "mark"], ["P", "add to playlist"], ["esc", "library"]];
  if (m.view === "Playlist") return [["enter", "go to source"], ["P", "add tracks"], ["J K", "move"], ["x", "remove"], ["esc", "library"]];
  if (m.view === "Pick") {
    const p = screens.pick;
    const enter = p.existing ? (p.add + p.remove ? `+${p.add} −${p.remove}` : "no changes") : p.marks.length ? `add ${p.marks.length}` : "add";
    return [["enter", enter], ["tab", "mark"], ["^a", "all"], ["esc", p.existing ? "cancel" : "keep empty"], ["F2", "marked"], ["F1", "keys"]];
  }
  if (m.view === "Artists") return [["enter", "their page"], ["*", "star"], ["/", "filter"], ["esc", "library"]];
  if (m.view === "Artist") {
    if (m.searching) return [["esc", "stop the search"]];
    const keys: [string, string][] = [];
    // Offered only when Enter would fetch now: locked, busy or complete, it is not advertised.
    if (screens.section === "Releases" && canGet()) keys.push(["enter", "get"]);
    const missing = topRows().filter((t) => !t.have).length;
    if (screens.section === "Top" && missing && app.music && !m.busy) keys.push(["enter", `get the ${missing} missing`]);
    if (screens.section === "Related" && relatedRows().length && !m.busy) keys.push(["enter", "open"]);
    keys.push(["tab", screens.section === "Releases" ? "top tracks" : screens.section === "Top" ? "related" : "releases"]);
    // Only when it would change something: nothing hidden is a dead key.
    const hidden = m.page.rows.length - screens.releaseRows.length;
    if (screens.section === "Releases" && screens.allKinds) keys.push(["a", "albums and EPs"]);
    else if (screens.section === "Releases" && hidden > 0) keys.push(["a", `show ${hidden} more`]);
    keys.push(["esc", screens.back.length ? "back" : "artists"]);
    return keys;
  }
  if (m.view === "Settings") return [["enter", "change"], ["esc", "back"]];
  if (m.view === "Queue") return [["n", "new link"], [PASTE, "add links"], ["x", "remove"], ["X", "clear"], ["esc", "back"]];
  // While it runs the screen is for watching: the cursor can follow it, and fixing waits for the end.
  const f: [string, string] = ["f", m.follow ? "stop following" : "follow"];
  if (running()) return [f, ["/", "filter"], ["v", m.review ? "all" : "worth a look"]];
  // An album is always a tracklist, so it has no tiles to switch to.
  const album = m.library.find((s) => s.path === m.folder)?.kind === "Album";
  const keys: [string, string][] = [...(album ? [] : [["w", "tiles/list"] as [string, string]]), ["e", "edit"], ["r", "retry"]];
  if (working()) keys.unshift(f);
  if (m.undoable) keys.push(["u", `undo ${m.undoable}`]);
  return keys;
}
