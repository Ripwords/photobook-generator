/**
 * The webview's half of the Phase 2 command boundary: recommending a book
 * length, generating and saving one, exporting it, and listing what has been
 * saved.
 *
 * The command types are generated from the Rust structs
 * (`bun run gen:types`, see `app/types/generated/`) and re-exported here under
 * the names the webview uses. The generated types fix each field's name and
 * shape; `tests/fixtures/wire/` still pins real values from both sides, and
 * `tests/book.test.ts` feeds those files through the functions below. See
 * that directory's README.
 *
 * The pure functions live here rather than inside `GenerateBook.vue` for the
 * same reason `applyAnalysisEvent` lives in `features.ts`: a component's
 * template is not unit-testable in this project, and every one of these
 * encodes a decision worth pinning.
 */

import type { Tier } from "~/types/features";
import type {
  BookOptions,
  BookRecommendation,
  EventRow,
  ExportEvent,
  ExportFailure,
  ExportResult,
  ExportSummary,
  Finding as PreflightFinding,
  FolderCheck,
  GeneratedBook,
  ImportedPhoto,
  PageOption,
  PlaceChapters,
  ProjectDetail,
  ProjectListItem,
  Reason as TierReason,
  Severity as FindingSeverity,
  TierCounts,
  TierOverflow,
} from "~/types/generated";

export type {
  BookOptions,
  BookRecommendation,
  EventRow,
  ExportEvent,
  ExportFailure,
  ExportResult,
  ExportSummary,
  FindingSeverity,
  FolderCheck,
  GeneratedBook,
  ImportedPhoto,
  PageOption,
  PlaceChapters,
  PreflightFinding,
  ProjectDetail,
  ProjectListItem,
  TierCounts,
  TierOverflow,
  TierReason,
};

/** What `place_names` answers: a town name by place chapter id, for the chapters that have one. */
export type PlaceNames = Readonly<Record<number, string>>;

export const FEATURED_FLOOR_RANGE = { min: 2, max: 12 } as const;
export const BRIEF_CAP_RANGE = { min: 1, max: 3 } as const;

export const DEFAULT_BOOK_OPTIONS: Readonly<BookOptions> = Object.freeze({
  places: false,
  featuredFloor: 6,
  briefCap: 2,
});

/** Display label for each tier -- shared by the tier control and the events panel. */
export const TIER_LABELS: Record<Tier, string> = {
  featured: "Featured",
  normal: "Normal",
  brief: "Brief",
  skipped: "Skip",
};

/**
 * The tier button's text. The sheet's event header says who chose it --
 * "Featured (auto)", "Brief (you)" -- but in the settings panel's narrow
 * event list that suffix made every button a different width and doubled
 * the words on each row, so `compact` drops it and the panel marks the
 * user's own choice with an icon instead.
 */
export function tierButtonLabel(row: EventRow | undefined, compact: boolean): string {
  if (!row) return "Auto";
  return compact ? TIER_LABELS[row.tier] : `${TIER_LABELS[row.tier]} (${row.chosen ? "you" : "auto"})`;
}

/**
 * The sentence shown against an event's tier, explaining why `recommend`
 * suggested it (or, for `demoted`/`filled`, why `budget` overrode it).
 * `title` looks up an event's display name so the sentence can name a
 * duplicate ("Similar to <title>") without this function owning chapter
 * naming.
 */
export function tierReasonText(reason: TierReason, title: (event: number) => string): string {
  switch (reason.kind) {
    case "utility":
      return `Mostly screenshots and documents (${Math.round(reason.share * 100)}%)`;
    case "nothingKept":
      return "No photo here survived culling";
    case "undated":
      return "These photos have no date";
    case "ranked":
      return `Ranked ${reason.rank} of ${reason.of}`;
    case "standout":
      return "Stands out from the rest of the trip";
    case "outOfRoom":
      return `Ranked ${reason.rank} of ${reason.of}, beyond what this length has room for`;
    case "similarTo":
      return `Similar to “${title(reason.event)}”`;
    case "demoted":
      return "Lowered so every event's minimum fits this length";
    case "filled":
      return "Raised so the book is not left with empty pages";
  }
}

/**
 * The events panel's per-row note (spec §7): why an event got nothing, or
 * how much of it made it in, such as "6 kept → 4 placed".
 *
 * `row.reason` is always the ENGINE's own rationale for its SUGGESTION --
 * Rust's `book::events::plan` copies `reason: s.reason` straight from the
 * suggestion and never recomputes it once the user overrides the tier
 * (`chosen: true`). Showing `tierReasonText(row.reason, ...)` unconditionally
 * therefore told a user who had just clicked Skip themselves that the event
 * was skipped for whatever reason the ENGINE would have picked -- true only
 * by coincidence, and often stale (e.g. "Ranked 9 of 9" against a ranking
 * that no longer applies once the user chose otherwise). A user-chosen Skip
 * is called out by name instead, before `row.reason` is ever read for it.
 */
export function eventRowNote(row: EventRow, title: (event: number) => string): string {
  if (row.chosen && row.tier === "skipped") return "You chose Skip";
  if (row.tier === "skipped" || row.selected === 0) return tierReasonText(row.reason, title);
  return `${row.kept} kept → ${row.selected} placed`;
}

/**
 * The tier control's tooltip text: the engine's own rationale while its
 * suggestion stands untouched, or, once the user has overridden it, what
 * the user chose AND what the engine would have suggested instead -- see
 * `eventRowNote` on why `row.reason` alone cannot be shown as if it still
 * explained the EFFECTIVE tier once `chosen` is true.
 */
export function tierTooltipText(row: EventRow, title: (event: number) => string): string {
  if (!row.chosen) return tierReasonText(row.reason, title);
  return `You chose ${TIER_LABELS[row.tier]}. Suggested: ${TIER_LABELS[row.suggested]} (${tierReasonText(row.reason, title)})`;
}

/**
 * What actually happened, as one value the UI can branch on.
 *
 * `blocked: false` and `written: []` is neither a block nor a success: it is
 * an export where every single item failed. Rendering that as a success
 * ("0 files written", empty format) told the user their book exported when
 * nothing did, so the four cases are enumerated here rather than derived at
 * three separate places in a template.
 */
export type ExportOutcome = "blocked" | "failed" | "partial" | "written";

export function exportOutcome(result: ExportResult): ExportOutcome {
  if (result.blocked) return "blocked";
  if (result.written.length === 0) return "failed";
  // A manifest that could not be written is a partial success too: the files
  // are there, but the record of what went where is not.
  if (result.failures.length > 0 || result.manifestError !== null) return "partial";
  return "written";
}

/**
 * The extensions `import_photo` will take, mirroring `SUPPORTED` in
 * `commands.rs`. Used to filter the native file picker; Rust re-checks, since
 * a path can also arrive from a drop or a stale recent-files entry.
 */
export const IMPORTABLE = [
  "jpg",
  "jpeg",
  "png",
  "heic",
  "heif",
  "cr2",
  "cr3",
  "nef",
  "arw",
  "dng",
  "raf",
  "orf",
] as const;

/**
 * The folder check as something to show, or `null` for nothing worth saying.
 * An unreadable folder alone is not news -- the book still opens and still
 * exports from what was analysed -- so it only ever qualifies a count.
 */
export function folderNotice(
  check: FolderCheck | null,
): { title: string; description: string } | null {
  if (!check) return null;
  const floor = check.unreadable
    ? "At least that many: one of the folders could not be read. "
    : "";
  if (check.newPhotos === 0) {
    if (check.unanalysable === 0) return null;
    const them = check.unanalysable === 1 ? "it" : "them";
    const photos = check.unanalysable === 1 ? "1 photo" : `${check.unanalysable} photos`;
    return {
      title: `${photos} in this book's folders could not be analysed`,
      description: `${floor}Whatever stopped analysis will stop it again, so Edit photos leaves ${them} out rather than counting ${them} as new on every open. Repair or replace the file and it counts as new again.`,
    };
  }
  const photos = check.newPhotos === 1 ? "1 new photo" : `${check.newPhotos} new photos`;
  const gaveUp =
    check.unanalysable === 0
      ? ""
      : check.unanalysable === 1
        ? " Another photo could not be analysed at all, and Edit photos leaves it out."
        : ` Another ${check.unanalysable} could not be analysed at all, and Edit photos leaves them out.`;
  return {
    title: `${photos} in this book's folders`,
    description: `${floor}Edit photos analyses them and brings them into the book. A photo the book has never seen is new Vision work, so that run is not instant.${gaveUp}`,
  };
}

export interface ExportProgress {
  running: boolean;
  completed: number;
  total: number;
}

// Assigned straight into a ref at the start of every export, so it must never
// be mutated in place -- the same hazard (and the same `Object.freeze` guard)
// as `initialStreamState` in `features.ts`.
export const initialExportProgress: ExportProgress = Object.freeze({
  running: false,
  completed: 0,
  total: 0,
});

/**
 * Pure reducer over `ExportEvent`s, extracted from the composable so the
 * accumulation is testable without a live Tauri `Channel` -- exactly as
 * `applyAnalysisEvent` is.
 *
 * A `progress` event carries its own `total`, so progress remains determinate
 * even if the `started` event is lost (a `Channel` send failure is logged and
 * swallowed on the Rust side).
 */
export function applyExportEvent(state: ExportProgress, event: ExportEvent): ExportProgress {
  switch (event.kind) {
    case "started":
      return { running: true, completed: 0, total: event.total };
    case "progress":
      return { running: true, completed: event.completed, total: event.total };
  }
}

/**
 * Whether a page length can be generated at all: a length that cannot hold
 * every photo the user explicitly asked for is not a choice, it is a
 * refusal, and offering it as selectable means the user's only feedback is a
 * failed generation.
 *
 * Deliberately NOT the same question as `droppedPhotos > 0`, which is a cost
 * the user is allowed to accept.
 */
export function canGenerateAt(option: PageOption): boolean {
  return option.includedOverCapacity === 0;
}

/**
 * The sentence shown against a length the included photos overflow. Mirrors
 * the wording of Rust's `IncludeOverflow` message, which is what the user
 * would see if they generated anyway.
 */
export function includeOverflowLabel(option: PageOption): string | null {
  if (option.includedOverCapacity === 0) return null;
  return `${option.includedOverCapacity} more photo${option.includedOverCapacity === 1 ? "" : "s"} marked to include than a ${option.pages}-page book holds`;
}

/**
 * Whether a photo lands in the book at the chosen length. Before a
 * recommendation exists there is no length to place photos into yet, so this
 * falls back to the cull verdict -- the same thing the contact sheet showed
 * before options existed at all.
 */
export function isPlaced(photo: { path: string; kept: boolean }, option: PageOption | undefined): boolean {
  return option ? option.selectedPaths.includes(photo.path) : photo.kept;
}

/**
 * How many of `photos` land in the book at the chosen length -- the same
 * membership `isPlaced` checks one photo at a time, counted. Drives the
 * contact sheet's toolbar count and its "In the book" filter, so both agree
 * with what the tiles dim instead of drifting back to the cull verdict once
 * a recommendation exists.
 */
export function placedCount(photos: readonly { path: string; kept: boolean }[], option: PageOption | undefined): number {
  return photos.filter((photo) => isPlaced(photo, option)).length;
}

/**
 * Every photo the user has, split by where it ends up at one length: placed,
 * good but out of room, or culled (screenshots and the repeats of a near-
 * duplicate set). The three parts add up to `total`, so a 1,043-photo trip
 * reads as 1,043 rather than as the 460 that survive culling -- which a user
 * took for a miscount. `yours` is the user's own **+** picks, all placed.
 */
export interface PhotoFunnel {
  total: number;
  placed: number;
  noRoom: number;
  culled: number;
  yours: number;
}

export function photoFunnel(total: number, recommendation: BookRecommendation, option: PageOption): PhotoFunnel {
  const noRoom = option.droppedPhotos;
  const placed = recommendation.keeperCount - noRoom;
  return { total, placed, noRoom, culled: Math.max(0, total - recommendation.keeperCount), yours: recommendation.includedCount };
}

/**
 * Each event's bar in the events panel, as fractions of the widest one: the
 * whole bar is the event's kept photos, the filled part what this length
 * places. Scaling to the largest event shows at a glance which events
 * dominate the trip and how hard each one is cut.
 */
export function eventBars(rows: readonly EventRow[]): Map<number, { kept: number; placed: number }> {
  const widest = Math.max(0, ...rows.map((row) => row.kept));
  const bars = new Map<number, { kept: number; placed: number }>();
  for (const row of rows) {
    if (widest === 0) {
      bars.set(row.event, { kept: 0, placed: 0 });
      continue;
    }
    bars.set(row.event, { kept: row.kept / widest, placed: Math.min(row.selected, row.kept) / widest });
  }
  return bars;
}

/**
 * Events getting their own place (Featured or Normal -- Brief and Skipped
 * events share a spread rather than getting one each) out of every event
 * the book has, at one page length.
 */
export function ownEventCount(option: PageOption): number {
  return option.eventsByTier.featured + option.eventsByTier.normal;
}

/**
 * The `pageItems` item label for one length: just the page count. Nuxt UI's
 * `USelect` truncated a combined "40 pages · 12 of 19 events, 85 photos"
 * label at the menu's own width, so the events/photos accounting is instead
 * `pageOptionDescription`'s job, rendered as the item's `description` (a
 * second line the control doesn't have to compete with for width).
 */
export function pageOptionLabel(option: PageOption): string {
  return `${option.pages} pages`;
}

/**
 * The `pageItems` item description for one length: how many events get
 * their own place at it, out of every event the book has, and how many
 * photos it places.
 */
export function pageOptionDescription(option: PageOption): string {
  const own = ownEventCount(option);
  const t = option.eventsByTier;
  const all = own + t.brief + t.skipped;
  return `${own} of ${all} events · ${option.selectedPaths.length} photos`;
}

/** Whether a tier gets its own page (Featured or Normal) rather than sharing a spread. */
function ownsPage(tier: Tier): boolean {
  return tier === "featured" || tier === "normal";
}

/**
 * How many events, EVENT BY EVENT, moved from sharing a spread to owning one
 * between two lengths' options -- not an aggregate delta of `ownEventCount`,
 * which can read as zero while a whole set of events actually moved and
 * happened to be offset by others that moved the other way, or read as a
 * number that names the wrong count of events when the two totals differ
 * for unrelated reasons (e.g. a length with more events overall). Only
 * events present in both options are compared; an event absent from
 * `before` (a chapter split change, say) is not counted as having "risen".
 */
export function risenEvents(before: PageOption, after: PageOption): number {
  const beforeTierByEvent = new Map(before.events.map((row) => [row.event, row.tier]));
  let rose = 0;
  for (const row of after.events) {
    const prevTier = beforeTierByEvent.get(row.event);
    if (prevTier !== undefined && !ownsPage(prevTier) && ownsPage(row.tier)) rose += 1;
  }
  return rose;
}

/**
 * "At 40 pages, 3 more events get their own pages" -- or `null` when
 * choosing `after` over `before` raised none. See `risenEvents` for what
 * counts as "raised".
 */
export function risenLabel(before: PageOption, after: PageOption): string | null {
  const rose = risenEvents(before, after);
  if (rose <= 0) return null;
  return rose === 1
    ? `At ${after.pages} pages, 1 more event gets its own page.`
    : `At ${after.pages} pages, ${rose} more events get their own pages.`;
}

/**
 * Clamps a stepper's raw input to a whole number within `range`, falling
 * back to `fallback` for anything else -- most importantly `undefined`,
 * which is what `UInputNumber` emits when its field is cleared. Passing
 * that straight to `BookOptions.featuredFloor`/`briefCap` stored `undefined`
 * on the job (a value neither field's own `min`/`max` can put back): Tauri's
 * IPC drops an `undefined` field entirely, so `recommend_book` never saw a
 * bad value to refuse -- Rust's own `#[serde(default)]` silently put its
 * default back in its place, invisibly overriding whatever the user had
 * typed until the field lost focus, which the clamp fixes.
 */
export function clampStepper(n: number | undefined, range: { min: number; max: number }, fallback: number): number {
  return typeof n === "number" && Number.isFinite(n)
    ? Math.min(range.max, Math.max(range.min, Math.round(n)))
    : fallback;
}

/** The option for a given page length, or `undefined` if it was not offered. */
export function optionFor(
  recommendation: BookRecommendation,
  pages: number,
): PageOption | undefined {
  return recommendation.options.find((option) => option.pages === pages);
}

/**
 * The option the backend recommends, falling back to the first offered one.
 *
 * The fallback is not decoration: this feeds the screen directly, and a
 * recommendation that named a length not in `options` would otherwise render
 * "undefined photos left out".
 */
export function recommendedOption(recommendation: BookRecommendation): PageOption | undefined {
  return optionFor(recommendation, recommendation.recommendedPages) ?? recommendation.options[0];
}

/** One line describing what generation produced. */
export function generatedLabel(book: GeneratedBook): string {
  const base = `${book.pageCount} pages · ${book.placedPhotos} photos placed`;
  return book.droppedPhotos > 0 ? `${base} · ${book.droppedPhotos} left out` : base;
}

export interface ExportCounts {
  blocked: boolean;
  writtenCount: number;
  failedCount: number;
  blockingCount: number;
  warningCount: number;
}

export function summarizeExport(result: ExportResult): ExportCounts {
  return {
    blocked: result.blocked,
    writtenCount: result.written.length,
    failedCount: result.failures.length,
    blockingCount: result.blocking.length,
    warningCount: result.warnings.length,
  };
}

export function blockingMessages(result: ExportResult): string[] {
  return result.blocking.map((finding) => finding.message);
}

export function warningMessages(result: ExportResult): string[] {
  return result.warnings.map((finding) => finding.message);
}

/**
 * What "Reveal in Finder" should select: the first file actually written, so
 * Finder highlights a real output rather than just opening a folder. Falls
 * back to the output directory when nothing was written (a blocked export),
 * where opening the folder is still the most useful thing available.
 */
export function revealTarget(result: ExportResult): string {
  return result.written[0] ?? result.outputDir;
}

export function lastExportLabel(project: ProjectListItem): string {
  const last = project.lastExport;
  if (!last) return "Not exported yet";
  const files = last.fileCount === 1 ? "file" : "files";
  return `${last.fileCount} ${last.format} ${files} in ${last.outputDir}`;
}

/**
 * Date-only, formatted in UTC so it reads the same regardless of the
 * machine's local timezone -- unlike `lastExportLabel` above, this is shown
 * on the home page's project picker before any book state exists, where
 * there is no other context (file count, format) to anchor the reader.
 * `null` for a project that has never been exported, so the caller decides
 * how to say so rather than this baking in one wording.
 */
export function lastExportedOn(project: ProjectListItem): string | null {
  return project.lastExport ? new Date(project.lastExport.at * 1000).toISOString().slice(0, 10) : null;
}

/**
 * The book-scoped fields that must always move together: which book was
 * generated in THIS session, which saved project was opened from disk
 * instead, its export report, and the output folder chosen for it.
 *
 * Exactly one of `generated`/`activeProject` is meant to be non-null at a
 * time. This is the fix for the bug the whole "reopen a saved project"
 * feature exists for: the backend has always supported exporting any saved
 * project, but the UI only ever gated the Export button on
 * `generated?.projectId` -- the book generated in the CURRENT session -- so
 * quitting the app made every previously saved project unexportable again
 * without regenerating it. Adding `open_project` naively, by setting its own
 * ref alongside the untouched `generated` ref, would reintroduce the same
 * shape of bug one level down: generate a book, then open a different saved
 * project, and Export would still be wired to the FIRST book's id. The two
 * functions below are the single place that decides which one wins, so
 * `useBook.ts` never has to remember to clear the other one by hand.
 */
export interface BookState {
  generated: GeneratedBook | null;
  activeProject: ProjectDetail | null;
  exportResult: ExportResult | null;
  outputDir: string | null;
}

// Assigned straight into refs on every transition, so -- like
// `initialStreamState` and `initialExportProgress` -- it must never be
// mutated in place.
export const initialBookState: BookState = Object.freeze({
  generated: null,
  activeProject: null,
  exportResult: null,
  outputDir: null,
});

/**
 * A book generated in this session supersedes any project opened from disk,
 * and its stale export report goes with it -- but the chosen output folder
 * is carried over, not cleared.
 *
 * Carrying it is currently unobservable: generating navigates to the editor
 * screen, which mounts its own `useBook` with no output folder chosen yet, so
 * nothing survives a regenerate any more. It is kept because the alternative
 * -- clearing it -- would be the wrong default the moment a caller does
 * generate twice without remounting, and because `outputDir` surviving a
 * *project switch* is the mixing this whole state machine exists to prevent
 * (see `withOpenedProject` below), which is a different question.
 */
export function withGeneratedBook(state: BookState, generated: GeneratedBook): BookState {
  return { generated, activeProject: null, exportResult: null, outputDir: state.outputDir };
}

/**
 * A project opened from disk supersedes anything generated in this session.
 * Unlike `withGeneratedBook`, `outputDir` is cleared too: opening a project
 * is a genuine switch to a different book (never a re-run of the one just
 * displayed), so a folder chosen for whatever was current before should not
 * be silently reused for it.
 */
export function withOpenedProject(project: ProjectDetail): BookState {
  return { generated: null, activeProject: project, exportResult: null, outputDir: null };
}

/**
 * The project id "Export" should target, or `null` if there is nothing to
 * export yet. Reads `generated` first: if a caller somehow leaves both set
 * (which the two functions above are written specifically to prevent), the
 * more recently generated book is the more likely intent.
 */
export function resolveExportProjectId(
  state: Pick<BookState, "generated" | "activeProject">,
): number | null {
  return state.generated?.projectId ?? state.activeProject?.id ?? null;
}

/**
 * The state after a project is deleted from the database.
 *
 * If the deleted id is the one "Export" currently targets (see
 * `resolveExportProjectId`), the WHOLE book state is cleared through
 * `initialBookState` -- not just `activeProject` set to `null`. Clearing only
 * `activeProject` would still leave a stale `outputDir` and `exportResult`
 * behind (harmless on their own), but worse, it would leave nothing wrong
 * *looking* wrong: the panel would simply vanish while Export, if it were
 * somehow still reachable, kept the dead id. Deleting a project that is
 * NEITHER the generated book nor the opened one leaves the state completely
 * untouched -- deleting some other saved project must not disturb whatever
 * is currently on screen.
 */
export function withProjectDeleted(state: BookState, deletedId: number): BookState {
  return resolveExportProjectId(state) === deletedId ? initialBookState : state;
}

/**
 * The state after a project is renamed.
 *
 * Only `activeProject` can carry a project's name at all -- a `GeneratedBook`
 * has no `name` field, because generating one does not require this session
 * to have chosen a name for anything yet. So a rename patches `activeProject`
 * in place ONLY when it is the one just renamed; every other case (a
 * different project's id, or nothing opened at all) returns `state`
 * unchanged rather than inventing something to patch.
 */
export function withProjectRenamed(state: BookState, id: number, name: string): BookState {
  if (state.activeProject && state.activeProject.id === id) {
    return { ...state, activeProject: { ...state.activeProject, name } };
  }
  return state;
}

/**
 * How many decisions a saved project carries, as a sentence -- or `null` when
 * the engine chose everything in it.
 *
 * A reopened project used to return `overrides` and show nothing at all, so
 * the decisions were invisible and unchangeable. That is the same defect that
 * started this line of work (persistence that existed but was unreachable
 * from the UI), one level down.
 */
export function selectionLabel(project: ProjectDetail): string | null {
  const states = Object.values(project.overrides);
  const included = states.filter((state) => state === "include").length;
  const excluded = states.filter((state) => state === "exclude").length;
  if (included === 0 && excluded === 0) return null;
  const parts: string[] = [];
  if (included > 0) parts.push(`${included} you included`);
  if (excluded > 0) parts.push(`${excluded} you excluded`);
  return `Your selection: ${parts.join(", ")}`;
}

export function projectDetailLabel(project: ProjectDetail): string {
  const count = project.exports.length;
  const exports =
    count === 0 ? "not exported yet" : count === 1 ? "exported once" : `exported ${count} times`;
  return `${project.pageCount} pages, ${project.photoCount} photos, ${exports}`;
}

/**
 * A book's default name: the folder it was built from. The user can change
 * it, but an unnamed project in a list is useless, so there is no empty
 * default.
 */
export function defaultProjectName(folder: string): string {
  const trimmed = folder.replace(/\/+$/, "");
  const segments = trimmed.split("/");
  return segments[segments.length - 1] || "Untitled photobook";
}

/**
 * Each folder's name for a list of them: its last segment, with its parent's
 * in front where two share a name, so two memory cards' `DCIM` folders do
 * not read as one folder listed twice.
 */
export function folderNames(folders: readonly string[]): string[] {
  const names = folders.map(defaultProjectName);
  return folders.map((folder, i) => {
    const name = names[i]!;
    if (names.indexOf(name) === names.lastIndexOf(name)) return name;
    const segments = folder.replace(/\/+$/, "").split("/");
    return segments.slice(-2).join("/");
  });
}

/**
 * The folders a book draws from, as one short label: the first folder's
 * name, and how many more there are. Several folders are one population --
 * every photo is ranked against all of them -- so the label says "and 2
 * more", never lists them, which is what the tooltip is for.
 */
export function folderListLabel(folders: readonly string[]): string {
  const [first, ...rest] = folders;
  if (!first) return "the selected folders";
  const name = defaultProjectName(first);
  if (rest.length === 0) return name;
  return `${name} and ${rest.length} more folder${rest.length === 1 ? "" : "s"}`;
}
