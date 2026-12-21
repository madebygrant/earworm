// Dev builds opened in a browser rather than the app: replays a session recorded by the debug app
// (`EARWORM_SESSION`) with IPC mocked, so each screen can be drawn and captured where the app's own
// window cannot be. `?file=` names the session, `?upto=` how many of its messages to apply, and `quit`,
// `logs`, `mode` and `tokens` set the page's own state. `?keys=25:b,25:Enter` presses keys before the
// message at that index, for screens a message alone never opens, such as an artist's page. Never in a build.
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import type { Shelf } from "./lib/protocol";

const q = new URLSearchParams(location.search);
const session = await fetch(`/@fs${q.get("file")}`).then((r) => r.json());
// `?tokens` keeps look.css's own colours, for comparing against the wall-and-room mockup, in git at 792c6b8.
if (q.has("tokens")) session.theme = { ...session.theme, vars: {} };
// The history holds every question, answered or not; one is still open only if it is the last thing applied.
const upto: unknown[] = session.msgs.slice(0, Number(q.get("upto") ?? session.msgs.length));
const asks = (m: unknown) => typeof m === "object" && m !== null && ("Ask" in m || "Pick" in m);
const msgs = upto.map((m, i) => [i, m] as const).filter(([i, m]) => !asks(m) || i === upto.length - 1);
// The reducer drops a page's lists unless that page is open, so messages after the first key wait for it.
const steps = (q.get("keys") ?? "").split(",").filter(Boolean).map((s) => {
  const at = s.indexOf(":");
  return { at: Number(s.slice(0, at)), key: s.slice(at + 1) };
});
const first = steps[0]?.at ?? Infinity;

async function drive() {
  const { dispatch } = await import("./lib/store.svelte");
  const { press } = await import("./lib/keys");
  // Long enough for the screen's own refresh, which picks the row a key acts on, to answer.
  const settle = () => new Promise((r) => setTimeout(r, 300));
  let step = 0;
  for (const [i, m] of msgs.filter(([i]) => i >= first)) {
    for (; step < steps.length && steps[step].at <= i; step++) {
      await settle();
      await press(steps[step].key);
    }
    dispatch(m as Parameters<typeof dispatch>[0]);
  }
  for (; step < steps.length; step++) {
    await settle();
    await press(steps[step].key);
  }
}

mockWindows("main");
// Vite serves the files `server.fs.allow` names at `/@fs`, so a session's covers draw where `asset:` cannot load.
const internals = (window as unknown as { __TAURI_INTERNALS__: { convertFileSrc: (path: string) => string } }).__TAURI_INTERNALS__;
internals.convertFileSrc = (path) => `/@fs${encodeURI(path)}`;
mockIPC(
  (cmd, args) => {
    const a = args as Record<string, unknown>;
    switch (cmd) {
      case "start":
        if (steps.length) setTimeout(drive, 100);
        return { theme: session.theme, statuses: session.statuses, setup: session.setup, replay: msgs.filter(([i]) => i < first).map(([seq, msg]) => ({ seq, msg })) };
      case "tools":
        return session.tools;
      // Identity orders: the session is already in the worker's order, and the preview narrows nothing.
      case "rows":
        return (a.tracks as unknown[]).map((_, i) => i);
      case "shelf_rows":
        return (a.library as unknown[]).map((_, i) => i);
      // Close enough to core's for a picture of each screen. A plain substring, where core's is fuzzy.
      case "search": {
        const lib = a.library as { name: string; files: [string, boolean][]; kind: string | null }[];
        const q = String(a.query).toLowerCase();
        const hits = lib.flatMap((s, shelf) => s.kind === "Custom" || !q ? [] : s.files.map(([f], file) => ({ shelf, file, score: 0, at: [], folder_at: [], label: f.replace(/\.[^.]+$/, "").replace(/^\d+\s*-\s*/, "") }))).filter((h) => h.label.toLowerCase().includes(q));
        return { hits, total: lib.reduce((n, s) => n + s.files.length, 0) };
      }
      case "picker_rows": {
        const lib = a.library as { name: string; path: string; files: [string, boolean][]; kind: string | null }[];
        const marks = a.marks as [string, string][];
        const held = a.held as [string, string][];
        const has = (l: [string, string][], f: string, n: string) => l.some(([g, m]) => g === f && m === n);
        const rows = lib.flatMap((s, shelf) => s.kind === "Custom" ? [] : s.files.filter(([, here]) => here).map(([f], file) => ({ shelf, file, score: 0, at: [], folder_at: [], label: f.replace(/\.[^.]+$/, "").replace(/^\d+\s*-\s*/, ""), folder: s.path, name: f, marked: has(marks, s.path, f), held: has(held, s.path, f) })));
        return { rows, total: rows.length };
      }
      case "pick_toggle":
        return [...(a.marks as unknown[]), ...(a.items as unknown[])];
      case "pick_changes":
        return [a.marks, []];
      case "artist_rows":
        return (a.rows as { starred: boolean }[]).map((r, i) => (!a.starred || r.starred ? i : -1)).filter((i) => i >= 0);
      case "artist_at":
        return (a.rows as { name: string }[]).findIndex((r) => r.name.toLowerCase() === String(a.name).toLowerCase());
      case "release_split": {
        const rows = a.rows as { kind: string; have: number }[];
        const shows = (r: { kind: string }) => a.allKinds || ["album", "ep"].includes(r.kind);
        return [rows.flatMap((r, i) => (r.have > 0 ? [i] : [])), rows.flatMap((r, i) => (r.have === 0 && shows(r) ? [i] : []))];
      }
      case "formats":
        return [["m4a", "m4a"], ["opus", "opus"], ["mp3", "mp3"], ["flac", "flac"], ["vorbis", "ogg"], ["alac", "m4a"]];
      case "players":
        return [["cliamp", "cliamp"], ["system", "your default player"], ["kurodeck", "Kurodeck"]];
      case "enqueue_fields":
        return { said: "queued 1", problems: (args as { fields: string[] }).fields.map((f) => (/youtu\.?be/.test(f) ? null : "not a YouTube link")) };
      case "theme_swatches":
        return [["graphite", "#141417", "#EDEBE6", "#F2B84B"], ["warm", "#372825", "#ECDFC0", "#D6B460"], ["cool", "#1B2230", "#E4E9F2", "#7FB2E8"], ["neon", "#1A0A2C", "#F2E9FF", "#FF4FD8"], ["light", "#F7F3EC", "#26221E", "#7C540E"]];
      case "attention":
        return (a.library as Shelf[])
          .map((s, at) => ({ at, unconfirmed: s.unconfirmed ?? 0, missing: s.missing, departed: s.departed ?? 0 }))
          .filter((r) => r.unconfirmed + r.missing + r.departed > 0);
      case "release_rows":
        return (a.rows as { kind: string }[]).map((r, i) => (a.allKinds || ["album", "ep"].includes(r.kind) ? i : -1)).filter((i) => i >= 0);
      // Core's cycles and labels, for the library's kind and sort groups.
      case "next_kind": {
        const next = ({ null: "Album", Album: "Playlist", Playlist: "Custom", Custom: null } as Record<string, string | null>)[String(a.only)];
        return [next, ({ null: "Everything", Album: "Albums", Playlist: "Playlists", Custom: "Mixes" } as Record<string, string>)[String(next)]];
      }
      case "next_sort": {
        const next = ({ Name: "Synced", Synced: "Missing", Missing: "Name" } as Record<string, string>)[String(a.sort)];
        return [next, ({ Name: "Name", Synced: "Recently updated", Missing: "Most missing" } as Record<string, string>)[next]];
      }
      // Nothing new for anyone: the session has no release check to replay.
      case "new_titles":
        return (a.rows as unknown[]).map(() => []);
      case "earned":
        return [];
      // Close enough to core's for a picture: everything still to fetch.
      case "gate_marks":
        return (a.tracks as { index: number; status: string }[]).filter((t) => t.status === "Pending").map((t) => t.index);
      // Core's answer without its Unicode folding, which a picture does not need.
      case "on_air": {
        const p = a.playback as { player: string; folder: string | null; file?: string | null };
        if (p.player !== "Running") return [null, null];
        const at = (a.folders as string[]).indexOf(p.folder ?? "");
        const track = (a.tracks as { index: number; path: string | null }[]).find((t) => t.path && t.path === p.file);
        return [at < 0 ? null : at, track?.index ?? null];
      }
      // Core's tally, near enough for a picture: settled statuses only, in the order core sends.
      case "counts": {
        const words = session.statuses as { status: string; tally: number | null }[];
        const tracks = a.tracks as { status: string }[];
        return words
          .filter((w) => w.tally !== null && tracks.some((t) => t.status === w.status))
          .sort((x, y) => x.tally! - y.tally!)
          .map((w) => [w.status, tracks.filter((t) => t.status === w.status).length]);
      }
      default:
        return null;
    }
  },
  { shouldMockEvents: true },
);

export const previewState = {
  quit: q.has("quit"),
  logs: q.has("logs"),
  mode: q.get("mode") as "tiles" | "list" | null,
};
