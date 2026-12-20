<script setup lang="ts">
defineProps<{ total: number; limit: number; offset: number; busy?: boolean }>()
defineEmits<{ select: [value: number] }>()
</script>
<template>
  <div class="toolbar spaced" v-if="total > limit || offset">
    <span class="sub">共 {{ total }} 项 · 第 {{ Math.floor(offset / limit) + 1 }} 页</span>
    <div class="actions">
      <button :disabled="busy || !offset" @click="$emit('select', Math.max(0, offset - limit))">
        上一页
      </button>
      <button :disabled="busy || offset + limit >= total" @click="$emit('select', offset + limit)">
        下一页
      </button>
    </div>
  </div>
</template>
