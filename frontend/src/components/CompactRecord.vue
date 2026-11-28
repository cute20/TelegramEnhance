<script setup lang="ts">
import {computed,ref,watch} from 'vue'
import AppIcon from './AppIcon.vue'
const props=withDefaults(defineProps<{title:string;description:string;status:string;tone?:'neutral'|'success'|'warning'|'active';timestamp?:number;timeLabel?:string;defaultExpanded?:boolean;alert?:string|null;active?:boolean}>(),{active:true})
const expanded=ref(props.active!==false&&!!props.defaultExpanded)
const timeText=computed(()=>props.timestamp&&Number.isFinite(props.timestamp)?new Intl.DateTimeFormat('zh-CN',{timeZone:'Asia/Shanghai',month:'2-digit',day:'2-digit',hour:'2-digit',minute:'2-digit'}).format(props.timestamp):'')
function toggled(event:Event){const details=event.currentTarget as HTMLDetailsElement;if(props.active===false)details.open=false;expanded.value=details.open}
watch(()=>props.active,active=>{if(active===false)expanded.value=false},{flush:'sync'})
</script>
<template>
  <article class="compact-record">
    <details class="record-disclosure" :open="expanded" @toggle="toggled">
      <summary class="record-summary">
        <span class="record-main"><strong class="record-title" :title="title">{{title}}</strong><span class="record-meta"><span :title="description">{{description}}</span><time v-if="timeText">{{timeLabel??'更新'}} {{timeText}}</time></span></span>
        <span class="record-end"><span class="record-state" :class="tone??'neutral'">{{status}}</span><span class="record-hint"><span class="visually-hidden">{{ expanded ? '收起' : '详情' }}</span><AppIcon name="chevron" /></span></span>
        <span v-if="alert" class="record-alert" :title="alert">{{alert}}</span>
      </summary>
      <div v-if="expanded" class="record-body"><slot /></div>
    </details>
    <footer v-if="$slots.actions" class="record-actions"><slot name="actions" /></footer>
  </article>
</template>
<style scoped>
.compact-record {
  min-width: 0;
  margin-bottom: 12px;
  border: 1px solid var(--line);
  border-radius: var(--radius);
  background: var(--surface);
  box-shadow: var(--shadow);
}
.record-summary {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  align-items: center;
  gap: 6px 14px;
  padding: 14px 16px;
  border-radius: var(--radius);
  cursor: pointer;
  list-style: none;
}
.record-summary::-webkit-details-marker { display: none; }
.record-summary::marker { content: ""; }
.record-summary:hover { background: var(--surface-subtle); }
.record-summary:focus-visible { outline-offset: -3px; }
.record-main { min-width: 0; }
.record-title { display: block; color: var(--ink); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-weight: 700; }
.record-meta { display: flex; align-items: center; flex-wrap: wrap; gap: 2px 10px; margin-top: 3px; min-width: 0; font-size: var(--text-xs); color: var(--muted); }
.record-meta > span { max-width: 100%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.record-meta time { flex: none; }
.record-end { display: flex; align-items: center; gap: 8px; color: var(--muted); }
.record-state { padding: 3px 7px; border-radius: var(--control-radius); background: var(--surface-subtle); font-size: var(--text-xs); font-weight: 600; }
.record-state.success { color: var(--success); background: var(--success-wash); }
.record-state.warning { color: var(--warning); background: var(--warning-wash); }
.record-state.active { color: var(--accent-hover); background: var(--accent-wash); }
.record-hint .icon { width: 14px; height: 14px; }
.record-disclosure[open] .record-hint .icon { transform: rotate(90deg); }
.record-alert { grid-column: 1 / -1; color: var(--warning); font-size: var(--text-xs); overflow-wrap: anywhere; }
.record-body { min-width: 0; padding: 14px 16px; border-top: 1px solid var(--line); }
.record-actions { display: flex; align-items: center; gap: 7px; flex-wrap: wrap; padding: 0 16px 12px; }
.record-actions :deep(.btn) { min-height: var(--control-height); }
@media (max-width: 540px) {
  .record-summary, .record-body { padding: 12px; }
  .record-actions { padding-inline: 12px; }
}
</style>
