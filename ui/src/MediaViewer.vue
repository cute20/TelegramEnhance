<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, watch } from 'vue'
import type { Post, Media } from './models'
import { bytes, mediaKinds } from './logic'
import MediaPicture from './MediaPicture.vue'
import TelegramLink from './TelegramLink.vue'
import Icon from './Icon.vue'

const props = defineProps<{
  post: Post
  media: Media
  index: number
  count: number
  previous: boolean
  next: boolean
  fromCover?: boolean
  moving?: boolean
  issue?: string
}>()
const emit = defineEmits<{ close: []; details: []; move: [dir: -1 | 1] }>()
const dialog = ref<HTMLDialogElement>()
const canvas = ref<HTMLElement>()
const zoom = ref(false)
let touch: Touch | undefined
function key(event: KeyboardEvent) {
  if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return
  if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return
  event.preventDefault()
  emit('move', event.key === 'ArrowLeft' ? -1 : 1)
}
function swipe(event: TouchEvent) {
  const start = touch
  touch = undefined
  if (zoom.value || !start || event.changedTouches.length !== 1) return
  const dx = event.changedTouches[0].clientX - start.clientX
  const dy = event.changedTouches[0].clientY - start.clientY
  if (Math.abs(dx) > 52 && Math.abs(dx) > 1.6 * Math.abs(dy)) emit('move', dx < 0 ? 1 : -1)
}
watch(() => props.media.id, () => { zoom.value = false })
watch(zoom, () => {
  const view = canvas.value
  if (view) view.scrollTo((view.scrollWidth - view.clientWidth) / 2, (view.scrollHeight - view.clientHeight) / 2)
}, { flush: 'post' })
onMounted(() => dialog.value?.showModal())
onBeforeUnmount(() => dialog.value?.close())
</script>

<template>
  <dialog ref="dialog" class="viewer" aria-label="媒体预览"
    @cancel.prevent="emit('close')" @keydown="key">
    <div class="viewer-bar">
      <div class="grow">
        <h2 class="ellipsis">{{ post.title }}</h2>
        <div class="ellipsis muted">{{ post.channelTitle }} · {{ media.zone === 'comment' ? '评论区媒体' : '主帖附件' }}</div>
      </div>
      <button v-if="fromCover" @click="emit('details')">查看详情</button>
      <button class="square" aria-label="关闭预览" title="关闭预览 (Esc)" autofocus @click="emit('close')">
        <Icon name="x" />
      </button>
    </div>
    <div class="stage">
      <div ref="canvas" class="canvas" :class="{ zoom }"
        @touchstart.passive="touch = $event.touches.length === 1 ? $event.touches[0] : undefined"
        @touchend.passive="swipe" @touchcancel="touch = undefined">
        <MediaPicture :media="media" large />
      </div>
      <button class="square prev" aria-label="上一项" title="上一项 (←)" :aria-disabled="!previous || moving"
        @click="emit('move', -1)"><Icon name="left" /></button>
      <button class="square next" aria-label="下一项" title="下一项 (→)" :aria-disabled="!next || moving"
        @click="emit('move', 1)"><Icon name="right" /></button>
      <div v-if="issue || moving" role="status" class="notice">{{ issue || '正在读取主帖…' }}</div>
    </div>
    <div class="viewer-bar bottom">
      <div class="grow" aria-live="polite" aria-atomic="true">
        <div class="ellipsis" :title="media.name">{{ media.name }}</div>
        <div class="muted">
          {{ media.kind === 'video' ? '视频封面' : mediaKinds[media.kind] }} · {{ bytes(media.size) }}
          <span v-if="count > 1"> · 本帖 {{ index + 1 }} / {{ count }}</span>
        </div>
      </div>
      <button v-if="media.kind === 'photo' || media.thumbnail" class="square"
        :aria-label="zoom ? '适应窗口' : '放大预览'" :title="zoom ? '适应窗口' : '放大预览'"
        :aria-pressed="zoom" @click="zoom = !zoom"><Icon :name="zoom ? 'fit' : 'zoom'" /></button>
      <TelegramLink :post="post" :media="media" />
    </div>
  </dialog>
</template>

<style scoped>
.viewer {
  --surface: #11151d;
  --ink: #f5f7fc;
  --muted: #bac4d6;
  --panel: #232b39;
  --edge: #384357;
  --accent: #a4c8ff;
  position: fixed;
  inset: 0;
  width: 100%;
  height: 100dvh;
  max-width: none;
  max-height: none;
  overflow: hidden;
  margin: 0;
  border-radius: 0;
  background: var(--surface);
  color: var(--ink);
  padding: env(safe-area-inset-top) env(safe-area-inset-right) env(safe-area-inset-bottom) env(safe-area-inset-left);
}
.viewer[open] {
  display: grid;
  grid-template-rows: auto minmax(0, 1fr) auto;
}
.viewer::backdrop { background: var(--surface); }
.viewer-bar {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 14px clamp(16px, 2.5vw, 40px);
}
.viewer h2 { font-size: 17px; }
.muted { font-size: 13px; color: var(--muted); }
.viewer button {
  color: var(--ink);
  border-color: var(--edge);
  background: var(--panel);
  min-height: 44px;
}
.viewer button:hover { background: var(--edge); }
.viewer :focus-visible { outline-color: var(--accent); }
.viewer .square {
  width: 44px;
  padding: 0;
  border-radius: 50%;
}
.square svg { width: 22px; height: 22px; }
.stage { position: relative; min-height: 0; }
.canvas {
  height: 100%;
  overflow: auto;
  overscroll-behavior: contain;
  touch-action: pan-y pinch-zoom;
}
.canvas.zoom { touch-action: auto; }
.canvas.zoom .picture { width: 175%; height: 175%; }
.stage .square {
  position: absolute;
  top: 50%;
  transform: translateY(-50%);
  background: rgb(15 23 42 / 78%);
  border-color: rgb(255 255 255 / 42%);
}
.prev { left: 16px; }
.next { right: 16px; }
.stage [aria-disabled=true] { opacity: .34; cursor: default; }
.notice {
  position: absolute;
  bottom: 12px;
  left: 50%;
  transform: translateX(-50%);
  background: var(--surface);
  padding: 8px 14px;
  border-radius: 9px;
}
.bottom .telegram-link {
  padding: 0 16px;
  border-radius: 10px;
  color: white;
  background: var(--primary);
}
@media (max-width: 570px) {
  .viewer-bar { padding: 10px 12px; gap: 8px; }
  .bottom { flex-wrap: wrap; }
  .bottom .grow { flex-basis: calc(100% - 56px); }
  .bottom .telegram-link { justify-content: center; width: 100%; }
  .prev { left: 6px; }
  .next { right: 6px; }
}
@media (max-height: 510px) and (orientation: landscape) {
  .viewer-bar { padding: 4px 12px; }
  .viewer-bar .muted { display: none; }
  .bottom .grow { flex-basis: 0; }
  .bottom .telegram-link { width: auto; }
}
</style>
