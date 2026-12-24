<script setup lang="ts">
import { ask } from "@tauri-apps/plugin-dialog";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { EventTiers, PhotoOverrides } from "~/types/features";
import type { LayoutDraft, Screen } from "~/types/navigation";
import type { BookOptions } from "~/types/book";
import { sameSpec, sizeLabel, type PrintSpec } from "~/types/printSpec";
import { shortcutCombo } from "~/types/shortcuts";
import type { AnalysisJob } from "~/composables/useAnalysisJobs";

const {
  projects,
  busy,
  error,
  reload,
  deleteProject,
  restoreProject,
  renameProject,
  setFavourite,
  reveal,
} = useProjects();
const { jobs, find, startJob, jobForProject, onSettled, restoreDrafts, flushDrafts, storageError } =
  useAnalysisJobs();

/** The single source of navigational truth -- see `Screen`. */
const screen = ref<Screen>({ kind: "library" });

const { sidebarOpen, toggleSidebar, openSettings } = useShell();
const toast = useToast();

/** The draft on screen, while the select screen is up. */
const selectedJob = computed(() =>
  screen.value.kind === "select" ? find(screen.value.jobId) : undefined,
);

const newBookOpen = ref(false);
const layoutsScreen = useTemplateRef("layoutsScreen");
const unit = usePrintUnit();

// All paths out of a drawing go through its dirty check, including a
// sidebar item, the Open action on a notification and window close.
function canLeave() {
  return layoutsScreen.value?.canLeave() ?? true;
}

watch(storageError, (message) => {
  if (!message) {
    toast.remove("draft-storage");
    return;
  }
  toast.add({
    id: "draft-storage",
    duration: 0,
    title: "Draft changes may not be saved",
    description: message,
    color: "error",
    actions: [{ label: "Retry", color: "neutral", variant: "outline", onClick: () => void flushDrafts() }],
  });
});

function newBook() {
  newBookOpen.value = true;
}

async function openJob(jobId: number) {
  if (find(jobId) && await canLeave()) screen.value = { kind: "select", jobId };
}

// The draft opens the moment it starts: the contact sheet fills in as the
// analysis streams, and leaving it does not stop the analysis.
function onStart(book: { name: string; folders: string[] }) {
  openJob(startJob(book));
}

async function openBook(id: number) {
  if (!await canLeave()) return;
  screen.value = { kind: "editor", projectId: id };
}

// Deleting asks first (`DeleteBookDialog`), and can still be undone from here.
async function deleteBook(id: number) {
  const name = projects.value.find((project) => project.id === id)?.name ?? "Photobook";
  if (!(await deleteProject(id))) return;
  // The sidebar can delete the book on screen; the editor must not outlive it.
  if (screen.value.kind === "editor" && screen.value.projectId === id) {
    screen.value = { kind: "library" };
  }
  toast.add({
    title: `Deleted “${name}”`,
    icon: "i-lucide-trash-2",
    color: "neutral",
    actions: [
      {
        label: "Undo",
        size: "md",
        color: "neutral",
        variant: "outline",
        onClick: () => void restoreProject(id),
      },
    ],
  });
}

// The library shows `error` in place; anywhere else a failed sidebar action
// would otherwise say nothing.
watch(error, (message) => {
  if (!message || screen.value.kind === "library") return;
  toast.add({ title: "That did not work", description: message, icon: "i-lucide-circle-x", color: "neutral" });
});

/** The open book's name as the list has it, so a sidebar rename shows in the editor too. */
const listedName = computed(() => {
  const current = screen.value;
  if (current.kind !== "editor") return undefined;
  return projects.value.find((project) => project.id === current.projectId)?.name;
});

// A sidebar or editor rename should not revert on Update. Keep a name
// deliberately changed on the draft itself.
watch([projects, () => jobs.value.map((job) => job.id)], ([books]) => {
  for (const job of jobs.value) {
    if (!job.replacing) continue;
    const current = books.find((book) => book.id === job.replacing?.id);
    if (!current) continue;
    if (job.name === job.replacing.name) job.name = current.name;
    job.replacing.name = current.name;
  }
});

function onResized(projectId: number, before: PrintSpec, after: PrintSpec) {
  const job = jobForProject(projectId);
  if (job?.spec && sameSpec(job.spec, before)) job.spec = { ...after };
}

async function toLibrary() {
  if (!await canLeave()) return;
  screen.value = { kind: "library" };
  // A book generated, renamed or exported since we left changed this list.
  void reload();
}

// `usingInput` because a Mac app's ⌘ shortcuts work with focus in a text
// field too; none of these combinations types anything.
defineShortcuts({
  [shortcutCombo("newBook")]: { usingInput: true, handler: newBook },
  [shortcutCombo("sidebar")]: { usingInput: true, handler: toggleSidebar },
  [shortcutCombo("settings")]: { usingInput: true, handler: () => openSettings() },
});

/** The Layouts screen, or its editor on a draft from a book's "New layout…". */
function openLayouts(draft: LayoutDraft | null) {
  if (layoutsScreen.value) {
    void layoutsScreen.value.cancel();
    return;
  }
  screen.value = { kind: "layouts", draft };
}

function onGenerated(projectId: number) {
  screen.value = { kind: "editor", projectId };
  // The sidebar lists every book, so the one just made belongs in it now.
  void reload();
}

// Editing a book's photos twice opens the draft already doing it, rather than
// a second one analysing the same folders.
async function onEditPhotos(payload: {
  projectId: number;
  name: string;
  sourceFolders: string[];
  overrides: PhotoOverrides;
  tiers: EventTiers;
  pages: number;
  spec: PrintSpec | null;
  options: BookOptions | null;
}) {
  const existing = jobForProject(payload.projectId);
  if (existing) {
    const draftSize = existing.spec;
    if (!draftSize && payload.spec) existing.spec = { ...payload.spec };
    if (draftSize && payload.spec && !sameSpec(draftSize, payload.spec)) {
      const useBookSize = await ask(
        `This draft uses ${sizeLabel(draftSize, unit.value)}. Use the book’s current print settings (${sizeLabel(payload.spec, unit.value)}) instead?`,
        { title: "Different print settings", okLabel: "Use book settings", cancelLabel: "Keep draft settings" },
      );
      if (useBookSize) existing.spec = { ...payload.spec };
    }
    openJob(existing.id);
    return;
  }
  openJob(
    startJob({
      name: payload.name,
      folders: payload.sourceFolders,
      replacing: { id: payload.projectId, name: payload.name },
      restoreOverrides: payload.overrides,
      restoreTiers: payload.tiers,
      pages: payload.pages,
      spec: payload.spec,
      options: payload.options ?? undefined,
    }),
  );
}

/** Says a draft finished, unless the user is already looking at it. */
function announce(job: AnalysisJob) {
  if (selectedJob.value?.id === job.id) return;
  toast.add({
    title: job.error ? `“${job.name}” could not be analysed` : `“${job.name}” is ready`,
    description: job.error ? "Open it to try again." : "Its photos are ranked and ready to choose from.",
    icon: job.error ? "i-lucide-triangle-alert" : "i-lucide-circle-check",
    color: "neutral",
    actions: [
      {
        label: "Open",
        size: "md",
        color: "neutral",
        variant: "outline",
        onClick: () => openJob(job.id),
      },
    ],
  });
}

let stopAnnouncing: (() => void) | undefined;
let stopFlushingDrafts: (() => void) | undefined;

onMounted(async () => {
  void reload();
  stopAnnouncing = onSettled(announce);
  void restoreDrafts();
  // Drafts are saved as they change; this waits for the last save to land.
  stopFlushingDrafts = await getCurrentWindow().onCloseRequested(async (event) => {
    if (!await canLeave()) return event.preventDefault();
    await flushDrafts();
    if (storageError.value && !await ask("Some draft changes could not be saved. Close anyway?", {
      title: "Unsaved drafts", kind: "warning", okLabel: "Close anyway", cancelLabel: "Stay",
    })) event.preventDefault();
  });
});

onBeforeUnmount(() => {
  stopAnnouncing?.();
  stopFlushingDrafts?.();
});
</script>

<template>
  <div class="flex h-screen bg-default text-default">
    <AppSidebar
      v-show="sidebarOpen"
      :projects
      :screen
      :drafts="jobs"
      @new="newBook"
      @library="toLibrary"
      @layouts="openLayouts(null)"
      @open="openBook"
      :busy
      @open-draft="openJob"
      @favourite="setFavourite"
      @rename="renameProject"
      @delete="deleteBook"
      @reveal="reveal"
    />
    <div class="flex min-w-0 flex-1 flex-col">
      <!--
        The `:key` on each screen is load-bearing: remounting is what makes
        re-entering one for a different draft or book start from that one.
      -->
      <ProjectLibrary
        v-if="screen.kind === 'library'"
        :projects
        :busy
        :error
        @new="newBook"
        @reload="reload"
        @open="openBook"
        @rename="renameProject"
        @delete="deleteBook"
        @favourite="setFavourite"
        @reveal="reveal"
      />
      <LazySelectPhotos
        v-else-if="selectedJob"
        :key="selectedJob.id"
        :job="selectedJob"
        @generated="onGenerated"
        @discarded="toLibrary"
      />
      <LayoutsScreen
        ref="layoutsScreen"
        v-else-if="screen.kind === 'layouts'"
        :key="screen.draft ? `draft-${screen.draft.projectId}` : 'layouts'"
        :draft="screen.draft"
        @back="screen = { kind: 'editor', projectId: $event }"
      />
      <LazyBookEditor
        v-else-if="screen.kind === 'editor'"
        :key="screen.projectId"
        :project-id="screen.projectId"
        :listed-name
        @edit-photos="onEditPhotos"
        @renamed="reload"
        @resized="onResized"
        @new-layout="openLayouts"
        @open-layouts="openLayouts(null)"
      />
    </div>
    <SettingsModal />
    <NewBookDialog v-model:open="newBookOpen" @start="onStart" />
  </div>
</template>
