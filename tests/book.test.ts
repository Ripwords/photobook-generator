import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import {
  applyExportEvent,
  blockingMessages,
  clampStepper,
  defaultProjectName,
  eventBars,
  tierButtonLabel,
  eventRowNote,
  folderListLabel,
  folderNames,
  folderNotice,
  IMPORTABLE,
  exportOutcome,
  generatedLabel,
  initialBookState,
  initialExportProgress,
  lastExportedOn,
  lastExportLabel,
  optionFor,
  canGenerateAt,
  includeOverflowLabel,
  placementFilter,
  ownEventCount,
  pageOptionDescription,
  pageOptionLabel,
  photoFunnel,
  projectDetailLabel,
  selectionLabel,
  recommendedOption,
  resolveExportProjectId,
  revealTarget,
  risenEvents,
  risenLabel,
  summarizeExport,
  TIER_LABELS,
  tierReasonText,
  tierTooltipText,
  warningMessages,
  withGeneratedBook,
  withOpenedProject,
  withProjectDeleted,
  withProjectRenamed,
  type BookRecommendation,
  type BookState,
  type EventRow,
  type ExportEvent,
  type ExportResult,
  type FolderCheck,
  type GeneratedBook,
  type PageOption,
  type ProjectDetail,
  type ProjectListItem,
} from "../app/types/book";
import {
  overrideFor,
  TIERS,
  toggledOverride,
  withEventTier,
  withOverride,
  type EventTiers,
  type PhotoOverrides,
} from "../app/types/features";

/**
 * The TypeScript half of the Rust<->webview pin.
 *
 * Every fixture below is the SAME file `src-tauri/src/commands.rs`'s
 * `*_serialises_exactly_the_keys_the_webview_reads` tests assert their real
 * serialised structs equal, byte for byte. Neither half can catch a rename on
 * its own: a Rust-to-Rust round trip moves both of its sides together, and a
 * TypeScript test over a literal it wrote itself pins nothing. Reading one
 * committed artefact from both languages is what makes a rename fail
 * somewhere -- and makes "just update the fixture" fail on the other side.
 *
 * These tests deliberately go through the real functions the UI calls, not
 * through `Object.keys`: a key that drifts reads back `undefined`, and the
 * value assertions below are what turn that into a failure.
 */
const fixture = <T>(name: string): T =>
  JSON.parse(
    readFileSync(fileURLToPath(new URL(`./fixtures/wire/${name}`, import.meta.url)), "utf-8"),
  ) as T;

describe("book recommendation wire shape", () => {
  const rec = fixture<BookRecommendation>("book-recommendation.json");

  const eventRow = {
    event: 0,
    tier: "featured",
    suggested: "featured",
    chosen: false,
    reason: { kind: "standout" },
    merit: 0.87,
    moments: 12,
    kept: 20,
    photos: 24,
    selected: 20,
  };

  it("reads the keeper count and the recommended length Rust serialised", () => {
    expect(rec.keeperCount).toBe(26);
    expect(recommendedOption(rec)).toEqual({
      pages: 20,
      capacityPhotos: 24,
      droppedPhotos: 2,
      includedOverCapacity: 0,
      events: [eventRow],
      eventsByTier: { featured: 1, normal: 0, brief: 0, skipped: 0 },
      selectedPaths: ["/photos/p000.jpg", "/photos/p001.jpg"],
      tierOverflow: null,
    });
  });

  it("reads the capacity and drop count of an overridden length", () => {
    expect(optionFor(rec, 40)).toEqual({
      pages: 40,
      capacityPhotos: 54,
      droppedPhotos: 0,
      includedOverCapacity: 0,
      events: [eventRow],
      eventsByTier: { featured: 1, normal: 0, brief: 0, skipped: 0 },
      selectedPaths: ["/photos/p000.jpg", "/photos/p001.jpg"],
      tierOverflow: null,
    });
  });

  /**
   * The two new keys, read through the real functions the length chooser
   * calls. `includedCount` is what the panel shows beside the keeper count;
   * `includedOverCapacity` is what disables a length outright.
   *
   * A drift on either side reads back `undefined` here: `undefined === 0` is
   * false, so `canGenerateAt` would return false for a length that fits and
   * this test fails -- which is the whole point of asserting through the
   * function rather than on `Object.keys`.
   */
  it("reads how many photos the user picked, and where they do not fit", () => {
    expect(rec.includedCount).toBe(3);
    expect(rec.options.every((option) => canGenerateAt(option))).toBe(true);
    expect(includeOverflowLabel(optionFor(rec, 20)!)).toBeNull();

    const tooMany = { ...optionFor(rec, 20)!, includedOverCapacity: 2 };
    expect(canGenerateAt(tooMany)).toBe(false);
    expect(includeOverflowLabel(tooMany)).toBe(
      "2 more photos marked to include than a 20-page book holds",
    );
  });

  it("returns nothing for a length the backend did not offer", () => {
    expect(optionFor(rec, 60)).toBeUndefined();
  });

  it("falls back to the first option if the recommended length is not in the list", () => {
    // Defensive: the UI renders `recommendedOption(...)` directly, so an
    // unmatched recommendation must not put `undefined` on screen.
    const drifted: BookRecommendation = { ...rec, recommendedPages: 99 };
    expect(recommendedOption(drifted)).toEqual(rec.options[0]);
  });
});

const eventTitle = (e: number) => `Event ${e + 1}`;

describe("tierReasonText", () => {
  it.each([
    [{ kind: "utility", share: 0.92 }, "Mostly screenshots and documents (92%)"],
    [{ kind: "nothingKept" }, "No photo here survived culling"],
    [{ kind: "undated" }, "These photos have no date"],
    [{ kind: "ranked", rank: 3, of: 19 }, "Ranked 3 of 19"],
    [{ kind: "standout" }, "Stands out from the rest of the trip"],
    [{ kind: "outOfRoom", rank: 14, of: 19 }, "Ranked 14 of 19, beyond what this length has room for"],
    [{ kind: "similarTo", event: 0 }, "Similar to “Event 1”"],
    [{ kind: "demoted" }, "Lowered so every event's minimum fits this length"],
    [{ kind: "filled" }, "Raised so the book is not left with empty pages"],
  ] as const)("%j", (reason, text) => {
    expect(tierReasonText(reason, eventTitle)).toBe(text);
  });
  it("matches the wire fixture's first event row", () => {
    const rec = fixture<BookRecommendation>("book-recommendation.json");
    expect(typeof tierReasonText(rec.options[0]!.events[0]!.reason, eventTitle)).toBe("string");
  });
});

describe("generated book wire shape", () => {
  const generated = fixture<GeneratedBook>("generated-book.json");

  it("describes what was generated from the keys Rust serialised", () => {
    expect(generatedLabel(generated)).toBe("20 pages · 24 photos placed · 2 left out");
  });

  it("carries the project id everything downstream is keyed by", () => {
    expect(generated.projectId).toBe(7);
  });

  it("says so plainly when nothing was left out", () => {
    expect(generatedLabel({ ...generated, droppedPhotos: 0 })).toBe(
      "20 pages · 24 photos placed",
    );
  });
});

describe("export result wire shape", () => {
  const exported = fixture<ExportResult>("export-result.json");
  const blocked = fixture<ExportResult>("export-result-blocked.json");

  it("counts what was written, what failed, and what merely warned", () => {
    expect(summarizeExport(exported)).toEqual({
      blocked: false,
      writtenCount: 1,
      failedCount: 1,
      blockingCount: 0,
      warningCount: 1,
    });
  });

  it("reveals the first file actually written, not the directory", () => {
    expect(revealTarget(exported)).toBe(
      "/Users/jj/Desktop/photobook-export/p04-z1-abcd1234.jpg",
    );
  });

  it("falls back to the output directory when nothing was written", () => {
    expect(revealTarget(blocked)).toBe("/Users/jj/Desktop/photobook-export");
  });

  /**
   * The regression this separation exists for: a Block and a Warn are not
   * the same kind of finding, and a UI that lists them together (or picks
   * the wrong one) tells the user an export was fine when it wrote nothing.
   * Asserted in both directions -- the block list must not contain the
   * warning's text and vice versa -- so swapping the two lists fails rather
   * than merely reordering the screen.
   */
  it("keeps blocking findings and warnings apart", () => {
    expect(blockingMessages(blocked)).toEqual([
      "Photo resolves at 120 DPI in this slot, below the 200 DPI floor",
    ]);
    expect(warningMessages(blocked)).toEqual([
      "Salient content falls inside the gutter dead strip",
    ]);
    expect(summarizeExport(blocked)).toEqual({
      blocked: true,
      writtenCount: 0,
      failedCount: 0,
      blockingCount: 1,
      warningCount: 1,
    });
  });

  it("reads the severity spelling Rust actually emits", () => {
    expect(blocked.blocking[0]?.severity).toBe("block");
    expect(blocked.warnings[0]?.severity).toBe("warn");
    expect(blocked.blocking[0]?.photoPath).toBe("/photos/IMG_0042.jpg");
    expect(blocked.blocking[0]?.page).toBe(4);
  });

  it("carries a manifest path only when a manifest was written", () => {
    expect(exported.manifestPath).toBe("/Users/jj/Desktop/photobook-export/manifest.json");
    expect(blocked.manifestPath).toBeNull();
  });

  it("reads the manifest-write failure Rust reports alongside a successful export", () => {
    expect(exported.manifestError).toBeNull();
    const manifestFailed: ExportResult = {
      ...exported,
      manifestPath: null,
      manifestError: "Read-only file system (os error 30)",
    };
    // The files still exist, so this is NOT a failed export -- the outcome
    // must stay a written one, with the manifest problem reported beside it.
    expect(exportOutcome(manifestFailed)).toBe("partial");
    expect(manifestFailed.manifestError).toBe("Read-only file system (os error 30)");
  });

  /**
   * An export where every item failed has `blocked: false` and `written: []`
   * -- it is neither a block nor a success. Rendering the success alert for
   * it read "0 files written" with an empty format, which tells the user
   * their book exported when nothing did.
   */
  it("does not call an export where nothing was written a success", () => {
    expect(exportOutcome({ ...exported, written: [], failures: exported.failures })).toBe(
      "failed",
    );
    expect(exportOutcome({ ...blocked })).toBe("blocked");
    expect(exportOutcome(exported)).toBe("partial");
    expect(exportOutcome({ ...exported, failures: [] })).toBe("written");
  });
});

describe("export progress", () => {
  const events = fixture<ExportEvent[]>("export-events.json");

  it("reduces the events Rust streams into a determinate progress state", () => {
    const state = events.reduce(applyExportEvent, initialExportProgress);
    expect(state).toEqual({ running: true, completed: 8, total: 24 });
  });

  it("starts idle with nothing to show", () => {
    expect(initialExportProgress).toEqual({ running: false, completed: 0, total: 0 });
  });

  /**
   * `initialExportProgress` is a shared module-level object assigned straight
   * into a ref on every export, exactly like `initialStreamState` -- mutating
   * it in place would leak one export's progress into the next, permanently.
   */
  it("never mutates the state it is given", () => {
    const before = { ...initialExportProgress };
    applyExportEvent(initialExportProgress, { kind: "progress", completed: 3, total: 9 });
    expect(initialExportProgress).toEqual(before);
  });

  it("a progress event before a started event still yields a usable total", () => {
    expect(applyExportEvent(initialExportProgress, { kind: "progress", completed: 2, total: 6 }))
      .toEqual({ running: true, completed: 2, total: 6 });
  });
});

describe("project list wire shape", () => {
  const projects = fixture<ProjectListItem[]>("project-list.json");

  it("summarises the most recent export from the keys Rust serialised", () => {
    expect(projects[0]?.name).toBe("Japan 2026");
    expect(projects[0]?.pageCount).toBe(20);
    expect(lastExportLabel(projects[0]!)).toBe(
      "24 jpg files in /Users/jj/Desktop/photobook-export",
    );
  });

  it("distinguishes a book that has never been exported", () => {
    expect(projects[1]?.lastExport).toBeNull();
    expect(lastExportLabel(projects[1]!)).toBe("Not exported yet");
  });

  it("reads a reopened project's counts and export history", () => {
    const detail = fixture<ProjectDetail>("project-detail.json");
    expect(projectDetailLabel(detail)).toBe("20 pages, 24 photos, exported once");
    expect(detail.seed).toBe(424242);
    expect(detail.exports[0]?.fileCount).toBe(24);
  });

  it("counts a never-exported project's history as none", () => {
    const detail = fixture<ProjectDetail>("project-detail.json");
    expect(projectDetailLabel({ ...detail, exports: [] })).toBe("20 pages, 24 photos, not exported yet");
  });

  /**
   * **Reopening a project restores the user's own decisions.**
   *
   * Without this key, a reopened project comes back with `overrides:
   * undefined` and every decision quietly reverts to "auto" -- and it looks
   * entirely correct, because the engine's own verdict is a perfectly
   * plausible book. Read through `overrideFor`, so a drifted key surfaces as
   * "auto" for a hash the fixture says is "include" rather than as a
   * TypeScript error that does not exist across this boundary.
   *
   * BOTH states plus an untouched hash: a fixture with one state cannot tell
   * a real map from one that answered the same thing to everything.
   */
  it("restores the include and exclude decisions a project was generated with", () => {
    const detail = fixture<ProjectDetail>("project-detail.json");

    expect(overrideFor(detail.overrides, "a1b2c3d4")).toBe("include");
    expect(overrideFor(detail.overrides, "e5f6a7b8")).toBe("exclude");
    expect(overrideFor(detail.overrides, "never-decided")).toBe("auto");
  });

  /**
   * **The restored decisions must be VISIBLE, not merely returned.**
   *
   * `ProjectDetail.overrides` round-tripped correctly and nothing in `app/`
   * read it, so reopening a project showed no sign of the selection at all --
   * the same "persisted but unreachable from the UI" defect that started this
   * line of work. This is the function the project panel renders.
   *
   * Both states are counted, and separately: a label summing them into one
   * number cannot tell "3 included" from "2 included, 1 excluded", which are
   * very different statements about a book.
   */
  it("says what selection a reopened project was generated with", () => {
    const detail = fixture<ProjectDetail>("project-detail.json");

    expect(selectionLabel(detail)).toBe("Your selection: 1 you included, 1 you excluded");
  });

  it("says nothing about selection when the engine chose the whole book", () => {
    const detail = fixture<ProjectDetail>("project-detail.json");

    expect(selectionLabel({ ...detail, overrides: {} })).toBeNull();
  });

  it("names only the state that is actually present", () => {
    const detail = fixture<ProjectDetail>("project-detail.json");

    expect(selectionLabel({ ...detail, overrides: { h1: "include", h2: "include" } })).toBe(
      "Your selection: 2 you included",
    );
    expect(selectionLabel({ ...detail, overrides: { h1: "exclude" } })).toBe(
      "Your selection: 1 you excluded",
    );
  });
});

/**
 * The override map crosses this boundary in both directions -- up on every
 * toggle and on generation, down inside `ProjectDetail` on reopen -- and the
 * hazard is the STATE SPELLING, not the keys (which are content hashes).
 * Rust pins the same file from its side in `commands.rs`.
 */
describe("photo override wire shape", () => {
  const overrides = fixture<PhotoOverrides>("photo-overrides.json");

  it("reads the states Rust writes", () => {
    expect(overrideFor(overrides, "a1b2c3d4")).toBe("include");
    expect(overrideFor(overrides, "e5f6a7b8")).toBe("exclude");
  });

  it("round-trips a decision through the map the webview sends back", () => {
    const next = withOverride(overrides, "c9d0e1f2", "exclude");
    expect(JSON.parse(JSON.stringify(next))).toEqual({
      a1b2c3d4: "include",
      e5f6a7b8: "exclude",
      c9d0e1f2: "exclude",
    });
  });
});

describe("event tiers", () => {
  it("matches the wire fixture's tokens", () => {
    const tiers = fixture<EventTiers>("event-tiers.json");
    expect(Object.values(tiers).toSorted()).toEqual(TIERS.toSorted());
  });
  it("sets and clears a tier on every photo of an event", () => {
    const set = withEventTier({ z: "brief" }, ["a", "b"], "featured");
    expect(set).toEqual({ z: "brief", a: "featured", b: "featured" });
    expect(withEventTier(set, ["a", "b"], "auto")).toEqual({ z: "brief" });
  });
});

describe("override toggling", () => {
  it("records a decision without mutating the map it was given", () => {
    const before: PhotoOverrides = { a: "include" };
    const after = withOverride(before, "b", "exclude");

    expect(after).toEqual({ a: "include", b: "exclude" });
    expect(before).toEqual({ a: "include" }, "the input map must not be mutated");
  });

  /**
   * "auto" DELETES the key rather than storing it, mirroring Rust's
   * `Overrides::set`. Storing it would make two representations of "no
   * decision" -- and since the map is what gets persisted, one project would
   * come back with an `auto` row and another without, comparing unequal for
   * no reason.
   */
  it("returning a photo to auto erases the decision rather than storing it", () => {
    const after = withOverride({ a: "include", b: "exclude" }, "a", "auto");

    expect(after).toEqual({ b: "exclude" });
    expect("a" in after).toBe(false);
  });

  it("pressing the state a photo is already in returns it to auto", () => {
    expect(toggledOverride("include", "include")).toBe("auto");
    expect(toggledOverride("exclude", "exclude")).toBe("auto");
  });

  it("pressing the other state switches straight to it", () => {
    expect(toggledOverride("include", "exclude")).toBe("exclude");
    expect(toggledOverride("exclude", "include")).toBe("include");
    expect(toggledOverride("auto", "include")).toBe("include");
  });
});

describe("folderNames", () => {
  it("names each folder by its last segment", () => {
    expect(folderNames(["/Users/jj/Pictures/Japan 2026", "/Volumes/SD/Drone/"])).toEqual(["Japan 2026", "Drone"]);
  });

  /** Two cards' DCIM folders would read as one folder listed twice. */
  it("adds the parent to folders that share a name, and only to those", () => {
    expect(folderNames(["/Volumes/A/DCIM", "/Volumes/B/DCIM", "/x/Japan"])).toEqual(["A/DCIM", "B/DCIM", "Japan"]);
  });
});

describe("folderListLabel", () => {
  it("names one folder by its last segment", () => {
    expect(folderListLabel(["/Users/jj/Pictures/Japan 2026"])).toBe("Japan 2026");
  });

  it("counts the rest rather than listing them", () => {
    expect(folderListLabel(["/a/Japan", "/b/Phone"])).toBe("Japan and 1 more folder");
    expect(folderListLabel(["/a/Japan", "/b/Phone", "/c/Drone"])).toBe("Japan and 2 more folders");
  });

  it("has a neutral label before anything is chosen", () => {
    expect(folderListLabel([])).toBe("the selected folders");
  });
});

describe("defaultProjectName", () => {
  it("names a book after the folder it came from", () => {
    expect(defaultProjectName("/Users/jj/Pictures/Japan 2026")).toBe("Japan 2026");
  });

  it("tolerates a trailing slash", () => {
    expect(defaultProjectName("/Users/jj/Pictures/Japan 2026/")).toBe("Japan 2026");
  });

  it("falls back to a generic name for an empty path", () => {
    expect(defaultProjectName("")).toBe("Untitled photobook");
  });
});

/**
 * `BookState` is what `useBook.ts` assigns into its refs whenever the
 * "current book" changes -- generating one in this session, or opening a
 * saved one from disk. This is the fix for the bug this whole feature exists
 * for: reopening a saved project used to be unreachable from the UI at all,
 * and the naive fix (adding an `open_project` call that sets its own ref
 * alongside the existing `generated` ref) would leave BOTH populated at
 * once, so a screen that later generated a fresh book would still export
 * whichever project id happened to be exported last. These functions are
 * the single place that decides which of the two "wins".
 */
describe("book state transitions", () => {
  const generated = fixture<GeneratedBook>("generated-book.json");
  const project = fixture<ProjectDetail>("project-detail.json");

  it("prefers the generated book over an opened project if a caller somehow leaves both set", () => {
    expect(
      resolveExportProjectId({ generated: { ...generated, projectId: 1 }, activeProject: { ...project, id: 2 } }),
    ).toBe(1);
  });

  it("has nothing to export before anything is generated or opened", () => {
    expect(initialBookState.generated).toBeNull();
    expect(initialBookState.activeProject).toBeNull();
    expect(resolveExportProjectId(initialBookState)).toBeNull();
  });

  it("generating a book targets that book for export", () => {
    const state = withGeneratedBook(initialBookState, generated);
    expect(resolveExportProjectId(state)).toBe(generated.projectId);
  });

  it("opening a project targets that project for export", () => {
    const state = withOpenedProject(project);
    expect(resolveExportProjectId(state)).toBe(project.id);
  });

  /**
   * The regression this whole file exists to prevent: opening a project
   * must not leave a PREVIOUSLY generated book's id (or its export
   * report / output folder) sitting alongside it. A `useBook` that just
   * set `activeProject` on `open_project` success -- without also clearing
   * `generated` -- would pass this project's OWN fixture-derived checks
   * above, since those never generate anything first.
   */
  it("opening a project clears whatever was generated in this session", () => {
    const generatedState = withGeneratedBook(initialBookState, generated);
    const opened = withOpenedProject({ ...project, id: 99 });
    expect(opened.generated).toBeNull();
    expect(opened.exportResult).toBeNull();
    expect(opened.outputDir).toBeNull();
    // Exporting after this transition targets the OPENED project (99), not
    // the generated book's own id.
    expect(resolveExportProjectId(opened)).toBe(99);
    expect(resolveExportProjectId(generatedState)).not.toBe(99);
  });

  it("generating a fresh book clears a previously opened project", () => {
    const openedState = withOpenedProject(project);
    const generated2 = withGeneratedBook(openedState, { ...generated, projectId: 42 });
    expect(generated2.activeProject).toBeNull();
    expect(generated2.exportResult).toBeNull();
    // Exporting after this transition targets the GENERATED book (42), not
    // the opened project's own id.
    expect(resolveExportProjectId(generated2)).toBe(42);
  });

  /**
   * `outputDir` is the one field that deliberately does NOT reset on every
   * `withGeneratedBook` call: regenerating (a different page length for the
   * SAME analysed folder) should not make the user re-pick where to export
   * to. `withOpenedProject`, in contrast, always clears it -- that path is a
   * genuine switch to a different book, so a folder chosen for whatever was
   * showing before must not be silently reused.
   */
  it("carries the output folder across a regenerate, but not across opening a different project", () => {
    const withDir: BookState = { ...initialBookState, outputDir: "/Users/jj/Desktop/export" };

    const regenerated = withGeneratedBook(withDir, { ...generated, projectId: 11 });
    expect(regenerated.outputDir).toBe("/Users/jj/Desktop/export");

    const opened = withOpenedProject(project);
    expect(opened.outputDir).toBeNull();
  });

  /**
   * The exact hazard called out in the task: switching between a loaded
   * project and a fresh analysis, in either order, repeatedly, must never
   * leave one project's fields mixed with another's. Simulated here as the
   * sequence `useBook` would actually produce -- each transition reads the
   * PREVIOUS state, exactly as `currentBookState()` feeds it in `useBook.ts`.
   */
  it("never mixes fields across repeated switches in either order", () => {
    let state = initialBookState;

    state = withGeneratedBook(state, { ...generated, projectId: 1 });
    expect(resolveExportProjectId(state)).toBe(1);

    state = withOpenedProject({ ...project, id: 2 });
    expect(resolveExportProjectId(state)).toBe(2);
    expect(state.generated).toBeNull();

    state = withOpenedProject({ ...project, id: 3 });
    expect(resolveExportProjectId(state)).toBe(3);

    state = withGeneratedBook(state, { ...generated, projectId: 4 });
    expect(resolveExportProjectId(state)).toBe(4);
    expect(state.activeProject).toBeNull();

    state = withGeneratedBook(state, { ...generated, projectId: 5 });
    expect(resolveExportProjectId(state)).toBe(5);
    expect(state.activeProject).toBeNull();
  });
});

/**
 * Deleting or renaming a project has to reach through the SAME atomic
 * transitions `withGeneratedBook`/`withOpenedProject` use -- the hazard is
 * identical: the currently-open book (`generated` OR `activeProject`) must
 * never keep pointing at a project id that just stopped existing, or Export
 * would still target a row the app itself just removed.
 */
describe("project deletion and rename", () => {
  const generated = fixture<GeneratedBook>("generated-book.json");
  const project = fixture<ProjectDetail>("project-detail.json");

  it("deleting the currently opened project clears the whole book state", () => {
    const opened = withOpenedProject(project);

    const after = withProjectDeleted(opened, project.id);

    expect(after.activeProject).toBeNull();
    expect(resolveExportProjectId(after)).toBeNull();
    expect(after).toEqual(initialBookState);
  });

  it("deleting the currently generated book's project clears the whole book state", () => {
    const gen = withGeneratedBook(initialBookState, generated);

    const after = withProjectDeleted(gen, generated.projectId);

    expect(after.generated).toBeNull();
    expect(resolveExportProjectId(after)).toBeNull();
  });

  it("deleting a DIFFERENT project leaves the open book untouched", () => {
    const opened = withOpenedProject(project);

    const after = withProjectDeleted(opened, project.id + 1);

    expect(after).toEqual(opened);
    expect(resolveExportProjectId(after)).toBe(project.id);
  });

  it("deleting a project while nothing is open is a no-op", () => {
    expect(withProjectDeleted(initialBookState, 1)).toEqual(initialBookState);
  });

  it("renaming the currently opened project updates its displayed name", () => {
    const opened = withOpenedProject(project);

    const after = withProjectRenamed(opened, project.id, "Kyoto Trip (final)");

    expect(after.activeProject?.name).toBe("Kyoto Trip (final)");
    // Nothing else about the opened project moves -- a rename is not a
    // reopen, so the id, book counts and overrides must be untouched.
    expect(after.activeProject?.id).toBe(project.id);
    expect(after.activeProject?.overrides).toEqual(project.overrides);
    expect(resolveExportProjectId(after)).toBe(project.id);
  });

  it("renaming a DIFFERENT project leaves the open project's name untouched", () => {
    const opened = withOpenedProject(project);

    const after = withProjectRenamed(opened, project.id + 1, "Someone else's book");

    expect(after.activeProject?.name).toBe(project.name);
  });

  it("renaming has nothing to patch when a book was generated this session rather than opened", () => {
    const gen = withGeneratedBook(initialBookState, generated);

    const after = withProjectRenamed(gen, generated.projectId, "New name");

    expect(after).toEqual(gen);
  });
});

describe("lastExportedOn", () => {
  const projects = fixture<ProjectListItem[]>("project-list.json");

  it("reads the date of the most recent export, in UTC so it is stable across machines", () => {
    expect(lastExportedOn(projects[0]!)).toBe("2025-08-13");
  });

  it("returns null for a project that has never been exported", () => {
    expect(lastExportedOn(projects[1]!)).toBeNull();
  });
});

const check = (over: Partial<FolderCheck> = {}): FolderCheck => ({
  newPhotos: 0,
  unanalysable: 0,
  unreadable: false,
  ...over,
});

describe("folderNotice", () => {
  it("says nothing when the folders hold nothing the book does not", () => {
    expect(folderNotice(check())).toBeNull();
  });

  it("says nothing when the check never answered", () => {
    expect(folderNotice(null)).toBeNull();
  });

  it("counts one photo in the singular", () => {
    expect(folderNotice(check({ newPhotos: 1 }))?.title).toBe(
      "1 new photo in this book's folders",
    );
  });

  it("counts several in the plural", () => {
    expect(folderNotice(check({ newPhotos: 12 }))?.title).toBe(
      "12 new photos in this book's folders",
    );
  });

  it("warns that new photos are real Vision work, not a cache hit", () => {
    // The toolbar used to claim Edit photos was every photo a cache hit. It
    // is not, the moment the folder has gained one.
    expect(folderNotice(check({ newPhotos: 3 }))?.description).toContain("not instant");
  });

  it("marks the count as a floor when a folder could not be read", () => {
    const readable = folderNotice(check({ newPhotos: 3 }))!;
    const partial = folderNotice(check({ newPhotos: 3, unreadable: true }))!;

    expect(partial.title).toBe(readable.title);
    expect(partial.description).toContain("At least that many");
    expect(readable.description).not.toContain("At least");
  });

  // A folder that cannot be read is not, on its own, news: the book still
  // opens and still exports. Only photos the book is missing are.
  it("stays quiet about an unreadable folder that yielded no new photos", () => {
    expect(folderNotice(check({ unreadable: true }))).toBeNull();
  });

  // These used to be counted as new, which made the notice unclearable:
  // Edit photos ran, failed on them again, and the same count came back.
  it("speaks up for photos analysis gave up on even when nothing is new", () => {
    const notice = folderNotice(check({ unanalysable: 2 }))!;

    expect(notice.title).toBe("2 photos in this book's folders could not be analysed");
    expect(notice.description).toContain("leaves them out");
  });

  it("counts one such photo in the singular", () => {
    const notice = folderNotice(check({ unanalysable: 1 }))!;

    expect(notice.title).toBe("1 photo in this book's folders could not be analysed");
    expect(notice.description).toContain("leaves it out");
  });

  it("keeps them out of the new count and mentions them alongside it", () => {
    const notice = folderNotice(check({ newPhotos: 3, unanalysable: 2 }))!;

    expect(notice.title).toBe("3 new photos in this book's folders");
    expect(notice.description).toContain("Another 2 could not be analysed");
  });

  it("mentions a single one alongside the new count in the singular", () => {
    expect(folderNotice(check({ newPhotos: 3, unanalysable: 1 }))?.description).toContain(
      "Another photo could not be analysed",
    );
  });

  it("says how the mark comes off, so the notice is not a dead end", () => {
    // The whole point of the fix: re-running analysis cannot clear this, but
    // changing the file can, and the user has to be told which.
    expect(folderNotice(check({ unanalysable: 1 }))?.description).toContain("Repair or replace");
  });

  it("marks the unanalysable count as a floor too when a folder could not be read", () => {
    expect(folderNotice(check({ unanalysable: 2, unreadable: true }))?.description).toContain(
      "At least that many",
    );
  });
});

describe("IMPORTABLE", () => {
  // Two lists of the same extensions, one in TS for the picker filter and one
  // in Rust for the check behind it. A format added to Rust and not here
  // would be greyed out in the picker with no error anywhere, so the test
  // reads the Rust list rather than a second copy of the same literal.
  it("is exactly the set of extensions the Rust importer accepts", () => {
    const rust = readFileSync(new URL("../src-tauri/src/commands.rs", import.meta.url), "utf8");
    const block = /const SUPPORTED: &\[&str\] = &\[([^\]]*)\]/.exec(rust);
    expect(block, "SUPPORTED was renamed or reshaped in commands.rs").not.toBeNull();
    const supported = [...block![1]!.matchAll(/"([a-z0-9]+)"/g)].map((m) => m[1]!);

    expect(supported.length).toBeGreaterThan(0);
    expect([...IMPORTABLE].toSorted()).toEqual(supported.toSorted());
  });
});

describe("placementFilter", () => {
  const option = { selectedPaths: ["/a.jpg"] } as Pick<PageOption, "selectedPaths"> as PageOption;
  it("dims by the chosen length once there is one", () => {
    expect(placementFilter(option)({ path: "/a.jpg", kept: true })).toBe(true);
    expect(placementFilter(option)({ path: "/b.jpg", kept: true })).toBe(false);
  });
  it("falls back to the cull verdict before a recommendation arrives", () => {
    expect(placementFilter(undefined)({ path: "/b.jpg", kept: true })).toBe(true);
  });
});

describe("placed photo count", () => {
  // The toolbar's "N placed, M left out" and the "In the book" toggle must
  // agree with what the tiles dim, or the sheet can say "0 left out" while
  // tiles are visibly grayed out. This pins that they read off the same
  // membership isPlaced does, not the cull verdict.
  const photos = [
    { path: "/a.jpg", kept: true },
    { path: "/b.jpg", kept: true },
    { path: "/c.jpg", kept: false },
  ];

  it("counts only the photos the chosen length actually places", () => {
    const option = { selectedPaths: ["/a.jpg"] } as Pick<PageOption, "selectedPaths"> as PageOption;
    expect(photos.filter(placementFilter(option)).length).toBe(1);
  });

  it("falls back to the cull verdict before a recommendation arrives", () => {
    expect(photos.filter(placementFilter(undefined)).length).toBe(2);
  });
});

/**
 * A minimal EventRow fixture. Only the fields a given test cares about need
 * overriding; the rest are filled with values that would fail loudly if a
 * function under test read them by accident (e.g. a non-zero `kept`/`selected`
 * so "0 kept -> 0 placed" can't hide a bug that reads the wrong field).
 */
function makeEventRow(overrides: Partial<EventRow>): EventRow {
  return {
    event: 1,
    tier: "normal",
    suggested: "normal",
    chosen: false,
    reason: { kind: "standout" },
    merit: 0.5,
    moments: 3,
    kept: 6,
    photos: 8,
    selected: 4,
    ...overrides,
  };
}

const title = (event: number) => `Event ${event}`;

function pageOption(overrides: Partial<PageOption>): PageOption {
  return {
    pages: 40,
    capacityPhotos: 90,
    droppedPhotos: 0,
    includedOverCapacity: 0,
    events: [],
    selectedPaths: Array.from({ length: 85 }, (_, i) => `/p${i}`),
    tierOverflow: null,
    eventsByTier: { featured: 2, normal: 10, brief: 5, skipped: 2 },
    ...overrides,
  };
}

describe("pageOptionLabel", () => {
  // Nuxt UI's USelect truncated a combined "40 pages · 12 of 19 events, 85
  // photos" label at the menu's own width (O1), so the label is now just the
  // page count and pageOptionDescription carries the rest as the item's
  // `description` line.
  it("is just the page count", () => {
    expect(pageOptionLabel(pageOption({ pages: 40 }))).toBe("40 pages");
  });
});

describe("ownEventCount", () => {
  it("counts featured and normal events, not brief or skipped", () => {
    expect(ownEventCount(pageOption({ eventsByTier: { featured: 2, normal: 10, brief: 5, skipped: 2 } }))).toBe(12);
  });

  it("is zero when nothing owns a page", () => {
    expect(ownEventCount(pageOption({ eventsByTier: { featured: 0, normal: 0, brief: 3, skipped: 1 } }))).toBe(0);
  });
});

describe("pageOptionDescription", () => {
  it("counts the events that get their own place, out of every event, and the photos", () => {
    const option = pageOption({
      // Deliberately different from `selectedPaths.length`: the description
      // must read the photos actually placed, not the length's raw capacity.
      capacityPhotos: 90,
      selectedPaths: Array.from({ length: 85 }, (_, i) => `/p${i}`),
      eventsByTier: { featured: 2, normal: 10, brief: 5, skipped: 2 },
    });
    expect(pageOptionDescription(option)).toBe("12 of 19 events · 85 photos");
  });

  it("counts zero events and zero photos without dividing by them", () => {
    const option = pageOption({
      capacityPhotos: 0,
      selectedPaths: [],
      eventsByTier: { featured: 0, normal: 0, brief: 0, skipped: 0 },
    });
    expect(pageOptionDescription(option)).toBe("0 of 0 events · 0 photos");
  });
});

describe("eventRowNote", () => {
  // I2: row.reason is always the ENGINE's suggestion reason, even once the
  // user has overridden the tier (Rust copies `reason: s.reason` unconditionally).
  // A chosen Skip must therefore be named explicitly, never read off `reason`.
  it("names a user-chosen Skip instead of showing the engine's stale reason", () => {
    const row = makeEventRow({ tier: "skipped", chosen: true, reason: { kind: "ranked", rank: 9, of: 9 } });
    expect(eventRowNote(row, title)).toBe("You chose Skip");
  });

  it("shows the reason for an auto-suggested Skip", () => {
    const row = makeEventRow({ tier: "skipped", chosen: false, reason: { kind: "ranked", rank: 9, of: 9 } });
    expect(eventRowNote(row, title)).toBe("Ranked 9 of 9");
  });

  it("shows the reason for an event that placed nothing even though it wasn't skipped", () => {
    const row = makeEventRow({ tier: "brief", chosen: false, selected: 0, reason: { kind: "nothingKept" } });
    expect(eventRowNote(row, title)).toBe("No photo here survived culling");
  });

  it("shows kept -> placed for an event that placed at least one photo", () => {
    const row = makeEventRow({ tier: "normal", chosen: false, kept: 6, selected: 4 });
    expect(eventRowNote(row, title)).toBe("6 kept → 4 placed");
  });

  it("shows kept -> placed even for a user's own non-Skip choice", () => {
    const row = makeEventRow({ tier: "featured", chosen: true, kept: 6, selected: 4 });
    expect(eventRowNote(row, title)).toBe("6 kept → 4 placed");
  });
});

describe("tierTooltipText", () => {
  it("shows the engine's reason while its suggestion stands untouched", () => {
    const row = makeEventRow({ chosen: false, tier: "brief", suggested: "brief", reason: { kind: "standout" } });
    expect(tierTooltipText(row, title)).toBe("Stands out from the rest of the trip");
  });

  it("shows what the user chose AND what the engine would have suggested, once overridden", () => {
    const row = makeEventRow({
      chosen: true,
      tier: "skipped",
      suggested: "featured",
      reason: { kind: "standout" },
    });
    expect(tierTooltipText(row, title)).toBe(
      `You chose ${TIER_LABELS.skipped}. Suggested: ${TIER_LABELS.featured} (Stands out from the rest of the trip)`,
    );
  });
});

describe("risenEvents / risenLabel", () => {
  it("counts only events that moved from sharing a spread to owning one", () => {
    const before = pageOption({
      events: [
        makeEventRow({ event: 1, tier: "brief" }),
        makeEventRow({ event: 2, tier: "skipped" }),
        makeEventRow({ event: 3, tier: "normal" }),
      ],
    });
    const after = pageOption({
      events: [
        makeEventRow({ event: 1, tier: "normal" }), // rose
        makeEventRow({ event: 2, tier: "featured" }), // rose
        makeEventRow({ event: 3, tier: "normal" }), // already owned a page
      ],
    });
    expect(risenEvents(before, after)).toBe(2);
  });

  it("does not count an event moving the other way, and does not let it offset a real rise", () => {
    const before = pageOption({
      events: [makeEventRow({ event: 1, tier: "brief" }), makeEventRow({ event: 2, tier: "normal" })],
    });
    const after = pageOption({
      events: [
        makeEventRow({ event: 1, tier: "normal" }), // rose
        makeEventRow({ event: 2, tier: "brief" }), // fell
      ],
    });
    // Net aggregate ownEventCount delta is zero (1 up, 1 down), but exactly
    // one event actually rose -- the per-event count must say 1, not 0.
    expect(risenEvents(before, after)).toBe(1);
  });

  it("does not count an event absent from the earlier option", () => {
    const before = pageOption({ events: [makeEventRow({ event: 1, tier: "brief" })] });
    const after = pageOption({
      events: [makeEventRow({ event: 1, tier: "brief" }), makeEventRow({ event: 2, tier: "featured" })],
    });
    expect(risenEvents(before, after)).toBe(0);
  });

  it("risenLabel is null when nothing rose", () => {
    const before = pageOption({ events: [makeEventRow({ event: 1, tier: "normal" })] });
    const after = pageOption({ pages: 40, events: [makeEventRow({ event: 1, tier: "brief" })] });
    expect(risenLabel(before, after)).toBeNull();
  });

  it("risenLabel singular vs plural phrasing", () => {
    const before = pageOption({
      events: [makeEventRow({ event: 1, tier: "brief" }), makeEventRow({ event: 2, tier: "brief" })],
    });
    const oneRose = pageOption({
      pages: 40,
      events: [makeEventRow({ event: 1, tier: "normal" }), makeEventRow({ event: 2, tier: "brief" })],
    });
    const twoRose = pageOption({
      pages: 60,
      events: [makeEventRow({ event: 1, tier: "normal" }), makeEventRow({ event: 2, tier: "featured" })],
    });
    expect(risenLabel(before, oneRose)).toBe("At 40 pages, 1 more event gets its own page.");
    expect(risenLabel(before, twoRose)).toBe("At 60 pages, 2 more events get their own pages.");
  });
});

describe("clampStepper", () => {
  const range = { min: 0, max: 10 };

  it("falls back for undefined -- what UInputNumber emits when a field is cleared", () => {
    expect(clampStepper(undefined, range, 3)).toBe(3);
  });

  it("falls back for NaN and other non-finite input", () => {
    expect(clampStepper(Number.NaN, range, 3)).toBe(3);
    expect(clampStepper(Number.POSITIVE_INFINITY, range, 3)).toBe(3);
  });

  it("clamps to the range instead of falling back", () => {
    expect(clampStepper(99, range, 3)).toBe(10);
    expect(clampStepper(-5, range, 3)).toBe(0);
  });

  it("rounds a fractional value within range", () => {
    expect(clampStepper(4.6, range, 3)).toBe(5);
  });

  it("passes a valid in-range integer through unchanged", () => {
    expect(clampStepper(7, range, 3)).toBe(7);
  });
});

function recommendation(keeperCount: number, includedCount = 0): BookRecommendation {
  return { keeperCount, includedCount, recommendedPages: 40, options: [] };
}

describe("photoFunnel", () => {
  // The panel used to say "85 of 460 kept" to a user with 1,043 photos, who
  // read the 460 as a miscount: it is what survived culling, not the set. The
  // funnel names every photo the user has, in three parts that add up to it.
  it("splits every photo into placed, no room and culled, adding up to the whole set", () => {
    const funnel = photoFunnel(1043, recommendation(460, 12), pageOption({ droppedPhotos: 375 }));
    expect(funnel).toEqual({ total: 1043, placed: 85, noRoom: 375, culled: 583, yours: 12 });
    expect(funnel.placed + funnel.noRoom + funnel.culled).toBe(funnel.total);
  });

  it("never reports a negative cull when Includes push keepers past the analysed count", () => {
    expect(photoFunnel(10, recommendation(11), pageOption({ droppedPhotos: 0 })).culled).toBe(0);
  });
});

describe("eventBars", () => {
  it("scales every event against the largest, filling what it places", () => {
    const bars = eventBars([
      makeEventRow({ event: 1, kept: 200, selected: 30 }),
      makeEventRow({ event: 2, kept: 50, selected: 50 }),
    ]);
    expect(bars.get(1)).toEqual({ kept: 1, placed: 0.15 });
    expect(bars.get(2)).toEqual({ kept: 0.25, placed: 0.25 });
  });

  it("is empty for a set with nothing kept, rather than dividing by zero", () => {
    const bars = eventBars([makeEventRow({ event: 1, kept: 0, selected: 0 })]);
    expect(bars.get(1)).toEqual({ kept: 0, placed: 0 });
  });

  it("never fills past an event's own bar", () => {
    const bars = eventBars([makeEventRow({ event: 1, kept: 4, selected: 6 })]);
    expect(bars.get(1)).toEqual({ kept: 1, placed: 1 });
  });
});

describe("tierButtonLabel", () => {
  it("says who chose the tier in the sheet's header", () => {
    expect(tierButtonLabel(makeEventRow({ tier: "featured", chosen: false }), false)).toBe("Featured (auto)");
    expect(tierButtonLabel(makeEventRow({ tier: "brief", chosen: true }), false)).toBe("Brief (you)");
  });

  it("names only the tier in the panel, where the pin marks the user's own", () => {
    expect(tierButtonLabel(makeEventRow({ tier: "featured", chosen: false }), true)).toBe("Featured");
    expect(tierButtonLabel(makeEventRow({ tier: "skipped", chosen: true }), true)).toBe("Skip");
  });

  it("is Auto with no row yet", () => {
    expect(tierButtonLabel(undefined, true)).toBe("Auto");
    expect(tierButtonLabel(undefined, false)).toBe("Auto");
  });
});
