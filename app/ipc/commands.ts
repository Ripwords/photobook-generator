/**
 * Every Tauri command the webview calls, with its arguments and its answer.
 *
 * `call("open_project", { id })` is checked three ways: the name must be a key
 * of `Commands`, the arguments must match exactly (a misspelt or extra key is
 * an error), and the answer is typed. Every argument and answer type is
 * generated from Rust (`bun run gen:types`), so a renamed Rust field breaks
 * `bun run typecheck` here or at a caller.
 *
 * What nothing checks: that each entry below names the type the Rust command
 * really takes and returns. The entries are written by hand from the
 * `#[tauri::command]` signatures in `src-tauri/src/commands.rs` and
 * `src-tauri/src/providers/commands.rs`. `tests/ipc-commands.test.ts` checks
 * that the keys match `generate_handler!` in `src-tauri/src/lib.rs` exactly,
 * so a command cannot be added or removed on one side alone, but a wrong
 * result type here would only show up as a wrong value at runtime.
 *
 * Argument keys are camelCase: Tauri renames each snake_case Rust parameter.
 * A Rust `Option<T>` parameter may be left out or sent as `null`. A command
 * that returns `()` answers `null`. Rejections are not typed: most commands
 * reject with a string, and the ones that reject with a structured error say
 * so in `Commands` below.
 *
 * `invoke` from `@tauri-apps/api/core` is banned everywhere else by oxlint
 * (`no-restricted-imports` in `.oxlintrc.json`).
 */

import { invoke } from "@tauri-apps/api/core";
import type { Channel } from "@tauri-apps/api/core";
import type {
  AgentView,
  AnalysisEvent,
  AnalysisSummary,
  BookEdit,
  BookLayout,
  BookOptions,
  BookRecommendation,
  BuiltinLayout,
  CacheStatus,
  CoverSide,
  CustomLayout,
  EventTiers,
  ExportEvent,
  ExportResult,
  FolderCheck,
  GeneratedBook,
  GraphicsMode,
  GraphicsStatus,
  HistoryStatus,
  ImportedPhoto,
  KeyStatus,
  LayoutShape,
  ModelEvent,
  Overrides,
  PlaceChapters,
  PlacementRef,
  PreviewItem,
  PrintSpec,
  Problem,
  ProjectDetail,
  ProjectListItem,
  Provider,
  ProviderId,
  ProviderStatus,
  RawPrintSpec,
  SendEvent,
  SendPlan,
  SlotCandidate,
  SpecCheck,
  Step,
} from "~/types/generated";

export interface Commands {
  // --- analysis and drafts (`commands.rs`)
  analyze_folders: { args: { folders: string[]; onEvent: Channel<AnalysisEvent> }; result: AnalysisSummary };
  forget_run: { args: { runId: number }; result: null };
  list_drafts: { args: undefined; result: [number, string][] };
  save_draft: { args: { id: number; json: string }; result: null };
  delete_draft: { args: { id: number }; result: null };
  apply_photo_overrides: { args: { runId: number; overrides: Overrides }; result: string[] };
  recommend_book: {
    args: { runId: number; overrides?: Overrides | null; tiers?: EventTiers | null; options?: BookOptions | null };
    result: BookRecommendation;
  };
  place_chapters: { args: { runId: number }; result: PlaceChapters };
  /** A town name by place chapter id, for the chapters that have one. */
  place_names: { args: { runId: number }; result: Record<number, string> };

  // --- books
  generate_book: {
    args: {
      /** The analysis to build from; Rust holds its photos. See `AnalysisSummary.runId`. */
      runId: number;
      pages?: number | null;
      name: string;
      sourceFolders: string[];
      seed?: number | null;
      overrides?: Overrides | null;
      spec?: PrintSpec | null;
      options?: BookOptions | null;
      tiers?: EventTiers | null;
    };
    result: GeneratedBook;
  };
  default_print_spec: { args: undefined; result: PrintSpec };
  check_print_spec: { args: { projectId?: number | null; spec: RawPrintSpec }; result: SpecCheck };
  export_book: { args: { projectId: number; outputDir: string; onEvent: Channel<ExportEvent> }; result: ExportResult };
  list_projects: { args: undefined; result: ProjectListItem[] };
  open_project: { args: { id: number }; result: ProjectDetail };
  book_layout: { args: { projectId: number }; result: BookLayout };
  folder_check: { args: { projectId: number }; result: FolderCheck };
  import_photo: { args: { projectId: number; path: string }; result: ImportedPhoto };
  step_book: { args: { projectId: number; step: Step }; result: BookLayout };
  book_history: { args: { projectId: number }; result: HistoryStatus };
  edit_book: { args: { projectId: number; edit: BookEdit }; result: BookLayout };
  slot_candidates: { args: { projectId: number; placement: PlacementRef }; result: SlotCandidate[] };
  cover_candidates: { args: { projectId: number; side: CoverSide }; result: SlotCandidate[] };
  page_candidates: { args: { projectId: number }; result: SlotCandidate[] };
  delete_project: { args: { id: number }; result: null };
  restore_project: { args: { id: number }; result: null };
  rename_project: { args: { id: number; name: string }; result: null };
  set_favourite: { args: { id: number; favourite: boolean }; result: null };
  reveal_in_finder: { args: { path: string }; result: null };

  // --- the book agent. Both reject with an `AgentError`.
  agent_view: { args: { projectId: number }; result: AgentView };
  agent_edit: { args: { projectId: number; edit: BookEdit }; result: AgentView };
  set_api_key: { args: { provider: Provider; key: string }; result: null };
  clear_api_key: { args: { provider: Provider }; result: null };
  api_key_status: { args: undefined; result: KeyStatus };
  /** Rejects with a `ModelRequestError`; everything after acceptance arrives on `onEvent`. */
  model_request: {
    args: { id: string; provider: Provider; path: string; body: string; onEvent: Channel<ModelEvent> };
    result: null;
  };
  cancel_model_request: { args: { id: string }; result: null };

  // --- user layouts. All but the last reject with a `CustomLayoutError`.
  list_builtin_layouts: { args: undefined; result: BuiltinLayout[] };
  list_custom_layouts: { args: undefined; result: CustomLayout[] };
  create_custom_layout: { args: { name: string; shape: LayoutShape }; result: CustomLayout };
  update_custom_layout: { args: { id: string; shape: LayoutShape }; result: CustomLayout };
  rename_custom_layout: { args: { id: string; name: string }; result: CustomLayout };
  duplicate_custom_layout: { args: { id: string }; result: CustomLayout };
  delete_custom_layout: { args: { id: string }; result: null };
  set_custom_layout_auto: { args: { id: string; auto: boolean }; result: CustomLayout };
  check_custom_layout: { args: { shape: LayoutShape; spec?: PrintSpec | null }; result: Problem[] };

  // --- storage and graphics
  cache_status: { args: undefined; result: CacheStatus };
  set_cache_limit: { args: { limitBytes: number }; result: CacheStatus };
  clear_unused_cache: { args: undefined; result: CacheStatus };
  graphics_status: { args: undefined; result: GraphicsStatus };
  set_graphics_mode: { args: { mode: GraphicsMode }; result: GraphicsStatus };
  /** Streams hash -> preview file path batches on `onBatch`. */
  photo_previews: { args: { items: PreviewItem[]; onBatch: Channel<Record<string, string>> }; result: null };

  // --- print services (`providers/commands.rs`)
  provider_status: { args: { provider: ProviderId }; result: ProviderStatus };
  provider_sign_in: { args: { provider: ProviderId }; result: ProviderStatus };
  provider_sign_out: { args: { provider: ProviderId }; result: null };
  provider_send_plan: { args: { projectId: number; provider: ProviderId }; result: SendPlan };
  send_to_provider: { args: { projectId: number; provider: ProviderId; onEvent: Channel<SendEvent> }; result: null };
  open_provider_projects: { args: { provider: ProviderId }; result: null };
}

export type Command = keyof Commands;
export type CommandArgs<K extends Command> = Commands[K]["args"];
export type CommandResult<K extends Command> = Commands[K]["result"];

// Both the agent and editor read, modify and save a whole book in Rust.
// Serialise those calls per book in this single webview, including the
// editor's layout refresh, so a second edit never starts from a stale copy.
const pendingEdits = new Map<number, Promise<unknown>>();

/** Calls a Rust command. A command that takes no arguments is called with none. */
export function call<K extends Command>(
  command: K,
  ...args: CommandArgs<K> extends undefined ? [] : [CommandArgs<K>]
): Promise<CommandResult<K>> {
  const [payload] = args;
  if (payload === undefined) return invoke(command);
  const send = () => invoke<CommandResult<K>>(command, payload);
  if (
    (command !== "agent_edit" && command !== "edit_book" && command !== "step_book" && command !== "book_layout") ||
    !("projectId" in payload) || payload.projectId == null
  ) return send();

  const id = payload.projectId;
  const previous = pendingEdits.get(id);
  const result = previous ? previous.then(send, send) : send();
  pendingEdits.set(id, result);
  const release = () => {
    if (pendingEdits.get(id) === result) pendingEdits.delete(id);
  };
  void result.then(release, release);
  return result;
}
