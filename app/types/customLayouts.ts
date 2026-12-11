/**
 * The user's own layouts, as the webview holds them.
 *
 * **Nothing here decides whether a layout is valid.** `src-tauri/src/custom_layouts.rs`
 * owns every rule and words every message: a save is refused with
 * `CustomLayoutError` `invalid`, and a book that cannot print a layout lists it
 * on the opening's `refused` with the same `Problem`s. The UI shows `message`
 * as it arrives. `check_custom_layout` answers the same question for a shape
 * still being drawn, so an editor can show problems before saving.
 *
 * The library is global: one list in the app database, shared by every book.
 * Changes reach the next command; nothing is cached across commands.
 */

import type {
  BleedEdge,
  BuiltinLayout,
  CustomLayout,
  CustomLayoutError,
  LayoutBox,
  LayoutProblem,
  LayoutShape,
  Problem,
  RefusedLayout,
  Role as LayoutRole,
} from "./generated";

export type {
  BleedEdge,
  BuiltinLayout,
  CustomLayout,
  CustomLayoutError,
  LayoutBox,
  LayoutProblem,
  LayoutRole,
  LayoutShape,
  Problem,
  RefusedLayout,
};

/** The one line a store command's rejection reads as. */
export function customLayoutErrorText(error: CustomLayoutError): string {
  switch (error.kind) {
    case "notFound":
      return "That layout no longer exists.";
    case "emptyName":
      return "A layout needs a name.";
    case "nameTooLong":
      return `A layout name can be at most ${error.max} characters.`;
    case "invalid":
      return error.problems.map((p) => p.message).join(" ");
    case "storage":
      return `Could not save layouts: ${error.message}`;
  }
}

/**
 * Whether a problem kind is a print rule: one that refuses the layout only
 * for books whose size cannot print it, and never refuses a save.
 */
export function isPrintRule(kind: LayoutProblem["kind"]): boolean {
  return kind === "edgeInBleed" || kind === "edgeInGutter" || kind === "mostlyHidden";
}

/** The boxes a problem points at, 0-based, so an editor can mark them. */
export function problemSlots(problem: LayoutProblem): number[] {
  switch (problem.kind) {
    case "noBoxes":
    case "tooManyBoxes":
      return [];
    case "overlap":
      return [problem.slot, problem.other];
    default:
      return [problem.slot];
  }
}
