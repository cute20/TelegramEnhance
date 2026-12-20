<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { stamp } from './logic'
import type { Post } from './models'
import { checkedKeys } from './scan'
import Pager from './Pager.vue'

const props = defineProps<{ posts: Post[]; done: boolean; blocked?: string[]; disabled?: boolean }>()
const selected = defineModel<string[]>({ required: true })
const offset = ref(0),
  limit = 20
const ids = computed(() => props.posts.filter((p) => !props.blocked?.includes(p.id)).map((p) => p.id))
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
  <div>
    <div class="spread">
      <label class="choice"
        ><input
          type="checkbox"
          :checked="all"
          :disabled="!ids.length || disabled"
          @change="selected = checkedKeys(selected, ids, !all)"
        />选中当前已读取的 {{ ids.length }} 帖</label
      >
      <small>已选 {{ selected.length }} 帖 · {{ done ? '已读到末尾' : '还有内容未读' }}</small>
    </div>
    <p v-if="!posts.length">当前范围没有匹配的主帖。</p>
    <label class="choice line" v-for="p in posts.slice(offset, offset + limit)" :key="p.id">
      <input
        type="checkbox"
        v-model="selected"
        :value="p.id"
        :disabled="disabled || blocked?.includes(p.id)"
      />
      <span class="grow break"
        ><strong>{{ p.title }}</strong>
        <small class="block"
          >{{ p.date ? stamp(p.date) : '发布时间未知' }} · 主帖附件 {{ p.main.length }} 项
          {{ p.warning }}</small
        >
      </span>
      <small v-if="blocked?.includes(p.id)">已收录</small>
    </label>
    <Pager :offset="offset" :limit="limit" :total="posts.length" @select="offset = $event" />
  </div>
</template>
