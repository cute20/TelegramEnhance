<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { bytes, stamp } from './logic'
import type { Post } from './models'
import { checkedKeys } from './scan'
import Pager from './Pager.vue'
import MediaPicture from './MediaPicture.vue'
import MediaViewer from './MediaViewer.vue'
import TelegramLink from './TelegramLink.vue'

const props = defineProps<{ posts: Post[]; done: boolean; blocked?: string[]; disabled?: boolean; preview?: boolean }>()
const selected = defineModel<string[]>({ required: true })
const expanded = ref('')
const photoIndex = ref<number>()
function step(delta: number, total: number) {
  if (photoIndex.value === undefined) return
  const next = photoIndex.value + delta
  if (next >= 0 && next < total) photoIndex.value = next
}
watch(expanded, () => { photoIndex.value = undefined })
const start = ref<HTMLElement>()
const offset = ref(0),
  limit = 20
const excluded = computed(() => new Set(props.blocked))
const ids = computed(() => props.posts.filter((p) => !excluded.value.has(p.id)).map((p) => p.id))
const chosen = computed(() => new Set(selected.value))
const all = computed(() => ids.value.length > 0 && ids.value.every((k) => chosen.value.has(k)))
watch(
  () => props.posts.length,
  (n) => {
    if (n <= offset.value) offset.value = 0
  },
)
</script>
<template>
  <div ref="start" :class="{ previewList: preview }">
    <div class="spread">
      <label class="choice"
        ><input
          type="checkbox"
          :checked="all"
          :disabled="!ids.length || disabled"
          @change="selected = checkedKeys(selected, ids, !all)"
        />选中当前已读取的 {{ ids.length }} 帖</label
      >
      <small>已选 {{ selected.length }} 帖<template v-if="!preview"> · {{ done ? '已读到末尾' : '还有内容未读' }}</template></small>
    </div>
    <p v-if="!posts.length">当前范围没有匹配的主帖。</p>
    <div class="line" v-for="p in posts.slice(offset, offset + limit)" :key="p.id">
      <div class="row">
        <label class="choice grow">
          <input
            type="checkbox"
            v-model="selected"
            :value="p.id"
            :disabled="disabled || excluded.has(p.id)"
          />
          <span class="grow break">
            <strong>{{ p.title }}</strong>
            <small class="block">{{ p.date ? stamp(p.date) : '发布时间未知' }} · 主帖附件 {{ p.main.length }} 项 {{ p.warning }}</small>
          </span>
          <small v-if="excluded.has(p.id)">已收录</small>
        </label>
        <button v-if="preview" type="button" class="link" :aria-expanded="expanded === p.id"
          @click="expanded = expanded === p.id ? '' : p.id">{{ expanded === p.id ? '收起' : '预览' }}</button>
      </div>
      <div v-if="preview && expanded === p.id" class="postPreview stack">
        <TelegramLink :post="p" />
        <p v-if="p.text" class="multiline">{{ p.text }}</p>
        <div v-if="p.main.length" class="preview-grid">
          <div v-for="(file, index) in p.main" class="row" :key="file.id">
            <button type="button" class="attachment" :aria-label="'预览 ' + file.name" @click="photoIndex = index">
              <MediaPicture :media="file" />
            </button>
            <span class="grow break">{{ file.name }}<small class="block">{{ bytes(file.size) }}</small></span>
            <TelegramLink v-if="p.main.length > 1 || file.messageId !== p.messageId" :post="p" :media="file" compact />
          </div>
        </div>
        <MediaViewer v-if="photoIndex !== undefined && p.main[photoIndex]"
          :post="p" :media="p.main[photoIndex]" :index="photoIndex" :count="p.main.length"
          :previous="photoIndex > 0" :next="photoIndex < p.main.length - 1"
          @move="step($event, p.main.length)" @close="photoIndex = undefined" />
      </div>
    </div>
    <Pager :offset="offset" :limit="limit" :total="posts.length" @select="
      offset = $event;
      expanded = '';
      if (preview) start?.scrollIntoView({ block: 'start' })
    " />
  </div>
</template>

<style scoped>
.previewList {
  scroll-margin-top: 8px;
}
.previewList > .spread {
  flex-wrap: wrap;
}
.postPreview {
  margin-top: 10px;
  padding: 14px;
  background: var(--soft);
  border-radius: var(--rad);
  gap: 10px;
}
.postPreview .row {
  flex-wrap: wrap;
  row-gap: 2px;
}
.postPreview .grow {
  flex-basis: 100px;
}
.preview-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 214px), 1fr));
  gap: 16px;
  align-items: start;
}
.attachment {
  position: relative;
  padding: 0;
  flex-basis: 100%;
  aspect-ratio: 3 / 2;
  max-height: 340px;
  overflow: hidden;
  border: 0;
  cursor: zoom-in;
}
.attachment .picture {
  position: absolute;
  inset: 0;
}
</style>
