<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue'
import type { Media } from './models'
import { useWorkspaceApi } from './session'
import Icon from './Icon.vue'
import Modal from './Modal.vue'
const api = useWorkspaceApi()
const props = defineProps<{ media: Media }>()
const data = ref(''),
  expanded = ref(false),
  slot = ref<HTMLElement>()
let observer: IntersectionObserver | undefined
const ctrl = new AbortController()
onMounted(() => {
  if (!props.media.thumbnail || !slot.value) return
  observer = new IntersectionObserver((entries) => {
    if (!entries.some((e) => e.isIntersecting)) return
    observer?.disconnect()
    void api<{ dataUrl: string }>('thumbnail', { media: props.media }, ctrl.signal)
      .then((res) => {
        if (/^data:image\/(jpeg|jpg|webp|png|gif);base64,/.test(res.dataUrl)) data.value = res.dataUrl
      })
      .catch(() => {
        /* The file can remain downloadable even without a thumbnail. */
      })
  })
  observer.observe(slot.value)
})
onUnmounted(() => {
  observer?.disconnect()
  ctrl.abort()
})
</script>
<template>
  <span ref="slot" class="tile">
    <button
      v-if="data"
      type="button"
      class="preview"
      :aria-label="'预览 ' + media.name"
      @click="expanded = true"
    >
      <img :src="data" alt="" />
    </button>
    <Icon v-else :name="media.kind" />
  </span>
  <Modal v-if="expanded" :title="media.name" @close="expanded = false"
    ><img class="large-preview" :src="data" :alt="media.name" /><small>仅预览缩略图</small></Modal
  >
</template>
