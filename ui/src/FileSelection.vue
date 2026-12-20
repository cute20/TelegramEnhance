<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { Media } from './models'
import { bytes, mediaKinds } from './logic'
import Thumb from './Thumb.vue'
import Pager from './Pager.vue'
const props = defineProps<{ files: Media[]; disabled?: boolean }>()
const selected = defineModel<Media[]>({ required: true })
const offset = ref(0),
  limit = 25
const chosen = computed(() => new Set(selected.value.map((f) => f.id)))
const all = computed(() => !!props.files.length && props.files.every((f) => chosen.value.has(f.id)))
function toggle(f: Media) {
  selected.value = chosen.value.has(f.id)
    ? selected.value.filter((x) => x.id !== f.id)
    : [...selected.value, f]
}
watch(
  () => props.files,
  (files) => {
    const keys = new Set(files.map((f) => f.id))
    selected.value = selected.value.filter((f) => keys.has(f.id))
    if (files.length <= offset.value) offset.value = 0
  },
)
</script>
<template>
  <section v-if="files.length">
    <div class="spread">
      <label class="choice"
        ><input
          type="checkbox"
          :disabled="disabled"
          :checked="all"
          :indeterminate="selected.length > 0 && !all"
          @change="selected = all ? [] : [...files]"
        />选择当前已读取的 {{ files.length }} 项</label
      >
      <small>已选 {{ selected.length }} 项 · {{ bytes(selected.reduce((n, f) => n + f.size, 0)) }}</small>
    </div>
    <div class="row line" v-for="f in files.slice(offset, offset + limit)" :key="f.id">
      <Thumb :media="f" :key="f.uniqueId + ':' + f.remoteId" />
      <label class="choice grow"
        ><span class="grow break"
          >{{ f.name
          }}<small class="block"
            >{{ f.zone === 'main' ? '主帖附件' : f.zone === 'comment' ? '评论区' : '机器人' }} ·
            {{ mediaKinds[f.kind] }} · {{ bytes(f.size) }}</small
          ></span
        >
        <input type="checkbox" :disabled="disabled" :checked="chosen.has(f.id)" @change="toggle(f)" />
      </label>
    </div>
    <Pager :offset="offset" :total="files.length" :limit="limit" @select="offset = $event" />
  </section>
</template>
