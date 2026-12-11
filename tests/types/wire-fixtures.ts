/**
 * Every wire fixture, checked against the type generated from the Rust struct
 * that writes it. Never run, only type-checked: `bun run typecheck` compiles
 * this file with `tests/types/tsconfig.json`, so a fixture whose keys no
 * longer match Rust's type fails the typecheck, beside the Rust test that
 * asserts the same file against the real serialised value.
 *
 * A JSON import widens every string to `string`, so a literal `"kind"` in a
 * fixture can never match the generated `"checked"`. `Widen` widens the
 * generated type the same way before comparing. What survives is every key
 * and every value's JSON type. What is lost is the tag: a variant with a tag
 * of its own and no other fields (`{ kind: "failed" }`) accepts any record
 * that carries a `kind`, so a renamed key in a variant fixture can slip past
 * this check. The Rust and TypeScript halves in `tests/fixtures/wire/` still
 * pin those values.
 */

import type {
  AgentView,
  BookEdit,
  BookLayout,
  BookRecommendation,
  CacheStatus,
  CustomLayout,
  CustomLayoutError,
  EventTiers,
  ExportEvent,
  ExportResult,
  GeneratedBook,
  GraphicsStatus,
  ModelEvent,
  ModelRequestError,
  Overrides,
  PrintSpec,
  Problem,
  ProjectDetail,
  ProjectListItem,
  RefusedLayout,
  SpecCheck,
} from "../../app/types/generated";
import agentView from "../fixtures/wire/agent-view.json";
import bookEdits from "../fixtures/wire/book-edits.json";
import bookLayout from "../fixtures/wire/book-layout.json";
import bookRecommendation from "../fixtures/wire/book-recommendation.json";
import cacheStatus from "../fixtures/wire/cache-status.json";
import customLayouts from "../fixtures/wire/custom-layouts.json";
import eventTiers from "../fixtures/wire/event-tiers.json";
import exportEvents from "../fixtures/wire/export-events.json";
import exportResultBlocked from "../fixtures/wire/export-result-blocked.json";
import exportResult from "../fixtures/wire/export-result.json";
import generatedBook from "../fixtures/wire/generated-book.json";
import graphicsStatus from "../fixtures/wire/graphics-status.json";
import legacyPrintSpec from "../fixtures/wire/legacy-print-spec.json";
import modelEvents from "../fixtures/wire/model-events.json";
import photoOverrides from "../fixtures/wire/photo-overrides.json";
import projectDetail from "../fixtures/wire/project-detail.json";
import projectList from "../fixtures/wire/project-list.json";
import specCheck from "../fixtures/wire/spec-check.json";

/** `T` as a JSON import types it: every string, number and boolean literal widened. */
type Widen<T> = T extends string
  ? string
  : T extends number
    ? number
    : T extends boolean
      ? boolean
      : T extends readonly (infer U)[]
        ? Widen<U>[]
        : T extends object
          ? { [K in keyof T]: Widen<T[K]> }
          : T;

export const checked = [
  agentView satisfies Widen<AgentView>,
  bookEdits satisfies Widen<BookEdit[]>,
  bookLayout satisfies Widen<BookLayout>,
  bookRecommendation satisfies Widen<BookRecommendation>,
  cacheStatus satisfies Widen<CacheStatus>,
  customLayouts satisfies Widen<{
    layouts: CustomLayout[];
    problems: Problem[];
    refused: RefusedLayout;
    errors: CustomLayoutError[];
  }>,
  eventTiers satisfies Widen<EventTiers>,
  exportEvents satisfies Widen<ExportEvent[]>,
  exportResultBlocked satisfies Widen<ExportResult>,
  exportResult satisfies Widen<ExportResult>,
  generatedBook satisfies Widen<GeneratedBook>,
  graphicsStatus satisfies Widen<GraphicsStatus>,
  // A spec saved before the cover wrap existed, and what it loads as.
  legacyPrintSpec satisfies Widen<{ legacy: Omit<PrintSpec, "coverWrapIn">; loadsAs: PrintSpec }>,
  modelEvents satisfies Widen<{
    stream: ModelEvent[];
    failed: ModelEvent;
    cancelled: ModelEvent;
    errors: ModelRequestError[];
  }>,
  photoOverrides satisfies Widen<Overrides>,
  projectDetail satisfies Widen<ProjectDetail>,
  projectList satisfies Widen<ProjectListItem[]>,
  specCheck satisfies Widen<SpecCheck[]>,
];
