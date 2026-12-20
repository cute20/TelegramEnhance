<script setup lang="ts">
import { inject, ref, watch } from 'vue'
import { useWorkspaceApi } from './session'
import { visibleCovers } from './gallery'
import type { Media } from './models'
import { mediaKinds } from './logic'
import Icon from './Icon.vue'

const props = defineProps<{ media?: Media | null; large?: boolean; placeholder?: string }>()
const api = useWorkspaceApi()
const covers = inject(visibleCovers, undefined)
const frame = ref<HTMLElement>()
const url = ref('')
const loading = ref(false)
const failed = ref(false)

// Polling replaces the post objects. Keep an already decoded cover when its
// source is unchanged, and cancel stale work as soon as the viewer advances.
watch(
  () => {
    const m = props.media
    return frame.value && m && JSON.stringify([m.chatId, m.id, m.uniqueId, m.remoteId, m.size, m.thumbnail, m.sourceDeleted])
  },
  (key, _, onCleanup) => {
    url.value = ''
    loading.value = failed.value = false
    const media = props.media
    const large = props.large && media?.kind === 'photo'
    if (!key || !frame.value || !media || media.sourceDeleted || (!media.thumbnail && !large)) return
    const fullScreen = props.large
    if (fullScreen) {
      url.value = covers?.get(key) ?? ''
      if (url.value && !large) return
    }
    let published = ''
    const ctrl = new AbortController()
    let observer: IntersectionObserver | undefined
    onCleanup(() => {
      ctrl.abort()
      observer?.disconnect()
      if (published && covers?.get(key) === published) covers.delete(key)
    })
    async function fetchPreview() {
      loading.value = true
      try {
        const res = await api<{ dataUrl: string }>(
          'thumbnail', large ? { media, large: true } : { media }, ctrl.signal,
        )
        if (ctrl.signal.aborted) return
        if (/^data:image\/(jpeg|png|webp);base64,/.test(res.dataUrl)) {
          url.value = res.dataUrl
          if (!fullScreen && covers && key) {
            published = res.dataUrl
            covers.set(key, published)
          }
        } else failed.value = true
      } catch {
        if (!ctrl.signal.aborted) failed.value = true
      } finally {
        if (!ctrl.signal.aborted) loading.value = false
      }
    }
    if (fullScreen) {
      void fetchPreview()
      return
    }
    observer = new IntersectionObserver((entries) => {
      if (!entries.some((entry) => entry.isIntersecting) || ctrl.signal.aborted) return
      observer?.disconnect()
      void fetchPreview()
    }, { rootMargin: '120px 0px' })
    observer.observe(frame.value)
  },
  { immediate: true, flush: 'post' },
)
</script>

<template>
  <span ref="frame" class="picture" :class="{ large, loading }" :data-kind="media?.kind" :aria-busy="loading">
    <img v-if="url" :src="url" :alt="media?.name" decoding="async" draggable="false"
      @error="url = ''; failed = true" />
    <span v-else class="placeholder">
      <Icon :name="media?.kind || 'file'" />
      <span>{{ loading ? '加载中…' : placeholder || (failed ? '预览暂不可用' :
        media ? mediaKinds[media.kind] + ' · 暂无预览' : '文字主帖') }}</span>
    </span>
  </span>
</template>

<style scoped>
.picture {
  display: grid;
  grid-template: minmax(0, 1fr) / minmax(0, 1fr);
  place-items: center;
  width: 100%;
  height: 100%;
  overflow: hidden;
  background: var(--soft);
  color: var(--muted);
}
.picture img {
  width: 100%;
  height: 100%;
  min-height: 0;
  object-fit: cover;
}
.large {
  background: transparent;
  color: inherit;
}
.large img {
  object-fit: contain;
}
.placeholder {
  display: grid;
  gap: 8px;
  place-items: center;
  font-size: 13px;
  font-weight: 500;
}
.placeholder svg {
  width: 36px;
  height: 36px;
  stroke-width: 1.45;
}
.picture:not(.large) {
  --accent: var(--blue);
  background: linear-gradient(135deg, var(--soft), color-mix(in srgb, var(--accent) 9%, var(--surface)));
}
.picture:not(.large)[data-kind=audio] { --accent: var(--violet); }
.picture:not(.large)[data-kind=document] { --accent: var(--green); }
.picture:not(.large) .placeholder svg {
  width: 54px;
  height: 54px;
  color: var(--accent);
  padding: 12px;
  border-radius: 16px;
  background: var(--surface);
  box-shadow: var(--shade);
}
.loading .placeholder {
  opacity: .7;
}
@media (prefers-reduced-motion: no-preference) {
  .loading .placeholder {
    animation: breathe 1.1s ease-in-out infinite alternate;
  }
  @keyframes breathe { to { opacity: .35; } }
}
</style>
