import { dateRange } from "./dates";

// The analysis records, the user's photo decisions and event tiers cross from
// Rust, so their types are generated from it (`bun run gen:types`, see
// `app/types/generated/`). Only the webview's own names for them live here.
import type {
  AnalysisEvent,
  AnalysisSummary,
  AnalyzedPhoto,
  EventTiers,
  Override as PhotoOverride,
  Overrides as PhotoOverrides,
  PartialAnalyzedPhoto,
  Tier,
} from "./generated";

export type {
  AnalysisEvent,
  AnalysisSummary,
  AnalyzedPhoto,
  EventTiers,
  PartialAnalyzedPhoto,
  PhotoOverride,
  PhotoOverrides,
  Tier,
};

/** The decision recorded for a photo, or `"auto"` when none has been made. */
export function overrideFor(overrides: PhotoOverrides, hash: string): PhotoOverride {
  return overrides[hash] ?? "auto";
}

/**
 * The overrides map with one decision changed, as a NEW object -- the map is
 * held in a `ref` and replaced rather than mutated, the same convention
 * `applyAnalysisEvent` follows.
 *
 * `"auto"` deletes the key rather than storing it, mirroring Rust's
 * `Overrides::set`. Storing it would create a second representation of "no
 * decision" that every comparison and every persisted row would then have to
 * treat as equal to its absence.
 */
export function withOverride(
  overrides: PhotoOverrides,
  hash: string,
  state: PhotoOverride,
): PhotoOverrides {
  const next = { ...overrides };
  if (state === "auto") {
    delete next[hash];
  } else {
    next[hash] = state;
  }
  return next;
}

/**
 * What clicking a toggle should set the photo to: pressing the state it is
 * already in returns it to `"auto"`, so the two buttons are toggles rather
 * than a one-way trip with no way back.
 */
export function toggledOverride(current: PhotoOverride, pressed: Exclude<PhotoOverride, "auto">): PhotoOverride {
  return current === pressed ? "auto" : pressed;
}

/** Type guard distinguishing a still-streaming tile from a fully-ranked one. */
export function isRanked(photo: PartialAnalyzedPhoto | AnalyzedPhoto): photo is AnalyzedPhoto {
  return "aestheticPct" in photo;
}

export const TIERS: readonly Tier[] = ["featured", "normal", "brief", "skipped"];

/** The map with every one of an event's photos set to `tier` (or cleared), as a NEW object. */
export function withEventTier(tiers: EventTiers, hashes: readonly string[], tier: Tier | "auto"): EventTiers {
  const next = { ...tiers };
  for (const hash of hashes) {
    if (tier === "auto") delete next[hash];
    else next[hash] = tier;
  }
  return next;
}

export interface FailedPhoto {
  status: "failed";
  path: string;
  message: string;
}

export type PhotoRecord = AnalyzedPhoto | FailedPhoto;

export function isFailed(record: PhotoRecord): record is FailedPhoto {
  return record.status === "failed";
}

// --- Streaming: `AnalysisEvent` arrives over a `tauri::ipc::Channel`, not
// Tauri's event system -- events are JSON-string-only and explicitly not
// designed for high-throughput/low-latency streaming per Tauri's own docs,
// which a folder of hundreds of photos with thumbnails very much is.

/**
 * Accumulated state built up from a stream of `AnalysisEvent`s over the
 * course of one `analyze_folder` run.
 */
export interface StreamState {
  scannedTotal: number;
  /** Partial photos in arrival order -- the order batches resolved in, which is input (path) order; see `applyAnalysisEvent`. */
  partialPhotos: PartialAnalyzedPhoto[];
  analysed: number;
  cached: number;
  failed: number;
  summary: AnalysisSummary | null;
}

// `useAnalysis.ts` assigns this shared, module-level object straight into
// its ref on every `analyze()` call, so it must never be mutated in place --
// doing so would leak state between analysis runs permanently. `Object.freeze`
// makes that guarantee structural: a future reducer branch that mutates
// `state` instead of spreading it throws immediately in dev/test rather than
// silently corrupting state that looks fine until the second run.
export const initialStreamState: StreamState = Object.freeze({
  scannedTotal: 0,
  partialPhotos: [],
  analysed: 0,
  cached: 0,
  failed: 0,
  summary: null,
});

/**
 * Pure reducer over `AnalysisEvent`s: the entire client-side "batching
 * accumulation" logic, extracted so it is unit-testable without a live
 * Tauri `Channel`/`invoke` -- the same reasoning `finalize_photos` and
 * `lookup_cache` document on the Rust side.
 *
 * `Batch` events are guaranteed by the Rust side (`analyze_batches_with_progress`,
 * `SidecarPool::analyze_all`) to arrive in the same order their photos were
 * submitted in, one event per resolved batch (including a failed batch,
 * which streams zero photos but still advances `failed`) -- so appending
 * `event.photos` here, in event-arrival order, reconstructs exactly the same
 * order `finalize_photos` sees before it re-sorts by path. A failed batch
 * contributes no photos and therefore cannot shift a later batch's photos to
 * the wrong position in this array.
 */
export function applyAnalysisEvent(state: StreamState, event: AnalysisEvent): StreamState {
  switch (event.kind) {
    case "scanned":
      return { ...state, scannedTotal: event.total };
    case "batch":
      return {
        ...state,
        partialPhotos: [...state.partialPhotos, ...event.photos],
        analysed: event.analysed,
        cached: event.cached,
        failed: event.failed,
      };
    case "done":
      return { ...state, summary: event.summary };
  }
}

/**
 * The photos that survive culling: exactly the ones the book is built from.
 *
 * This is a FILTER, not a rule. `book::cull::cull` in Rust decides which
 * photo survives -- dropping utility images, then keeping one winner per
 * near-duplicate cluster ranked exposure -> sharpness -> face capture
 * quality -> aesthetic -- and
 * `commands::stamp_kept` writes that verdict onto each
 * record as `kept`. Reading the flag is the whole implementation.
 *
 * It used to re-derive the rule here, and that was a real user-visible
 * defect rather than mere duplication: this copy went straight from
 * sharpness to aesthetic with no capture-quality tie-break, so on any burst
 * where two frames tied on sharpness the screen could show one survivor and
 * the exported book contain another. Copying the Rust rule more carefully
 * would only make a second implementation to keep in step; the cull also
 * filters faces to the frame and resolves clusters first, none of which this
 * side does.
 *
 * Input order is preserved, which is `finalize_photos`'s path order -- the
 * same order `cull` itself returns.
 */
export function keepers(photos: AnalyzedPhoto[]): AnalyzedPhoto[] {
  return photos.filter((photo) => photo.kept);
}

export interface EventGroup {
  eventCluster: number;
  photos: AnalyzedPhoto[];
}

/**
 * Groups photos into event chapters by `eventCluster`, ordered
 * chronologically by cluster id.
 *
 * The input array's own order is NOT chronological: it comes from
 * `finalize_photos` in Rust, which sorts by `path` for UI stability, while
 * `eventCluster` ids are assigned chronologically by capture time
 * (`cluster::event_clusters`). Filename order only matches capture order by
 * coincidence -- multiple cameras, re-exported files, or mixed prefixes all
 * break it. Grouping by first-appearance-in-input (the previous behaviour
 * here) rendered chapters under sequential "Event N" labels in whatever
 * order their earliest photo happened to sort alphabetically, not the order
 * they actually happened. Sorting by `eventCluster` numerically fixes this;
 * the undated bucket (always the highest id -- see `event_clusters`) sorts
 * last as a result, which is the desired place for it regardless of where
 * its members' filenames happen to fall.
 *
 * `chapters`, when given, replaces each photo's `eventCluster` by path: the
 * place chapters from `place_chapters`, numbered the same chronological way.
 */
export function groupByEvent(
  photos: AnalyzedPhoto[],
  chapters: Readonly<Record<string, number>> | null = null,
): EventGroup[] {
  const byCluster = new Map<number, AnalyzedPhoto[]>();

  for (const photo of photos) {
    const chapter = chapters?.[photo.path] ?? photo.eventCluster;
    let bucket = byCluster.get(chapter);
    if (!bucket) {
      bucket = [];
      byCluster.set(chapter, bucket);
    }
    bucket.push(photo);
  }

  return [...byCluster.entries()]
    .toSorted(([a], [b]) => a - b)
    .map(([eventCluster, groupPhotos]) => ({ eventCluster, photos: groupPhotos }));
}

/**
 * Every photo hash belonging to one event, resolved over ALL of `photos` --
 * never a filtered subset -- with the same chapter override the sheet uses.
 *
 * `book::events::resolve` (Rust) tiers an event by ALL its photos, not just
 * the ones a filter happens to show. Collecting hashes from a filtered list
 * (e.g. under "In the book") stores a tier for photos the control never
 * displayed and misses the ones it hid, so setting Auto after Featured could
 * leave the hidden photos Featured forever, and Skip could make the whole
 * event vanish out from under its own control.
 */
export function eventHashes(
  photos: AnalyzedPhoto[],
  chapters: Readonly<Record<string, number>> | null,
  event: number,
): string[] {
  return (
    groupByEvent(photos, chapters)
      .find((group) => group.eventCluster === event)
      ?.photos.map((p) => p.hash) ?? []
  );
}

/**
 * An event's display title: the place name when one exists, else the date
 * range its photos were taken over, else "Event N"
 * numbered by position among ALL of the job's events -- never a filtered
 * subset, so the number stays the same whether "In the book" is on or off
 * and matches the events panel, which lists every event regardless of the
 * sheet's filter. Numbering from a filtered list could show "Event 0" for a
 * hidden event, shift every number when the filter changes, and make a
 * "Similar to …" reason name the wrong event entirely.
 *
 * Build the titles once in unfiltered order. Looking up each group in the
 * list by id for every header made this quadratic in the number of events.
 */
export function eventTitlesById(
  groups: EventGroup[],
  names: Readonly<Record<number, string>>,
): Record<number, string> {
  const titles: Record<number, string> = {};
  for (const [index, group] of groups.entries()) {
    const event = group.eventCluster;
    const named = names[event];
    if (named !== undefined) {
      titles[event] = named;
      continue;
    }
    let first = Infinity;
    let last = -Infinity;
    for (const photo of group.photos) {
      const date = photo.exif?.captureDate;
      if (date == null) continue;
      first = Math.min(first, date);
      last = Math.max(last, date);
    }
    titles[event] = first <= last ? dateRange(first, last) : `Event ${index + 1}`;
  }
  return titles;
}

/**
 * Counts how many non-utility photos share each near-duplicate cluster, so a
 * surviving photo can be labelled with the size of the burst it came from.
 */
export function burstSizes(photos: AnalyzedPhoto[]): Map<number, number> {
  const sizes = new Map<number, number>();

  for (const photo of photos) {
    if (photo.isUtility) continue;
    sizes.set(photo.nearDupCluster, (sizes.get(photo.nearDupCluster) ?? 0) + 1);
  }

  return sizes;
}

/**
 * Converts a smile-likelihood fraction (0...1) into a whole-number percent
 * for display, or `null` when no usable signal exists.
 *
 * Must use `== null` (loose equality), which is true for both `null` and
 * `undefined`. Swift's synthesized `Codable` uses `encodeIfPresent` for
 * optional properties, so a `nil` `smileFraction` never reaches the wire as
 * `smileFraction: null` -- the key is omitted entirely, and `JSON.parse`
 * leaves it `undefined`. A strict `=== null` check here lets `undefined`
 * through to `Math.round(undefined * 100)`, which is `NaN` -- and `NaN`
 * happily fails a `!== null` render guard too, so it reaches the DOM as the
 * literal string "NaN%". This fires whenever a face has unusable pose
 * (|yaw| or |pitch| > 30 degrees) or too few lip landmark points, which is
 * routine on real photos.
 */
export function smilePercent(fraction: number | null | undefined): number | null {
  return fraction == null ? null : Math.round(fraction * 100);
}

/** Returns the last path segment, for showing a folder name instead of a full path. */
export function basename(path: string): string {
  const trimmed = path.replace(/\/+$/, "");
  const segments = trimmed.split("/");
  return segments[segments.length - 1] || path;
}

/**
 * Picks the single top-ranked photo from a group (an event chapter's kept
 * photos), by aesthetic percentile, tie-broken by sharpness percentile.
 * This is the one "hero" per group: the outline and star mark exactly
 * this photo and nothing else, so the marking stays meaningful.
 */
export function pickHero(photos: AnalyzedPhoto[]): AnalyzedPhoto | undefined {
  let best: AnalyzedPhoto | undefined;

  for (const photo of photos) {
    if (
      !best ||
      photo.aestheticPct > best.aestheticPct ||
      (photo.aestheticPct === best.aestheticPct && photo.sharpnessPct > best.sharpnessPct)
    ) {
      best = photo;
    }
  }

  return best;
}
