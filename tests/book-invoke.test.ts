import { beforeEach, describe, expect, it, vi } from "vitest";
import { ref } from "vue";
import type { EventTiers, PhotoOverrides } from "../app/types/features";
import type { BookOptions } from "../app/types/book";
import type { PrintSpec } from "../app/types/printSpec";

/**
 * `useBook`'s doc comment says `tiers` is "Sent with BOTH commands: ...
 * like `overrides`", but nothing pinned the actual `invoke` payload -- so a
 * refactor could silently stop sending it and every other test would stay
 * green (Rust would just see an empty `EventTiers` and fall back to its own
 * suggestions, not throw). This file is that pin.
 */
const invoke = vi.hoisted(() => vi.fn());
// The export test drives delayed progress through this channel.
class StubChannel {
  onmessage: (message: unknown) => void = () => {};
}
vi.mock("@tauri-apps/api/core", () => ({ invoke, Channel: StubChannel }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));

const { useBook } = await import("../app/composables/useBook");

const TIERS: EventTiers = { abc123: "featured" };
const OVERRIDES: PhotoOverrides = { abc123: "include" };
const BOOK_OPTIONS: BookOptions = { places: false, featuredFloor: 6, briefCap: 2 };

describe("useBook invoke payloads", () => {
  beforeEach(() => {
    invoke.mockReset();
    invoke.mockResolvedValue({});
  });

  it("sends tiers and options to recommend_book", async () => {
    const { refreshRecommendation } = useBook(ref(["/f"]), ref(OVERRIDES), ref(TIERS), ref(7));

    await refreshRecommendation(BOOK_OPTIONS);

    expect(invoke).toHaveBeenCalledWith(
      "recommend_book",
      expect.objectContaining({ tiers: TIERS, options: BOOK_OPTIONS }),
    );
  });

  it("sends tiers to generate_book", async () => {
    const { generate } = useBook(ref(["/f"]), ref(OVERRIDES), ref(TIERS), ref(7));

    await generate("My book", 20, null as PrintSpec | null, BOOK_OPTIONS);

    expect(invoke).toHaveBeenCalledWith("generate_book", expect.objectContaining({ tiers: TIERS }));
  });

  /**
   * The analysed set stays in Rust (`AnalysedRuns`), exactly as for
   * `recommend_book`. Uploading it again was ~16 MB of JSON for a
   * 2,800-photo folder, serialised in the webview and parsed in Rust.
   */
  it("names the analysed run to generate_book instead of uploading the photos", async () => {
    const { generate } = useBook(ref(["/f"]), ref(OVERRIDES), ref(TIERS), ref(7));

    await generate("My book", 20, null as PrintSpec | null, BOOK_OPTIONS);

    const [, args] = invoke.mock.calls.find(([command]) => command === "generate_book") ?? [];
    expect(args).toMatchObject({ runId: 7 });
    expect(args).not.toHaveProperty("photos");
  });
});

describe("book command races", () => {
  beforeEach(() => { invoke.mockReset(); });

  it.each(["success", "failure"])("ignores an older recommendation's %s", async (outcome) => {
    const book = useBook();
    const old = Promise.withResolvers<unknown>();
    invoke.mockReturnValueOnce(old.promise).mockResolvedValueOnce({ keeperCount: 42 });
    const first = book.refreshRecommendation(BOOK_OPTIONS);
    await book.refreshRecommendation(BOOK_OPTIONS);
    if (outcome === "success") old.resolve({ keeperCount: 3 });
    else old.reject(new Error("stale"));
    await first;
    expect(book.recommendation.value?.keeperCount).toBe(42);
    expect(book.error.value).toBeNull();
  });

  it("withdraws the previous recommendation when the new selection fails", async () => {
    const book = useBook();
    invoke.mockResolvedValueOnce({ keeperCount: 12 }).mockRejectedValueOnce("failed");
    await book.refreshRecommendation(BOOK_OPTIONS);
    await book.refreshRecommendation(BOOK_OPTIONS);
    expect(book.recommendation.value).toBeNull();
    expect(book.error.value).toBe("failed");
  });

  it("clears an old export report on retry and ignores delayed progress after failure", async () => {
    const book = useBook();
    book.generated.value = { projectId: 7, pageCount: 20, placedPhotos: 12, droppedPhotos: 0, seed: 1 };
    book.outputDir.value = "/out";
    invoke.mockResolvedValueOnce({ outputDir: "/out" });
    await book.exportBook();
    expect(book.exportResult.value?.outputDir).toBe("/out");
    invoke.mockRejectedValueOnce("disk full");
    await book.exportBook();
    const [, args] = invoke.mock.calls.at(-1)!;
    args.onEvent.onmessage({ kind: "progress", completed: 2, total: 12 });
    expect(book.error.value).toBe("disk full");
    expect(book.exportResult.value).toBeNull();
    expect(book.progress.value.running).toBe(false);
  });
});

describe("editing one saved book", () => {
  beforeEach(() => { invoke.mockReset(); });

  it("orders agent edits, manual edits and undo while allowing a different book through", async () => {
    const { call } = await import("../app/ipc/commands");
    const first = Promise.withResolvers<unknown>();
    const second = Promise.withResolvers<unknown>();
    invoke.mockImplementation((command, args) => {
      if (args.projectId !== 7) return Promise.resolve({});
      if (command === "agent_edit") return first.promise;
      if (command === "edit_book") return second.promise;
      return Promise.resolve({});
    });
    const agent = call("agent_edit", { projectId: 7, edit: { kind: "shuffle" } });
    const manual = call("edit_book", { projectId: 7, edit: { kind: "shuffle" } });
    const undo = call("step_book", { projectId: 7, step: "undo" });
    await call("step_book", { projectId: 8, step: "undo" });
    expect(invoke.mock.calls.map(([cmd, args]) => [cmd, args.projectId])).toEqual([
      ["agent_edit", 7], ["step_book", 8],
    ]);
    first.reject("refused");
    await expect(agent).rejects.toBe("refused");
    expect(invoke.mock.calls.at(-1)?.[0]).toBe("edit_book");
    second.resolve({});
    await Promise.all([manual, undo]);
    expect(invoke.mock.calls.at(-1)?.[0]).toBe("step_book");
  });

  it("coalesces recommendation requests during a burst", async () => {
    const book = useBook();
    invoke.mockResolvedValue({ keeperCount: 10 });
    await Promise.all([6, 7, 8].map((featuredFloor) =>
      book.refreshRecommendation({ ...BOOK_OPTIONS, featuredFloor }, 10),
    ));
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke.mock.calls[0]?.[1].options.featuredFloor).toBe(8);
  });
});
