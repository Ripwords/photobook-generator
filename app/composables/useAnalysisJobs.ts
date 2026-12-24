import { Channel } from "@tauri-apps/api/core";
import { call } from "~/ipc/commands";
import { open } from "@tauri-apps/plugin-dialog";
// Imported explicitly rather than left to Nuxt's auto-imports so this file
// runs under plain vitest -- see `tests/jobs.test.ts`.
import { reactive, ref, watch } from "vue";
import {
  BRIEF_CAP_RANGE,
  DEFAULT_BOOK_OPTIONS,
  FEATURED_FLOOR_RANGE,
  defaultProjectName,
  type BookOptions,
} from "~/types/book";
import {
  applyAnalysisEvent,
  initialStreamState,
  TIERS,
  type AnalysisEvent,
  type EventTiers,
  type PhotoOverrides,
  type StreamState,
  type Tier,
} from "~/types/features";
import type { ReplacedProject } from "~/types/navigation";
import type { PrintSpec } from "~/types/printSpec";

/**
 * One book in the making: the folders being analysed, what the analysis has
 * produced so far, and the user's own decisions over it.
 *
 * It lives in a store, not in the select screen, because the screen comes and
 * goes. A job keeps streaming while the user is in the library or another
 * book, and its decisions are waiting when they come back.
 */
export interface AnalysisJob {
  readonly id: number;
  name: string;
  /** The folders analysed, first picked first. Their union is one set. */
  folders: string[];
  /** The saved book this draft re-edits and can be generated back over. */
  replacing: ReplacedProject | null;
  /** That book's saved decisions, applied once its analysis is done. */
  restoreOverrides: PhotoOverrides;
  /** That book's saved tier choices, applied once its analysis is done. */
  restoreTiers: EventTiers;
  /** The streamed run, accumulated by `applyAnalysisEvent`. */
  stream: StreamState;
  running: boolean;
  error: string | null;
  /** The user's include/exclude decisions about the current run's photos. */
  overrides: PhotoOverrides;
  /** The user's tier choices for the current run's events. */
  tiers: EventTiers;
  /**
   * The print size the book will be generated at. `null` is the app's
   * default, which only Rust knows -- see `default_print_spec`.
   */
  spec: PrintSpec | null;
  pages: number | null;
  /** The book's switches, such as splitting chapters by place. */
  options: BookOptions;
}

export interface NewJob {
  /** Blank falls back to the first folder's name. */
  name: string;
  folders: string[];
  replacing?: ReplacedProject | null;
  restoreOverrides?: PhotoOverrides;
  restoreTiers?: EventTiers;
  spec?: PrintSpec | null;
  pages?: number | null;
  options?: BookOptions;
}

/**
 * What is saved of a draft so it survives a restart. Not its photos: those
 * come back from the analysis cache when the draft is analysed again.
 */
export interface SavedDraft {
  id: number;
  name: string;
  folders: string[];
  replacing: ReplacedProject | null;
  /** The decisions to apply once the draft is analysed again. */
  overrides: PhotoOverrides;
  /** The tier choices to apply once the draft is analysed again. */
  tiers: EventTiers;
  spec: PrintSpec | null;
  pages: number | null;
  options: BookOptions;
}

/**
 * A job as it is saved. Until its analysis is done, its decisions are still
 * the ones waiting to be applied -- those of the book it re-edits, if any.
 */
export function savedDraft(job: AnalysisJob): SavedDraft {
  const analysed = !job.running && job.stream.summary !== null;
  return {
    id: job.id,
    name: job.name,
    folders: [...job.folders],
    replacing: job.replacing ? { ...job.replacing } : null,
    overrides: { ...(analysed ? job.overrides : job.restoreOverrides) },
    tiers: { ...(analysed ? job.tiers : job.restoreTiers) },
    pages: job.pages,
    spec: job.spec ? { ...job.spec } : null,
    options: { ...job.options },
  };
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

const SPEC_KEYS = ["pageWIn", "pageHIn", "bleedIn", "gutterIn", "safeMarginIn", "minDpi", "warnDpi"] as const;

/**
 * The wrap a spec saved before covers existed is read with: Rust's own
 * serde default for `coverWrapIn`. Pinned to it from both sides by
 * `tests/fixtures/wire/legacy-print-spec.json`.
 */
const LEGACY_COVER_WRAP_IN = 0.75;

/**
 * A saved print size, or `null` for the default. Shape only: Rust validates
 * it again when the book is generated, and refuses one that makes no sense.
 */
function parseSpec(value: unknown): PrintSpec | null {
  if (!isRecord(value)) return null;
  const spec = {} as PrintSpec;
  for (const key of SPEC_KEYS) {
    const n = value[key];
    if (typeof n !== "number" || !Number.isFinite(n)) return null;
    spec[key] = n;
  }
  const wrap = value.coverWrapIn ?? LEGACY_COVER_WRAP_IN;
  if (typeof wrap !== "number" || !Number.isFinite(wrap)) return null;
  spec.coverWrapIn = wrap;
  return spec;
}

function inRange(value: unknown, range: { min: number; max: number }, fallback: number): number {
  return typeof value === "number" && Number.isInteger(value) && value >= range.min && value <= range.max
    ? value
    : fallback;
}

/** Saved options, with anything missing, torn or out of range read as the default. */
function parseOptions(value: unknown): BookOptions {
  if (!isRecord(value)) return { ...DEFAULT_BOOK_OPTIONS };
  return {
    places: value.places === true,
    featuredFloor: inRange(value.featuredFloor, FEATURED_FLOOR_RANGE, DEFAULT_BOOK_OPTIONS.featuredFloor),
    briefCap: inRange(value.briefCap, BRIEF_CAP_RANGE, DEFAULT_BOOK_OPTIONS.briefCap),
  };
}

/**
 * Reads a saved draft back, or `null` for one this version cannot use. A
 * draft saved before print sizes existed, or with a torn one, is still a
 * draft: it gets the default size rather than being thrown away. The same
 * goes for options, which read as their defaults.
 */
export function parseSavedDraft(json: string): SavedDraft | null {
  let value: unknown;
  try {
    value = JSON.parse(json);
  } catch {
    return null;
  }
  if (!isRecord(value)) return null;
  const { id, name, folders, replacing, overrides, tiers, spec, options } = value;
  if (typeof id !== "number" || typeof name !== "string") return null;
  if (!Array.isArray(folders) || folders.length === 0) return null;
  if (!folders.every((folder) => typeof folder === "string")) return null;
  const replaced =
    isRecord(replacing) && typeof replacing.id === "number" && typeof replacing.name === "string"
      ? { id: replacing.id, name: replacing.name }
      : null;
  const decisions: PhotoOverrides = {};
  if (isRecord(overrides)) {
    for (const [hash, state] of Object.entries(overrides)) {
      if (state === "include" || state === "exclude") decisions[hash] = state;
    }
  }
  const chosenTiers: EventTiers = {};
  if (isRecord(tiers)) {
    for (const [hash, tier] of Object.entries(tiers)) {
      if (typeof tier !== "string" || !(TIERS as readonly string[]).includes(tier)) return null;
      chosenTiers[hash] = tier as Tier;
    }
  }
  return {
    id,
    name,
    folders,
    replacing: replaced,
    overrides: decisions,
    tiers: chosenTiers,
    pages: typeof value.pages === "number" && Number.isSafeInteger(value.pages) && value.pages > 0 ? value.pages : null,
    spec: parseSpec(spec),
    options: parseOptions(options),
  };
}

/** The run a job's photos came from -- see `AnalysisSummary.runId`. `0` until it is done. */
export function jobRunId(job: AnalysisJob): number {
  return job.stream.summary?.runId ?? 0;
}

/** Photos accounted for so far (analysed, cached or failed), out of the scanned total. */
export function jobProgress(job: AnalysisJob): { processed: number; total: number } {
  const { analysed, cached, failed, scannedTotal } = job.stream;
  return { processed: analysed + cached + failed, total: scannedTotal };
}

/** Opens the folder picker and returns what was chosen, without analysing it. */
export async function pickFolders(): Promise<string[]> {
  const picked = await open({ directory: true, multiple: true });
  return typeof picked === "string" ? [picked] : (picked ?? []);
}

/**
 * Rust keeps every finished run's photos so overrides can be judged without
 * sending them back. A run no job will ask about again is dropped. A failure
 * here costs only memory until the app quits, so it is logged and not shown.
 */
function forgetRun(runId: number) {
  if (runId === 0) return;
  call("forget_run", { runId }).catch((error: unknown) => {
    console.warn(`could not forget analysis run ${runId}`, error);
  });
}

export function createAnalysisJobs() {
  const jobs = ref<AnalysisJob[]>([]);
  let nextId = 1;
  /** Bumped per run of a job, so a superseded run's late events are ignored. */
  const attempts = new Map<number, number>();
  const settledListeners = new Set<(job: AnalysisJob) => void>();

  function find(id: number): AnalysisJob | undefined {
    return jobs.value.find((job) => job.id === id);
  }

  async function run(job: AnalysisJob) {
    const attempt = (attempts.get(job.id) ?? 0) + 1;
    attempts.set(job.id, attempt);
    const current = () => attempts.get(job.id) === attempt && find(job.id) === job;

    forgetRun(jobRunId(job));
    job.running = true;
    job.error = null;
    job.stream = initialStreamState;
    // A new run is a new set of photos, and a decision keyed by content hash
    // must not carry into it.
    job.overrides = {};
    job.tiers = {};

    // A `Channel`, not Tauri's event system, which is JSON-string-only and
    // not built for this volume.
    const onEvent = new Channel<AnalysisEvent>();
    // oxlint-disable-next-line unicorn/prefer-add-event-listener -- not an EventTarget
    onEvent.onmessage = (event) => {
      if (current() && job.running) job.stream = applyAnalysisEvent(job.stream, event);
    };

    try {
      // The return value, not the `Done` event, is the authoritative summary:
      // Rust swallows a failed send, and a large `Done` can land after this
      // resolves. The reducer's `done` case is idempotent for that reason.
      const summary = await call("analyze_folders", {
        folders: [...job.folders],
        onEvent,
      });
      if (!current()) {
        forgetRun(summary.runId);
        return;
      }
      job.stream = applyAnalysisEvent(job.stream, { kind: "done", summary });
      if (Object.keys(job.restoreOverrides).length > 0) {
        job.overrides = { ...job.restoreOverrides };
      }
      if (Object.keys(job.restoreTiers).length > 0) {
        job.tiers = { ...job.restoreTiers };
      }
    } catch (error) {
      if (current()) job.error = String(error);
    }
    if (!current()) return;
    // The sheet now renders the final records. Release the streaming copy,
    // and ignore channel events still in transit after invoke resolved.
    job.stream = { ...job.stream, partialPhotos: [] };
    job.running = false;
    for (const listener of settledListeners) listener(job);
  }

  /** Adds a job and starts analysing it. Returns its id. */
  function startJob(options: NewJob): number {
    return addJob(options, nextId++);
  }

  function addJob(options: NewJob, id: number): number {
    const job = reactive<AnalysisJob>({
      id,
      name: options.name.trim() || defaultProjectName(options.folders[0] ?? ""),
      folders: [...options.folders],
      replacing: options.replacing ?? null,
      restoreOverrides: { ...options.restoreOverrides },
      restoreTiers: { ...options.restoreTiers },
      stream: initialStreamState,
      running: true,
      error: null,
      overrides: {},
      tiers: {},
      pages: options.pages ?? null,
      spec: options.spec ?? null,
      options: { ...(options.options ?? DEFAULT_BOOK_OPTIONS) },
    }) as AnalysisJob;
    jobs.value.push(job);
    void run(job);
    return job.id;
  }

  function retry(id: number) {
    const job = find(id);
    if (job) void run(job);
  }

  /**
   * Analyses other folders in place of the job's. A book built from other
   * folders is not an update of the one it came from, so it stops replacing
   * it, and that book's decisions no longer apply.
   */
  function changeFolders(id: number, folders: string[]) {
    const job = find(id);
    if (!job || folders.length === 0) return;
    if (folders.join("\n") !== job.folders.join("\n")) {
      job.replacing = null;
      job.restoreOverrides = {};
      job.restoreTiers = {};
    }
    job.folders = [...folders];
    void run(job);
  }

  /**
   * Analyses the job again over a grown or shrunk folder list. The set is the
   * same book's, so it keeps re-editing that book, and every decision about a
   * photo still in the set carries into the new run. Decisions about photos
   * that left are kept too: they apply to nothing, and come back into force
   * if the folder is added again.
   */
  function refold(job: AnalysisJob, folders: string[]) {
    const analysed = !job.running && job.stream.summary !== null;
    if (analysed) {
      job.restoreOverrides = { ...job.overrides };
      job.restoreTiers = { ...job.tiers };
    }
    job.folders = folders;
    void run(job);
  }

  /** Adds folders to the job's set, first picked first, skipping any it has. */
  function addFolders(id: number, folders: string[]) {
    const job = find(id);
    if (!job) return;
    const next = [...new Set([...job.folders, ...folders])];
    if (next.length > job.folders.length) refold(job, next);
  }

  /** Takes a folder out of the job's set. A job always keeps at least one. */
  function removeFolder(id: number, folder: string) {
    const job = find(id);
    if (!job || job.folders.length < 2 || !job.folders.includes(folder)) return;
    refold(job, job.folders.filter((other) => other !== folder));
  }

  function rename(id: number, name: string) {
    const job = find(id);
    if (job) job.name = name;
  }

  function setSpec(id: number, spec: PrintSpec | null) {
    const job = find(id);
    if (job) job.spec = spec ? { ...spec } : null;
  }

  function setOptions(id: number, options: BookOptions) {
    const job = find(id);
    if (job) job.options = { ...options };
  }

  /**
   * Drops a job, discarded or generated. A running job's result is forgotten
   * when it arrives, since Rust cannot be stopped part-way through a gather.
   */
  function remove(id: number) {
    const job = find(id);
    if (!job) return;
    jobs.value = jobs.value.filter((other) => other !== job);
    attempts.delete(id);
    if (!job.running) forgetRun(jobRunId(job));
  }

  /** The draft already re-editing a saved book, so "Edit photos" twice opens one draft. */
  function jobForProject(projectId: number): AnalysisJob | undefined {
    return jobs.value.find((job) => job.replacing?.id === projectId);
  }

  /** Called once each time a job's run finishes, succeeded or failed. */
  function onSettled(listener: (job: AnalysisJob) => void): () => void {
    settledListeners.add(listener);
    return () => settledListeners.delete(listener);
  }

  const storageError = ref<string | null>(null);
  // A job created during startup can already own a session id that the
  // database used. Keep both identities stable without moving the saved row.
  const rowIds = new WeakMap<AnalysisJob, number>();
  const saved = new Map<number, string>();
  let writes = Promise.resolve();

  function draftSnapshot() {
    return new Map(jobs.value.map((job) => {
      const id = rowIds.get(job) ?? job.id;
      return [id, JSON.stringify({ ...savedDraft(job), id })] as const;
    }));
  }

  // Compare against confirmed writes inside the queue. A failed operation
  // stays dirty so the next snapshot (including window close) retries it.
  function syncSaved(current = draftSnapshot()) {
    writes = writes.then(async () => {
      let failure: string | null = null;
      for (const id of new Set([...current.keys(), ...saved.keys()])) {
        const json = current.get(id);
        if (saved.get(id) === json) continue;
        try {
          if (json === undefined) {
            await call("delete_draft", { id });
            saved.delete(id);
          } else {
            await call("save_draft", { id, json });
            saved.set(id, json);
          }
        } catch (error) {
          failure = String(error);
        }
      }
      storageError.value = failure;
    });
  }

  /**
   * Brings back the drafts saved when the app last quit, analyses each again,
   * and from then on saves every change. Their photos come from the analysis
   * cache, so a draft whose folders were analysed comes back in moments.
   *
   * Once per store: the page calls this on mount, and a dev hot reload
   * remounts it against the same store, so a second call must not restore
   * every draft again under fresh ids (it once left a user twelve copies).
   */
  let restoring: Promise<void> | undefined;
  function restoreDrafts(): Promise<void> {
    restoring ??= loadDrafts();
    return restoring;
  }

  async function loadDrafts() {
    let rows: [number, string][];
    try {
      rows = await call("list_drafts");
    } catch (error) {
      // Do not start upserting into a database whose ids we couldn't read.
      storageError.value = String(error);
      restoring = undefined;
      return;
    }
    const reserved = new Set(rows.map(([id]) => id));
    for (const id of reserved) nextId = Math.max(nextId, id + 1);
    for (const job of jobs.value) {
      if (reserved.has(job.id)) rowIds.set(job, nextId++);
    }
    for (const [id, json] of rows) {
      const draft = parseSavedDraft(json);
      if (!draft) continue;
      saved.set(id, json);
      const sessionId = find(id) ? nextId++ : id;
      addJob(
        {
          name: draft.name,
          folders: draft.folders,
          replacing: draft.replacing,
          restoreOverrides: draft.overrides,
          restoreTiers: draft.tiers,
          pages: draft.pages,
          spec: draft.spec,
          options: draft.options,
        },
        sessionId,
      );
      if (sessionId !== id) rowIds.set(find(sessionId)!, id);
    }
    watch(draftSnapshot, syncSaved, {
      immediate: true,
    });
  }

  /** Waits for every save so far to be written. */
  async function flushDrafts() {
    await restoreDrafts();
    if (!restoring) return;
    syncSaved();
    await writes;
  }

  return {
    jobs,
    find,
    startJob,
    retry,
    changeFolders,
    addFolders,
    removeFolder,
    rename,
    setSpec,
    setOptions,
    remove,
    jobForProject,
    onSettled,
    restoreDrafts,
    flushDrafts,
    storageError,
  };
}

export type AnalysisJobs = ReturnType<typeof createAnalysisJobs>;

let shared: AnalysisJobs | undefined;

/** The app's one job store. The app is a single-window SPA, so module state is the store. */
export function useAnalysisJobs(): AnalysisJobs {
  shared ??= createAnalysisJobs();
  return shared;
}
