<script setup lang="ts">
import { computed } from 'vue'
import Icon from './Icon.vue'
import { bytes, stamp, stateColor, taskProgress, taskStates } from './logic'
import type { TaskRow } from './models'

const { task: t } = defineProps<{ task: TaskRow; operation: string; busy: boolean; nested: boolean }>()
defineEmits<{ operate: []; details: []; toggle: [] }>()
const percent = computed(() => t.totalBytes ? Math.min(100, Math.round(t.bytes * 100 / t.totalBytes)) : 0)
const inProgress = computed(() => t.totalBytes > 0 && (t.state === 'running' || !!t.batches?.active))
const statusLabel = computed(() => {
  const b = t.batches
  if (!b) return taskStates[t.state]
  if (b.attention) return '待我处理'
  if (b.active) return '进行中'
  if (b.waiting) return '等待中'
  return b.paused ? '已暂停' : '已完成'
})
const subtitle = computed(() => {
  if (t.batches) {
    const source = t.source && t.source !== t.title ? ' · ' + t.source : ''
    return '订阅下载 · 已完成 ' + t.batches.completed + ' / ' + t.batches.total + ' 批' + source
  }
  if (t.batchNumber) return stamp(t.created) + ' 创建'
  if (t.manual) return '已转手动 · ' + t.source
  if (t.title === t.source) return t.ruleId ? '订阅下载' : t.bot ? '机器人下载' : '单次下载'
  return (t.ruleId ? '订阅 · ' : t.bot && t.source !== '机器人' ? '机器人 · ' : '') + t.source
})
const batchStatus = computed(() => {
  const b = t.batches
  if (!b || b.completed === b.total) return ''
  return [
    b.attention && b.attention + ' 批待处理',
    b.active && b.active + ' 批进行中',
    b.waiting && b.waiting + ' 批等待',
    b.paused && b.paused + ' 批暂停',
  ].filter(Boolean).join(' · ')
})
</script>

<template>
  <div class="item" role="listitem" :class="{ expanded: t.batches?.items, nested }">
    <div class="row source">
      <span v-if="!nested" class="source-icon" :class="stateColor(t.state)">
        <Icon :name="t.bot ? 'bot' : t.ruleId && !t.manual ? 'sub' : 'download'" />
      </span>
      <div class="grow">
        <strong class="break">{{ t.batchNumber ? '第 ' + t.batchNumber + ' 批' : t.title }}</strong>
        <small class="break">{{ subtitle }}</small>
      </div>
    </div>
    <div class="task-state">
      <span class="status" :class="stateColor(t.state)">{{ statusLabel }}</span>
      <small v-if="batchStatus">{{ batchStatus }}</small>
      <small v-else-if="t.ruleHeld">订阅已暂停</small>
      <small v-else-if="t.issue" class="break">{{ t.issue }}</small>
      <small v-if="!t.batches && t.state === 'retry' && t.nextAt">预计 {{ stamp(t.nextAt) }} 重试</small>
      <small v-else-if="!batchStatus && t.speed > 0 && t.state === 'running'" class="speed">{{ bytes(t.speed) }}/s</small>
      <small v-else-if="!batchStatus && !t.issue && !nested">{{ stamp(t.updated) }}</small>
    </div>
    <div class="task-progress">
      <div class="progress-label">
        <span>{{ taskProgress(t) }}</span>
        <strong v-if="inProgress">{{ percent }}%</strong>
      </div>
      <progress v-if="inProgress" :value="percent" max="100" aria-label="已传输字节"></progress>
      <small>
        {{ bytes(t.bytes) }}{{ t.totalBytes > 0 && t.state !== 'completed' ? ' / ' + bytes(t.totalBytes) : '' }}
        <span class="speed" v-if="t.batches && t.speed > 0"> · {{ bytes(t.speed) }}/s</span>
      </small>
    </div>
    <div class="actions task-actions">
      <button v-if="t.batches" :disabled="busy" class="expand" :aria-expanded="!!t.batches.items"
        :aria-controls="t.batches.items ? 'batches-' + t.ruleId : undefined" @click="$emit('toggle')">
        {{ t.batches.items ? '收起批次' : '展开批次' }}<Icon name="chevron" />
      </button>
      <template v-else>
        <button v-if="operation" :class="{ primary: t.state === 'attention' }" :disabled="busy" @click="$emit('operate')">
          {{ operation }}
        </button>
        <button class="link" :disabled="busy" @click="$emit('details')">详情<Icon name="right" /></button>
      </template>
    </div>
  </div>
</template>

<style scoped>
.source { gap: 12px; }
.source strong { font-size: 15px; }
.source-icon {
  display: inline-grid;
  place-items: center;
  color: var(--blue);
  background: var(--tint);
  border-radius: 12px;
  flex: none;
  width: 40px;
  height: 40px;
}
.source-icon.good, .source-icon.warn {
  background: color-mix(in srgb, currentColor 10%, var(--surface));
}
.source-icon.good { color: var(--green); }
.source-icon.warn { color: var(--orange); }
.source-icon svg { width: 20px; height: 20px; }
.task-state, .task-progress, .source .grow {
  display: grid;
  gap: 4px;
  overflow-wrap: anywhere;
}
.task-state { justify-items: start; }
.task-state .status { max-width: 100%; white-space: normal; }
.progress-label { display: flex; flex-wrap: wrap; justify-content: space-between; gap: 4px; }
.progress-label strong, .speed { color: var(--blue); }
.task-progress progress {
  margin: 2px 0;
  appearance: none;
  height: 5px;
  border: none;
  border-radius: 6px;
  background: var(--line);
  overflow: hidden;
}
.task-progress progress::-webkit-progress-bar { background: var(--line); }
.task-progress progress::-webkit-progress-value { background: var(--blue); border-radius: 6px; }
.task-progress progress::-moz-progress-bar { background: var(--blue); border-radius: 6px; }
.item .task-actions { gap: 8px; }
.item .task-actions button { padding-inline: 11px; }
.item .task-actions .link { gap: 3px; padding-inline: 6px 0; min-width: 44px; }
.task-actions .link svg { width: 15px; height: 15px; }
.expanded { background: color-mix(in srgb, var(--tint) 42%, var(--surface)); }
.expand { color: var(--blue); }
.expand svg { width: 16px; height: 16px; }
.expanded .expand svg { transform: rotate(180deg); }
.nested .source { padding-inline-start: 49px; }
.nested .source strong { font-size: 14px; }
@container downloads (max-width: 930px) {
  .source-icon { display: none; }
  .nested .source { padding-inline-start: 6px; }
}
@container downloads (max-width: 760px) {
  .item .task-state { justify-items: end; text-align: right; }
  .item .task-actions { flex-direction: row; }
  .item .task-actions button { width: auto; padding-inline: 8px; }
  .item .task-actions .link { padding-left: 0; }
}
@container downloads (max-width: 430px) {
  .item .task-actions .link svg { display: none; }
  .item .task-actions { gap: 4px; }
}
</style>
