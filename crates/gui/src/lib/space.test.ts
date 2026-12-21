// @vitest-environment jsdom
// Apart from keys.test.ts, whose `t` leaves `ui.typing` on, so this space would be typed into the search.
import { expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn(async (_cmd: string, _args?: unknown) => null));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

// Kurodeck with nothing loaded, or too old to say what it is doing, has nothing for space to pause.
it("space toggles the player only while it is pausable", async () => {
  const { app } = await import("./store.svelte");
  const { handleKey } = await import("./keys");
  const space = () => handleKey({ key: " ", ctrlKey: false, metaKey: false, altKey: false, target: null, preventDefault: vi.fn() } as unknown as KeyboardEvent);
  const toggles = () => invoke.mock.calls.filter(([cmd, args]) => cmd === "send" && (args as { cmd: unknown }).cmd === "Toggle").length;
  for (const pausable of [false, true]) {
    invoke.mockClear();
    const playback = { ...app.model.playback, player: "Running" as const, from: "kurodeck" as const, pausable };
    app.model = { ...app.model, view: "Library", prompt: null, busy: false, playback };
    await space();
    expect(toggles(), `pausable: ${pausable}`).toBe(pausable ? 1 : 0);
  }
});
