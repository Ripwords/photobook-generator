<script setup lang="ts">
import type { ProjectListItem } from "~/types/book";
import { LIBRARY_SORTS, libraryView, type LibrarySort } from "~/types/library";
import { shortcutKbds } from "~/types/shortcuts";

const { projects, busy = false, error = null } = defineProps<{
  projects: ProjectListItem[];
  /** Disables every book's actions while a delete/rename is already in flight. */
  busy?: boolean;
  error?: string | null;
}>();

const emit = defineEmits<{
  new: [];
  reload: [];
  open: [id: number];
  rename: [id: number, name: string];
  delete: [id: number];
  favourite: [id: number, favourite: boolean];
  reveal: [path: string];
}>();

const { sidebarOpen } = useShell();
const query = ref("");
const sort = useState<LibrarySort>("library-sort", () => "updated");
const view = useState<"grid" | "list">("library-view", () => "grid");

const shown = computed(() => libraryView(projects, query.value, sort.value));
const countLabel = computed(() =>
  projects.length === 1 ? "1 photobook" : `${projects.length} photobooks`,
);

const steps = [
  {
    title: "Name it and choose folders",
    text: "Every photo in them and their subfolders is analysed on this Mac, in the background.",
  },
  {
    title: "Review the contact sheet",
    text: "The best of each event is picked for you. Include or leave out any photo.",
  },
  {
    title: "Generate and export",
    text: "Adjust the spreads, then export print-ready files for Pixajoy.",
  },
];
</script>

<template>
  <AppHeader title="Library" :subtitle="projects.length > 0 ? countLabel : null">
    <template v-if="projects.length > 0">
      <UInput
        v-model="query"
        icon="i-lucide-search"
        placeholder="Search by name or folder"
        aria-label="Search photobooks by name or folder"
        class="w-56"
      />
      <USelect
        v-model="sort"
        :items="LIBRARY_SORTS"
        value-key="value"
        aria-label="Sort by"
        class="w-36"
      />
      <UFieldGroup>
        <UTooltip text="Covers">
          <UButton
            icon="i-lucide-layout-grid"
            color="neutral"
            :variant="view === 'grid' ? 'soft' : 'outline'"
            aria-label="Show as covers"
            :aria-pressed="view === 'grid'"
            @click="view = 'grid'"
          />
        </UTooltip>
        <UTooltip text="List">
          <UButton
            icon="i-lucide-list"
            color="neutral"
            :variant="view === 'list' ? 'soft' : 'outline'"
            aria-label="Show as a list"
            :aria-pressed="view === 'list'"
            @click="view = 'list'"
          />
        </UTooltip>
      </UFieldGroup>
      <UButton v-if="!sidebarOpen" icon="i-lucide-plus" @click="emit('new')">New photobook</UButton>
    </template>
  </AppHeader>

  <main class="flex-1 overflow-y-auto">
    <div class="mx-auto max-w-6xl space-y-6 p-6">
      <UAlert
        v-if="error"
        color="error"
        variant="subtle"
        icon="i-lucide-triangle-alert"
        title="Something went wrong"
        :description="error"
        :actions="[{ label: 'Reload library', color: 'neutral', variant: 'outline', onClick: () => emit('reload') }]"
        :ui="{ description: 'break-words' }"
      />

      <section
        v-if="busy && projects.length === 0"
        role="status"
        class="grid grid-cols-3 gap-6"
      >
        <span class="sr-only">Loading photobooks…</span>
        <USkeleton v-for="n in 3" :key="n" class="aspect-[1.28] rounded-lg" />
      </section>
      <section
        v-else-if="projects.length === 0 && !error"
        class="mx-auto mt-10 max-w-2xl space-y-8 rounded-lg border border-default p-10"
        aria-labelledby="first-book"
      >
        <div class="space-y-3">
          <h2 id="first-book" class="text-xl font-semibold text-highlighted">
            Create your first photobook
          </h2>
          <p class="max-w-prose text-sm text-muted">
            Choose a folder of photos to get started. PhotobookGen groups your photos by event
            and suggests which ones to print. You can change every pick before you generate the book.
          </p>
          <div class="flex items-center gap-3 pt-2">
            <UButton icon="i-lucide-plus" color="primary" @click="emit('new')">
              New photobook
            </UButton>
            <span class="flex items-center gap-1 text-sm text-muted">
              or press
              <UKbd v-for="key in shortcutKbds('newBook')" :key :value="key" />
            </span>
          </div>
        </div>
        <ol class="grid gap-6 border-t border-default pt-8 sm:grid-cols-3">
          <li v-for="(step, i) in steps" :key="step.title" class="space-y-2">
            <div class="flex items-start gap-2 text-sm font-medium text-highlighted">
              <span
                class="flex size-5 shrink-0 items-center justify-center rounded-full bg-inverted text-sm text-inverted tabular-nums"
              >
                {{ i + 1 }}
              </span>
              {{ step.title }}
            </div>
            <p class="text-sm text-muted">{{ step.text }}</p>
          </li>
        </ol>
      </section>

      <UEmpty
        v-else-if="shown.length === 0 && !error"
        icon="i-lucide-search-x"
        title="No photobooks match"
        :description="`Nothing is named “${query.trim()}” or made from a folder by that name.`"
        :actions="[
          {
            label: 'Clear search',
            color: 'neutral',
            variant: 'outline',
            onClick: () => (query = ''),
          },
        ]"
        class="mt-16"
      />

      <ul
        v-else
        :class="
          view === 'grid'
            ? 'grid grid-cols-[repeat(auto-fill,minmax(220px,1fr))] gap-x-6 gap-y-8'
            : 'divide-y divide-default'
        "
      >
        <ProjectItem
          v-for="project in shown"
          :key="project.id"
          :project
          :view
          :busy
          @open="emit('open', $event)"
          @rename="(id, name) => emit('rename', id, name)"
          @delete="emit('delete', $event)"
          @favourite="(id, favourite) => emit('favourite', id, favourite)"
          @reveal="emit('reveal', $event)"
        />
      </ul>
    </div>
  </main>
</template>
