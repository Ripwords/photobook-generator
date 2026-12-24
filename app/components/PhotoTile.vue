<script setup lang="ts">
import { convertFileSrc } from "@tauri-apps/api/core";
import {
  isRanked,
  toggledOverride,
  type AnalyzedPhoto,
  type PartialAnalyzedPhoto,
  type PhotoOverride,
} from "~/types/features";

const {
  photo,
  burstSize = 1,
  isHero = false,
  override = "auto",
  isKept = true,
} = defineProps<{
  photo: AnalyzedPhoto | PartialAnalyzedPhoto;
  /** How many near-duplicate frames this photo was picked from. 1 means no burst. */
  burstSize?: number;
  /** The single top-ranked photo in its event group. Outlined, and badged with a star. */
  isHero?: boolean;
  /**
   * The user's own decision about this photo. Display only -- this component
   * decides nothing about whether the photo survives; it emits the decision
   * and Rust sends back the verdict (see `usePhotoOverrides`).
   */
  override?: PhotoOverride;
  /**
   * Whether this photo is placed in the book -- computed by the caller
   * (`isPlaced`), never re-derived here. Once a recommendation exists this is
   * membership in the chosen length's `selectedPaths`, not the raw cull
   * verdict; before one exists it falls back to `AnalyzedPhoto.kept`. Drives
   * nothing but the tile's appearance.
   */
  isKept?: boolean;
}>();

const emit = defineEmits<{ setOverride: [state: PhotoOverride] }>();

/**
 * Pressing the state a photo is already in returns it to "auto", so both
 * buttons are toggles and there is always a way back to letting the engine
 * decide.
 */
function press(state: Exclude<PhotoOverride, "auto">) {
  emit("setOverride", toggledOverride(override, state));
}

/**
 * A photo the book will not place is dimmed rather than hidden: it has to
 * stay on screen for the user to be able to ask for it back, which is the
 * whole point of the include control.
 */
const dimmed = computed(() => !isKept);
const filename = computed(() => photo.path.split("/").at(-1) ?? photo.path);

const src = computed(() => (photo.thumbnailPath ? convertFileSrc(photo.thumbnailPath) : null));
// While a photo is still streaming in, it has no aesthetic/sharpness
// percentile yet -- those are whole-set derivations that only exist once
// every photo in the folder has been analyzed (see `AnalysisEvent` in
// commands.rs). Rendering a provisional value here that later jumps under
// the viewer is exactly what the design review ruled out; omitting the
// badges entirely until `ranked` is honest about the tile's real state.
const ranked = computed(() => isRanked(photo));
// Narrowed accessors rather than reading `photo.aestheticPct` directly in
// the template: `photo`'s type is a union, and this keeps the "only exists
// once ranked" contract enforced by the type checker instead of by
// convention.
const aestheticPct = computed(() => (isRanked(photo) ? photo.aestheticPct : null));
const sharpnessPct = computed(() => (isRanked(photo) ? photo.sharpnessPct : null));
</script>

<template>
  <figure
    :aria-label="filename"
    class="group relative aspect-square overflow-hidden rounded-lg bg-elevated"
    :class="isHero ? 'ring-2 ring-inverted ring-offset-2 ring-offset-(--ui-bg)' : 'ring ring-default'"
  >
    <img
      v-if="src"
      :src="src"
      :alt="filename"
      loading="lazy"
      width="400"
      height="400"
      class="size-full object-cover transition"
      :class="dimmed && 'opacity-45 grayscale group-hover:opacity-100 group-hover:grayscale-0 group-focus-within:opacity-100 group-focus-within:grayscale-0'"
    />
    <div v-else class="flex size-full items-center justify-center">
      <UIcon name="i-lucide-image-off" class="size-6 text-muted" />
    </div>

    <UBadge
      v-if="burstSize > 1"
      color="neutral"
      size="lg"
      class="absolute top-2 left-2 gap-1 bg-black/60 text-white ring-0"
      :title="`${burstSize} similar photos in this burst`"
    >
      <UIcon name="i-lucide-images" class="size-3.5" />
      <span class="tabular-nums">{{ burstSize }}</span>
    </UBadge>

    <!--
      The user's own decision. Rendered on hover (and always, once a decision
      has been made) so the contact sheet stays photo-first, which is the
      whole point of it.

      These buttons carry no rule: they emit, `usePhotoOverrides` sends the
      map to Rust, and Rust sends back records with `kept` re-stamped by the
      single culling authority. Do not "helpfully" filter here -- that is the
      second implementation Phase 2 removed.
    -->
    <div
      v-if="ranked"
      class="absolute inset-x-0 bottom-0 flex justify-start gap-1 p-1 transition-opacity"
      :class="override === 'auto' ? 'opacity-0 group-hover:opacity-100 focus-within:opacity-100' : 'opacity-100'"
    >
      <UButton
        size="sm"
        :icon="override === 'include' ? 'i-lucide-check-circle-2' : 'i-lucide-circle-plus'"
        :color="override === 'include' ? 'primary' : 'neutral'"
        :class="override === 'include' ? '' : 'bg-black/60 text-white'"
        :aria-pressed="override === 'include'"
        :title="override === 'include' ? 'Included by you - click to let the engine decide' : 'Always include this photo'"
        aria-label="Always include this photo"
        @click="press('include')"
      />
      <UButton
        size="sm"
        :icon="override === 'exclude' ? 'i-lucide-x-circle' : 'i-lucide-circle-minus'"
        :color="override === 'exclude' ? 'error' : 'neutral'"
        :class="override === 'exclude' ? '' : 'bg-black/60 text-white'"
        :aria-pressed="override === 'exclude'"
        :title="override === 'exclude' ? 'Excluded by you - click to let the engine decide' : 'Never include this photo'"
        aria-label="Never include this photo"
        @click="press('exclude')"
      />
    </div>

    <UBadge
      v-if="isHero"
      size="sm"
      class="absolute top-2 right-2 gap-1 bg-white text-black ring-0"
      title="Highest-ranked selection in this event"
    >
      <UIcon name="i-lucide-star" class="size-3" />
    </UBadge>
    <UBadge
      v-else-if="dimmed"
      color="neutral"
      size="sm"
      class="absolute top-2 right-2 gap-1 bg-black/60 text-white ring-0"
      :title="
        override === 'exclude'
          ? 'You excluded this photo'
          : 'Not selected for the book - click + to include it'
      "
    >
      <UIcon
        :name="override === 'exclude' ? 'i-lucide-x' : 'i-lucide-minus'"
        class="size-3"
      />
    </UBadge>

    <!--
      The numbers behind the pick -- percentiles and the face count -- are
      machine data, so they sit behind an info button rather than captioning
      every photo. Revealed on hover or focus like the override buttons, and
      kept visible while its popover is open.

      Smile badge intentionally absent. `smileFraction` is still computed by
      the sidecar and carried on `photo` end to end -- only rendering it is
      suppressed. Real calibration data (15 faces, all confirmed smiling by a
      human) shows the threshold has a 100% false-negative rate: the strongest
      measured lift was 0.072, but `confidence > 0.5` requires lift > 0.10, so
      no genuine smile can ever cross it. A confidently wrong percentage is
      worse than no signal. See docs/PROJECT-STATUS.md, "Deferred: smile
      detection calibration" under What is NOT built.
    -->
    <UPopover :content="{ side: 'top', align: 'end' }">
      <UButton
        size="sm"
        icon="i-lucide-info"
        color="neutral"
        class="absolute right-1 bottom-1 bg-black/60 text-white opacity-0 transition-opacity group-hover:opacity-100 focus-visible:opacity-100 data-[state=open]:opacity-100"
        aria-label="Photo details"
      />
      <template #content>
        <p class="max-w-64 truncate px-3 pt-3 text-sm font-medium" :title="photo.path">{{ filename }}</p>
        <dl
          v-if="ranked && aestheticPct !== null && sharpnessPct !== null"
          class="grid grid-cols-[auto_auto] gap-x-4 gap-y-1.5 p-3 text-sm tabular-nums"
        >
          <dt class="flex items-center gap-1.5 text-muted">
            <UIcon name="i-lucide-sparkles" class="size-4" />Aesthetic percentile
          </dt>
          <dd class="text-right text-highlighted">{{ Math.round(aestheticPct) }}</dd>
          <dt class="flex items-center gap-1.5 text-muted">
            <UIcon name="i-lucide-focus" class="size-4" />Sharpness percentile
          </dt>
          <dd class="text-right text-highlighted">{{ Math.round(sharpnessPct) }}</dd>
          <template v-if="photo.faceCount > 0">
            <dt class="flex items-center gap-1.5 text-muted">
              <UIcon name="i-lucide-user-round" class="size-4" />Faces
            </dt>
            <dd class="text-right text-highlighted">{{ photo.faceCount }}</dd>
          </template>
          <p class="col-span-2 mt-1 max-w-60 text-muted">
            Ranked against every photo in this set.
          </p>
        </dl>
        <p v-else class="flex max-w-64 items-start gap-1.5 p-3 text-sm text-muted">
          <UIcon name="i-lucide-clock" class="mt-0.5 size-4 shrink-0" />
          Not ranked yet. Ranks are worked out once every photo in the folder has been analyzed.
        </p>
      </template>
    </UPopover>
  </figure>
</template>
