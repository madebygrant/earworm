// Where the back link and the crumb lead: the step Esc takes, so a click is never something the keys cannot do.
import type { View } from "./reducer";
import { clearFilter, leaveTracks } from "./keys";
import * as sc from "./screens.svelte";
import { screens } from "./screens.svelte";
import { app } from "./store.svelte";
import { ui, working } from "./ui.svelte";

export type Back = { label: string; go: () => void };

// Settings and the queue go back to the screen they were opened over, so the link names that screen.
function named(view: View): string {
  const m = app.model;
  const name = { Library: "Library", Artists: "Artists", Found: "Search", Queue: "Queue", Tracks: m.playlist, Playlist: m.custom.name, Artist: m.page.name, Pick: screens.pick.name }[view as string];
  return name || "Back";
}

// Straight to the library from anywhere it can be reached, without the steps Esc would take on the way.
export function goLibrary() {
  if (app.model.view === "Settings") sc.leaveSettings();
  if (app.model.view === "Queue") sc.leaveQueue();
  if (app.model.view === "Tracks") {
    clearFilter();
    sc.screens.fromFound = null;
    app.model = { ...app.model, marked: [] };
  }
  if (app.model.view === "Artists") screens.artistQuery = "";
  app.model = { ...app.model, view: "Library" };
}

// A question, a focused box or the pick gate has the keys, and Esc there means something else.
export function free(): boolean {
  const m = app.model;
  return !m.prompt && !ui.typing && !screens.artistTyping && m.picking === null;
}

export function back(): Back | null {
  const m = app.model;
  if (!free()) return null;
  const go = (view: View) => () => (app.model = { ...app.model, view });
  switch (m.view) {
    case "Found":
    case "Playlist":
      return { label: "Library", go: go("Library") };
    case "Artists":
      return { label: "Library", go: () => ((screens.artistQuery = ""), go("Library")()) };
    // Esc stops a search first, so the link waits for it.
    case "Artist":
      return m.searching ? null : { label: screens.back.at(-1) ?? "Artists", go: sc.leavePage };
    // A run still going refuses Esc, and with no library there is nothing behind it.
    case "Tracks":
      if (working() || !m.library.length || !m.tracks.length) return null;
      return { label: screens.fromFound?.trim() ? "Search" : "Library", go: leaveTracks };
    case "Settings":
      return { label: named(screens.settingsBack), go: sc.leaveSettings };
    case "Queue":
      return { label: named(screens.queueBack), go: sc.leaveQueue };
    default:
      return null;
  }
}

// Whether a click may take the library from here: never over a question, the pick gate or the picker, and
// not from a run that is still working, which refuses Esc. Settings is judged by the screen it sits over.
export function reachable(): boolean {
  const m = app.model;
  if (!free()) return false;
  let at = m.view === "Settings" ? screens.settingsBack : m.view;
  if (at === "Queue") at = screens.queueBack;
  if (at === "Pick") return false;
  if (at === "Artist") return !m.searching;
  // A narrowed or marked list is cleared by Esc first, with a word, as the keys do; a click would drop it silently.
  if (at === "Tracks") return !working() && m.library.length > 0 && !ui.filter && !m.review && !m.marked.length;
  return true;
}

// Goes to the library, then does what was asked there: the sidebar's kinds and the header's search.
export async function viaLibrary(then: () => void) {
  if (!reachable()) return;
  if (app.model.view !== "Library") goLibrary();
  if (app.model.view === "Library") then();
}
