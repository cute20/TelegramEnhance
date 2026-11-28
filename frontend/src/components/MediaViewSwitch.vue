<script setup lang="ts">
import AppIcon from './AppIcon.vue'
defineProps<{ modelValue: 'list' | 'cards' }>()
const emit = defineEmits<{ 'update:modelValue': [value: 'list' | 'cards'] }>()
</script>
<template><div class="media-view-switch" role="group" aria-label="媒体展示方式"><button type="button" :aria-pressed="modelValue === 'list'" :class="{ selected: modelValue === 'list' }" @click="emit('update:modelValue', 'list')"><AppIcon name="list" />列表</button><button type="button" :aria-pressed="modelValue === 'cards'" :class="{ selected: modelValue === 'cards' }" @click="emit('update:modelValue', 'cards')"><AppIcon name="library" />卡片</button></div></template>
<style scoped>.media-view-switch{display:flex;flex-shrink:0;gap:3px;border:1px solid var(--line);border-radius: var(--control-radius);padding:3px;background:var(--surface)}.media-view-switch button{display:flex;align-items:center;gap:5px;border:0;background:transparent;color:var(--muted);border-radius:3px;padding:5px 8px;font-size: var(--text-xs)}.media-view-switch button.selected{background:var(--accent-wash);color:var(--muted)}.media-view-switch .icon{width:13px;height:13px}.media-view-switch button:focus-visible{outline:2px solid var(--accent);outline-offset:2px}</style>
