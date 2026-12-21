import { describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: async () => null }));

describe("the bar", () => {
  it("hints only keys the screen's key sheet lists", async () => {
    const { hints } = await import("./bar");
    const { initial } = await import("./reducer");
    const { SHEETS } = await import("./keysheet");
    const { app } = await import("./store.svelte");
    app.music = true;
    // The pick gate is left out: it has no sheet, since `h` there is not a key.
    for (const view of Object.keys(SHEETS) as (keyof typeof SHEETS)[]) {
      const m = { ...initial(), view, done: { Ok: "" } as never, undoable: "edit", logs: ["x"], library: [{} as never] };
      const listed = new Set(SHEETS[view][1].flatMap(([, keys]) => keys.flatMap(([k]) => k.split(" "))));
      // `h` and F1 open the sheet itself.
      const keys = hints(m).flatMap(([k]) => k.split(" ")).filter((k) => k !== "h" && k !== "F1");
      expect.soft(keys.filter((k) => !listed.has(k)), view).toEqual([]);
    }
  });

  it("names the player the dock is showing", async () => {
    const { playerName } = await import("./bar");
    const { initial } = await import("./reducer");
    const { playback } = initial();
    expect(playerName(playback)).toBe("cliamp");
    expect(playerName({ ...playback, from: "kurodeck" })).toBe("Kurodeck");
  });

  it("says Kurodeck is off only once polled and while nothing is working", async () => {
    const { kurodeckOff } = await import("./bar");
    const { initial } = await import("./reducer");
    const { app } = await import("./store.svelte");
    const base = initial();
    const row = { key: "player", value: { Player: "kurodeck" } } as never;
    const at = (polled: boolean, busy: boolean, player = row) => {
      app.model = { ...base, polled, busy, settings: { ...base.settings, rows: [player] } };
      return kurodeckOff(app.model);
    };
    expect(at(false, false)).toBe(false);
    expect(at(true, false)).toBe(true);
    expect(at(true, true)).toBe(false);
    expect(at(true, false, { key: "player", value: { Player: "cliamp" } } as never)).toBe(false);
  });
});
