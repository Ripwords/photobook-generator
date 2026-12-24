<script setup lang="ts">
import {
  exportOutcome,
  folderListLabel,
  folderNotice,
  projectDetailLabel,
  revealTarget,
  selectionLabel,
  summarizeExport,
} from "~/types/book";
import type { EventTiers, PhotoOverrides } from "~/types/features";
import type { BookOptions } from "~/types/book";
import { sameSpec, sizeLabel, type PrintSpec } from "~/types/printSpec";
import {
  canStep,
  stepLabel,
  toSpreads,
  type BookEdit,
  type HistoryStep,
  type PreviewGeometry,
  type PreviewPage,
} from "~/types/preview";
import { shortcutCombo, shortcutKbds } from "~/types/shortcuts";
import { doneToast } from "~/types/photoDrag";
import type { LayoutShape } from "~/types/customLayouts";
import { nextLayoutName, shapeFromPages } from "~/types/layoutEditor";
import type { LayoutDraft } from "~/types/navigation";

const { projectId, listedName } = defineProps<{
  projectId: number;
  /** The name the book list has, which a rename from the sidebar changes. */
  listedName?: string;
}>();

const emit = defineEmits<{
  /** The name changed, so any list showing it is stale. */
  renamed: [];
  resized: [projectId: number, before: PrintSpec, after: PrintSpec];
  /** "New layout…" from a page's layout menu: draw this on the Layouts screen. */
  newLayout: [draft: LayoutDraft];
  /** The Layouts screen, from the toast after "Save as layout…". */
  openLayouts: [];
  /**
   * The user wants this project's photo selection back on the contact sheet.
   * Re-analyse its folders, then restore these decisions.
   */
  editPhotos: [
    payload: {
      projectId: number;
      name: string;
      sourceFolders: string[];
      overrides: PhotoOverrides;
      tiers: EventTiers;
      pages: number;
      /** Its print size, so generating it again keeps the book it was. */
      spec: PrintSpec | null;
      /** Its options, for the same reason. */
      options: BookOptions | null;
    },
  ];
}>();

const {
  activeProject,
  exportResult,
  folderCheck,
  history,
  layout,
  progress,
  outputDir,
  busy,
  error,
  openProject,
  renameProject,
  pickOutputDir,
  exportBook,
  editBook,
  stepBook,
  refreshLayout,
  reveal,
} = useBook();

// Keep the desk wide until chat is requested. Remember the panel choice
// across books, but keep each conversation scoped to its own editor.
const chatOpen = useState("editor-chat-open", () => false);
const chatMounted = ref(chatOpen.value);
watch(chatOpen, (open) => {
  if (open) chatMounted.value = true;
});
const preview = useTemplateRef("preview");
/** The export sheet: output folder, the export itself, and pre-flight's report. */
const exportOpen = ref(false);
function openExport() {
  if (!layout.value || busy.value || sendOpen.value || printSizeOpen.value) return;
  // An earlier edit error belongs to the editor, not the export sheet.
  error.value = null;
  exportOpen.value = true;
}
/** The Send to Pixajoy dialog. */
const sendOpen = ref(false);
/** The Print size panel. Beside the book, not over it, so the guides it proposes show live. */
const printSizeOpen = ref(false);
/** The guides the panel's typed numbers would draw, while it is open. */
const proposedGeometry = ref<PreviewGeometry | null>(null);
const unit = usePrintUnit();

async function changePrintSize(spec: PrintSpec) {
  await editBook({ kind: "setPrintSpec", spec });
  if (!error.value) printSizeOpen.value = false;
  else toast.add({ title: "Could not change print size", description: error.value, color: "error" });
}

/** Whether a drag moves photo boxes rather than crops -- see `BookPreview`. */
const editSlots = ref(false);

const { openSettings } = useShell();

/**
 * Undo or redo, if it can run -- the buttons and the shortcuts both come here.
 *
 * They used to decide separately and the shortcut forgot `busy`, so holding
 * Cmd-Z through a save sent overlapping `step_book` calls and the book left on
 * screen was whichever reply landed last rather than where the cursor finished.
 */
function step(which: HistoryStep) {
  if (canStep(which, history.value, busy.value)) void stepBook(which);
}

const toast = useToast();
let editToast: string | number | undefined;
function clearEditToast() {
  if (editToast !== undefined) toast.remove(editToast);
  editToast = undefined;
}
watch(layout, (after, before) => {
  clearEditToast();
  if (before && after && !sameSpec(before.spec, after.spec)) {
    emit("resized", projectId, before.spec, after.spec);
  }
});
onBeforeUnmount(clearEditToast);

/**
 * "Save as layout…": the opening's boxes, waiting for a name. Saved to the
 * global library, then the book is drawn again so its menus list it.
 */
const customLayouts = useCustomLayouts();
const savingShape = ref<LayoutShape | null>(null);
const saveLayoutOpen = ref(false);
const saveLayoutName = ref("");

async function onSaveLayout(pages: PreviewPage[]) {
  savingShape.value = shapeFromPages(pages);
  await customLayouts.refresh().catch(() => undefined);
  saveLayoutName.value = nextLayoutName(customLayouts.layouts.value.map((l) => l.name));
  saveLayoutOpen.value = true;
}

async function saveLayout(name: string) {
  const shape = savingShape.value;
  if (!shape) return;
  const made = await customLayouts.create(name, shape);
  if (!made.ok) {
    toast.add({ title: "The layout was not saved", description: made.message, icon: "i-lucide-circle-x", color: "error" });
    return;
  }
  await refreshLayout();
  toast.add({
    title: `Saved “${made.value.name}”`,
    description: "Every book's layout menu offers it for the same number of photos.",
    icon: "i-lucide-check",
    color: "neutral",
    actions: [{ label: "Open Layouts", color: "neutral", variant: "outline", onClick: () => emit("openLayouts") }],
  });
}

async function onNewLayout(shape: LayoutShape) {
  await customLayouts.refresh().catch(() => undefined);
  emit("newLayout", { name: nextLayoutName(customLayouts.layouts.value.map((l) => l.name)), shape, projectId });
}

/**
 * Every edit from the book, with what happened said beside the book rather
 * than only in the banner at the top of the desk, which is out of view when
 * the photo dropped was twenty spreads down. A photo that moved gets a toast
 * naming it, with Undo; a refusal gets one with the reason.
 */
async function onEdit(edit: BookEdit) {
  const before = layout.value;
  await editBook(edit);
  if (error.value) {
    toast.add({
      id: "edit-refused",
      title: "That change was not made",
      description: error.value,
      icon: "i-lucide-circle-x",
      color: "error",
    });
    return;
  }
  const done = doneToast(edit, (opening) => {
    const label = before ? toSpreads(before.pages)[opening]?.label : undefined;
    return label ? label.charAt(0).toLowerCase() + label.slice(1) : "the book";
  });
  if (done && layout.value !== before) {
    const changed = layout.value;
    editToast = toast.add({
      title: done,
      icon: "i-lucide-check",
      color: "neutral",
      actions: [{
        label: "Undo",
        color: "neutral",
        variant: "outline",
        onClick: () => {
          if (layout.value === changed) step("undo");
        },
      }],
    }).id;
  }
}

defineShortcuts({
  // No `usingInput` on these two, unlike the others: while the caret is in
  // the chat box or the rename field, Cmd-Z belongs to the text being
  // typed. Undoing a crop out from under someone mid-sentence is the worst
  // possible reading of the key.
  [shortcutCombo("undo")]: () => step("undo"),
  [shortcutCombo("redo")]: () => step("redo"),
  [shortcutCombo("chat")]: { usingInput: true, handler: () => (chatOpen.value = !chatOpen.value) },
  [shortcutCombo("export")]: {
    usingInput: true,
    handler: openExport,
  },
});

/** How many printed pages come out white -- see `BookPreviewPage`. */
const blankPages = computed(
  () => layout.value?.pages.filter((page) => page.blank).length ?? 0,
);

const counts = computed(() => (exportResult.value ? summarizeExport(exportResult.value) : null));
const outcome = computed(() => (exportResult.value ? exportOutcome(exportResult.value) : null));
const revealPath = computed(() => (exportResult.value ? revealTarget(exportResult.value) : null));
const exportPercent = computed(() =>
  progress.value.total > 0
    ? Math.round((progress.value.completed / progress.value.total) * 100)
    : 0,
);

/**
 * True only while a change to the BOOK is being written.
 *
 * `useBook.busy` covers every command this screen sends, so reading it raw
 * would announce "Saving…" while the project is still being opened and again
 * for the whole length of an export, beside the export's own progress bar.
 * Neither is a save, and a status line that cries save at the wrong moments
 * is worth less than no status line.
 */
const exporting = ref(false);
const exportsThisVisit = ref(0);
const exportSummary = computed(() => {
  if (!activeProject.value || !layout.value) return "";
  return projectDetailLabel({
    ...activeProject.value,
    pageCount: layout.value.pageCount,
    photoCount: layout.value.placedPhotos,
  }, exportsThisVisit.value);
});
const saving = computed(() => !!layout.value && busy.value && !exporting.value);

async function runExport() {
  exporting.value = true;
  try {
    await exportBook();
    if (exportResult.value?.written.length) exportsThisVisit.value += 1;
  } finally {
    exporting.value = false;
  }
}

const folderLabel = computed(() =>
  activeProject.value ? folderListLabel(activeProject.value.sourceFolders) : null,
);
const folderTitle = computed(() => activeProject.value?.sourceFolders.join("\n") ?? null);

/**
 * The decisions this project was generated with, or `null`. Shown so they are
 * visible at all -- returning them over the wire and rendering nothing is the
 * same "persisted but unreachable" defect this screen exists to fix.
 */
const restoredSelection = computed(() =>
  activeProject.value ? selectionLabel(activeProject.value) : null,
);

const renaming = ref(false);
const draftName = ref("");

function startRenaming() {
  draftName.value = activeProject.value?.name ?? "";
  renaming.value = true;
}

function cancelRenaming() {
  renaming.value = false;
  // Reset the draft, not just the flag. Hiding the field blurs it, and that
  // blur commits -- leaving the abandoned text here would save the very edit
  // Escape was pressed to throw away.
  draftName.value = activeProject.value?.name ?? "";
}

function commitRenaming() {
  const project = activeProject.value;
  renaming.value = false;
  if (!project) return;
  const trimmed = draftName.value.trim();
  // No-op renames (empty, or unchanged) are silently dropped rather than
  // round-tripped through Rust -- an empty name would be rejected there
  // anyway, and re-sending the same name just to bump `updated_at` would
  // reorder the library for nothing the user asked for.
  if (!trimmed || trimmed === project.name) return;
  void renameProject(project.id, trimmed).then(() => emit("renamed"));
}

watch(
  () => listedName,
  (name) => {
    const project = activeProject.value;
    if (name && project && project.name !== name && !renaming.value) {
      activeProject.value = { ...project, name };
    }
  },
);

/**
 * The folder notice, once. Dismissing it is per visit to this book, not
 * saved: the photos really are missing from the book until Edit photos is
 * run, so the notice earns its place again next time the book is opened.
 */
const folderNoticeDismissed = ref(false);
const notice = computed(() =>
  folderNoticeDismissed.value ? null : folderNotice(folderCheck.value),
);

function requestEditPhotos() {
  const project = activeProject.value;
  if (!project) return;
  emit("editPhotos", {
    projectId: project.id,
    name: project.name,
    sourceFolders: project.sourceFolders,
    overrides: project.overrides,
    tiers: project.tiers,
    pages: project.pageCount,
    spec: layout.value?.spec ?? null,
    options: layout.value?.options ?? null,
  });
}

onMounted(() => {
  void openProject(projectId);
});
</script>

<template>
  <AppHeader
    :title="activeProject?.name ?? 'Loading…'"
    :subtitle="renaming ? null : folderLabel"
    :subtitle-title="folderTitle"
    compact-subtitle
  >
    <!-- The book's name, renamed in place. -->
    <template #title>
      <UInput
        v-if="activeProject && renaming"
        v-model="draftName"
        autofocus
        :disabled="busy"
        aria-label="Photobook name"
        class="w-72"
        @keyup.enter="commitRenaming"
        @keyup.escape="cancelRenaming"
        @blur="commitRenaming"
      />
      <div v-else class="flex min-w-0 items-center gap-0.5">
        <h1 :title="activeProject?.name" class="truncate text-sm font-semibold text-highlighted">
          {{ activeProject?.name ?? "Loading…" }}
        </h1>
        <UTooltip v-if="activeProject" text="Rename">
          <UButton
            icon="i-lucide-pencil"
            color="neutral"
            variant="ghost"
            :disabled="busy"
            aria-label="Rename this photobook"
            @click="startRenaming"
          />
        </UTooltip>
      </div>
    </template>

    <!--
      Undo and Redo, beside the "saved" indicator they exist because of:
      every edit here is written to disk as it is made, so there is no
      unsaved copy to abandon and stepping back is the only way out of a
      change. The timeline lives in SQLite with the book, so it is still
      there tomorrow.
    -->
    <UFieldGroup v-if="activeProject">
      <UTooltip :text="stepLabel('undo', history)" :kbds="shortcutKbds('undo')">
        <UButton
          icon="i-lucide-undo-2"
          color="neutral"
          variant="ghost"
          :disabled="!canStep('undo', history, busy)"
          :aria-label="stepLabel('undo', history)"
          @click="step('undo')"
        />
      </UTooltip>
      <UTooltip :text="stepLabel('redo', history)" :kbds="shortcutKbds('redo')">
        <UButton
          icon="i-lucide-redo-2"
          color="neutral"
          variant="ghost"
          :disabled="!canStep('redo', history, busy)"
          :aria-label="stepLabel('redo', history)"
          @click="step('redo')"
        />
      </UTooltip>
    </UFieldGroup>

    <!--
      Quiet when all is well: a check whose tooltip says why there is no Save
      button. Words appear only while a write is in flight.
    -->
    <UTooltip
      v-if="layout && !error"
      :text="saving ? 'Saving changes…' : 'All changes saved on this Mac.'"
    >
      <span
        class="flex h-8 items-center gap-1.5 px-1 text-sm text-muted"
        :aria-label="saving ? 'Saving' : 'All changes saved'"
        role="status"
      >
        <!--
          Keyed by name: Nuxt Icon's CSS mode, reused across a name change,
          writes the new name's rule with the old icon's image, and the check
          came out as a spinner.
        -->
        <UIcon
          :key="saving ? 'saving' : 'saved'"
          :name="saving ? 'i-lucide-loader-circle' : 'i-lucide-check'"
          class="size-4 shrink-0"
          :class="saving && 'animate-spin'"
        />
        <span v-if="saving">Saving…</span>
      </span>
    </UTooltip>

    <USeparator v-if="activeProject" orientation="vertical" class="mx-1.5 h-5" />

    <!--
      Always offered, not gated on the project carrying overrides: re-opening
      a saved book is deliberately done without re-running Vision, so this is
      the only path back to its photos, and a book generated with no overrides
      needs it just as much as one that has them. It re-analyses the project's
      own folders. Every photo the book already holds is a features-cache hit,
      so that part costs nothing; a photo added to the folder since is new work
      and does run Vision, which is what the folder notice warns about.
    -->
    <UTooltip text="Back to the contact sheet, with this book's choices">
      <UButton
        icon="i-lucide-images"
        color="neutral"
        variant="ghost"
        :disabled="busy || !layout"
        @click="requestEditPhotos"
      >
        Edit photos
      </UButton>
    </UTooltip>

    <UTooltip text="Write the print files" :kbds="shortcutKbds('export')">
      <UButton
        icon="i-lucide-download"
        color="primary"
        :disabled="!layout || busy"
        @click="openExport"
      >
        Export
      </UButton>
    </UTooltip>

    <UTooltip text="Create a project in your Pixajoy account from this book">
      <UButton
        icon="i-lucide-send"
        color="neutral"
        variant="outline"
        :disabled="!layout || busy"
        @click="sendOpen = true"
      >
        Send to Pixajoy
      </UButton>
    </UTooltip>

    <USeparator orientation="vertical" class="mx-1.5 h-5" />

    <UTooltip :text="chatOpen ? 'Hide the chat' : 'Show the chat'" :kbds="shortcutKbds('chat')">
      <UButton
        icon="i-lucide-message-square"
        color="neutral"
        variant="ghost"
        :aria-label="chatOpen ? 'Hide the chat' : 'Show the chat'"
        :aria-pressed="chatOpen"
        @click="chatOpen = !chatOpen"
      >
        Chat
      </UButton>
    </UTooltip>
  </AppHeader>

  <div class="flex min-h-0 flex-1">
    <div class="flex min-w-0 flex-1 flex-col">
      <!--
        The desk the book lies on: a toned surface, so the white pages read as
        paper and the controls around them recede.
      -->
      <main data-desk class="min-h-0 flex-1 overflow-y-auto bg-desk">
        <div v-if="!layout" class="mx-auto max-w-[1400px] space-y-6 p-6">
          <UAlert
            v-if="error"
            icon="i-lucide-triangle-alert"
            color="error"
            variant="subtle"
            title="Could not open this book"
            :actions="[{ label: 'Try again', color: 'neutral', variant: 'outline', onClick: () => openProject(projectId) }]"
            :description="error"
            :ui="{ description: 'break-words' }"
          />
          <!-- 2.518:1 is Pixajoy's spread, a placeholder: no layout, so no spec, has loaded yet. -->
          <template v-else>
            <USkeleton v-for="n in 3" :key="n" class="aspect-[2.518] w-full" />
          </template>
        </div>

        <UAlert
          v-if="layout && error && !exportOpen"
          icon="i-lucide-triangle-alert"
          color="error"
          variant="subtle"
          title="Something went wrong"
          :description="error"
          :ui="{ description: 'break-words' }"
          class="mx-auto mt-6 max-w-[1352px]"
        />

        <!--
          What the folders have gained since the book was generated. Opening a
          book resolves its photos by hash and never walks the disk, so without
          this the only way to notice is to run Edit photos on spec.
        -->
        <UAlert
          v-if="layout && notice"
          icon="i-lucide-folder-plus"
          color="neutral"
          variant="subtle"
          :title="notice.title"
          :description="notice.description"
          class="mx-auto mt-6 max-w-[1352px]"
          :actions="[{ label: 'Edit photos', color: 'neutral', variant: 'outline', onClick: requestEditPhotos }]"
          close
          @update:open="folderNoticeDismissed = true"
        />

        <!--
          The book itself, spread by spread, as it will print, with the
          spread-level controls: regenerate, reject, change layout, lock, shuffle,
          and swapping two photos. Every control sends one `edit_book` and shows
          what came back -- `useBook.editBook`.
        -->
        <BookPreview
          ref="preview"
          v-if="layout"
          v-model:edit-slots="editSlots"
          :layout
          :busy
          :geometry="printSizeOpen ? proposedGeometry : null"
          @edit="onEdit"
          @save-layout="onSaveLayout"
          @new-layout="onNewLayout"
        />
      </main>

      <!-- What the book holds, and what is wrong with it, if anything. -->
      <footer
        v-if="layout"
        class="flex min-h-9 shrink-0 flex-wrap items-center gap-x-4 gap-y-1 border-t border-default bg-default px-4 py-1.5 text-sm whitespace-nowrap text-muted tabular-nums"
      >
        <button
          type="button"
          class="-mx-1 rounded-sm px-1 text-default hover:bg-elevated focus-visible:outline-2 focus-visible:outline-primary"
          title="Change the print size"
          @click="printSizeOpen = true"
        >
          {{ sizeLabel(layout.spec, unit) }}
        </button>
        <span><span class="text-default">{{ layout.pageCount }}</span> pages</span>
        <span><span class="text-default">{{ layout.placedPhotos }}</span> photos placed</span>
        <!--
          Problems only, and only when there is one: a blank page or a photo
          left out is something to act on, so it reads as a warning.
          (What a drag does lives in the mode toggle's tooltip.)
        -->
        <button
          v-if="blankPages > 0"
          type="button"
          class="flex items-center gap-1.5 rounded-sm text-toned underline-offset-4 hover:underline focus-visible:outline-2"
          title="Jump to the first blank page"
          @click="preview?.showBlankPage()"
        >
          <UIcon name="i-lucide-triangle-alert" class="size-4 shrink-0" />
          {{ blankPages }} {{ blankPages === 1 ? "page prints" : "pages print" }} blank
        </button>
        <button
          v-if="layout.droppedPhotos > 0"
          type="button"
          class="flex items-center gap-1.5 rounded-sm text-toned underline-offset-4 hover:underline focus-visible:outline-2"
          title="Show photos left out of the book"
          @click="preview?.showLeftOut()"
        >
          <UIcon name="i-lucide-images" class="size-4 shrink-0" />
          {{ layout.droppedPhotos }} left out
        </button>
      </footer>
    </div>

    <!--
      Kept mounted while folded away, so closing the panel does not throw away
      the conversation or a proposal still waiting for an answer.
    -->
    <aside
      v-show="chatOpen"
      class="w-96 shrink-0 border-l border-default bg-default"
      aria-label="Chat about this book"
    >
      <LazyBookChat
        v-if="chatMounted"
        :project-id="projectId"
        :layout
        @book-changed="refreshLayout"
        @open-keys="openSettings('keys')"
      />
    </aside>
  </div>

  <LayoutNameDialog
    v-model:open="saveLayoutOpen"
    :name="saveLayoutName"
    title="Save as layout"
    action="Save layout"
    @save="saveLayout"
  />

  <SendToPixajoyDialog v-if="activeProject" :key="projectId" v-model:open="sendOpen" :project-id />

  <USlideover
    v-model:open="exportOpen"
    title="Export"
    description="Save each cropped photo as a separate print-ready file. We’ll check the book before writing any files."
    :ui="{ content: 'max-w-md' }"
  >
    <template #body>
      <div v-if="activeProject" class="space-y-6">
        <section class="space-y-1">
          <p v-if="layout" class="text-sm text-toned tabular-nums">
            {{ exportSummary }} · {{ sizeLabel(layout.spec, unit) }}
          </p>
          <p v-if="blankPages" class="flex items-center gap-2 text-sm font-medium text-toned">
            <UIcon name="i-lucide-triangle-alert" class="size-4 shrink-0" />
            {{ blankPages }} {{ blankPages === 1 ? "page prints" : "pages print" }} blank
          </p>
          <p v-if="restoredSelection" class="flex items-center gap-1.5 text-sm text-muted">
            <UIcon name="i-lucide-hand" class="size-3 shrink-0" />
            <span>{{ restoredSelection }}</span>
          </p>
        </section>

        <section class="space-y-2" aria-labelledby="export-folder">
          <h3 id="export-folder" class="text-sm font-medium text-highlighted">Output folder</h3>
          <div class="flex items-center gap-2 rounded-md border border-default px-3 py-2">
            <UIcon name="i-lucide-folder" class="size-4 shrink-0 text-muted" />
            <p v-if="outputDir" class="min-w-0 flex-1 text-sm break-all" :title="outputDir">
              {{ outputDir }}
            </p>
            <p v-else class="min-w-0 flex-1 text-sm text-muted">
              Choose where the print files should be written.
            </p>
            <UButton
              color="neutral"
              variant="outline"
              :disabled="busy"
              @click="pickOutputDir"
            >
              {{ outputDir ? "Change…" : "Choose output folder" }}
            </UButton>
          </div>
        </section>

        <UButton
          icon="i-lucide-download"
          color="primary"
          block
          :loading="exporting"
          :disabled="busy || !outputDir"
          @click="runExport"
        >
          Export
        </UButton>

        <UAlert
          v-if="error"
          role="alert"
          title="Something went wrong"
          :description="error"
          color="error"
          variant="subtle"
          icon="i-lucide-triangle-alert"
          :ui="{ description: 'break-words' }"
        />
        <p v-if="exporting && !progress.running" role="status" class="text-sm text-muted">
          Checking the book and output folder…
        </p>
        <div v-if="progress.running" class="space-y-2">
          <UProgress color="primary" size="sm" :model-value="progress.completed" :max="progress.total" />
          <p class="text-sm text-muted tabular-nums">
            <span class="text-default">{{ progress.completed }}</span> of
            <span class="text-default">{{ progress.total }}</span> photos exported
            ({{ exportPercent }}%)
          </p>
        </div>

        <!--
          Pre-flight. Blocks and Warns are rendered as two separate lists from
          two separate arrays, never one filtered list: they are not the same
          kind of thing, and the difference between them is whether any file was
          written at all.
        -->
        <div v-if="exportResult && counts" class="space-y-4 border-t border-default pt-6">
          <UAlert
            v-if="outcome === 'blocked'"
            icon="i-lucide-octagon-x"
            color="error"
            variant="subtle"
            title="Nothing was exported"
            description="Pre-flight found problems that would print badly. No files were written; fix these and export again."
          />
          <!--
            `blocked: false` with nothing written is an export where every single
            item failed. It is not a success and must not be dressed as one.
          -->
          <UAlert
            v-else-if="outcome === 'failed'"
            icon="i-lucide-triangle-alert"
            color="error"
            variant="subtle"
            title="No files could be written"
            description="Pre-flight passed, but every photo failed to export. The reasons are listed below."
          />
          <UAlert
            v-else
            :icon="outcome === 'partial' ? 'i-lucide-triangle-alert' : 'i-lucide-check'"
            :color="outcome === 'partial' ? 'warning' : 'success'"
            variant="subtle"
            :title="`${counts.writtenCount} ${counts.writtenCount === 1 ? 'file' : 'files'} written${counts.failedCount ? ', ' + counts.failedCount + ' failed' : ''}`"
            :description="
              exportResult.manifestError
                ? `Format: ${exportResult.format}. The files are there, but manifest.json could not be written: ${exportResult.manifestError}`
                : `Format: ${exportResult.format}. A manifest of what went where is in the same folder.`
            "
            :ui="{ title: 'break-words text-highlighted', description: 'break-words text-toned' }"
            orientation="vertical"
            :actions="[
              {
                label: 'Reveal in Finder',
                icon: 'i-lucide-folder-open',
                color: 'neutral',
                variant: 'outline',
                onClick: () => revealPath && reveal(revealPath),
              },
            ]"
          />

          <PreflightFindings :blocking="exportResult.blocking" :warnings="exportResult.warnings" />

          <div v-if="counts.failedCount > 0" class="space-y-2">
            <h4 class="text-sm font-medium text-highlighted">
              Failed to write ({{ counts.failedCount }})
            </h4>
            <ul class="space-y-1 text-sm text-muted">
              <li
                v-for="failure in exportResult.failures"
                :key="failure.filename"
                class="break-words"
              >
                <span class="font-mono text-default">{{ failure.filename }}</span>
                {{ failure.message }}
              </li>
            </ul>
          </div>
        </div>
      </div>
    </template>
  </USlideover>

  <USlideover
    v-model:open="printSizeOpen"
    title="Print size"
    :overlay="false"
    :ui="{ content: 'max-w-sm' }"
  >
    <template #body>
      <PrintSizePanel
        v-if="layout"
        :spec="layout.spec"
        :project-id="projectId"
        :busy
        @apply="changePrintSize"
        @preview="proposedGeometry = $event"
      />
    </template>
  </USlideover>
</template>
