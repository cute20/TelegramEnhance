<script setup lang="ts">
import { nextTick, onBeforeUnmount, ref, useId, watch } from 'vue'
import AppIcon from './AppIcon.vue'

const props=withDefaults(defineProps<{open:boolean;title:string;busy?:boolean;embedded?:boolean;stableSize?:boolean;scrollKey?:string;persistent?:boolean}>(),{busy:false,embedded:false,stableSize:false,scrollKey:'default',persistent:false})
const emit=defineEmits<{close:[]}>()
const dialog=ref<HTMLDialogElement|null>(null),closeButton=ref<HTMLButtonElement|null>(null)
const body=ref<HTMLElement|null>(null),scrollPositions=new Map<string,number>()
const titleId=useId()
let returnFocus:HTMLElement|null=null,disposed=false,revision=0

function restoreFocus(){const previous=returnFocus;returnFocus=null;if(previous?.isConnected!==false)previous?.focus({preventScroll:true})}
async function syncDialog(){
  if(props.embedded)return
  const ticket=++revision;await nextTick()
  const element=dialog.value;if(disposed||ticket!==revision||!element)return
  if(!props.open){if(element.open)element.close();restoreFocus();return}
  if(!element.open){const active=document.activeElement;returnFocus=active&&'focus' in active?active as HTMLElement:null;element.showModal()}
  await nextTick();if(disposed||ticket!==revision||!props.open||!element.open)return
  const first=element.querySelector<HTMLElement>('[autofocus]:not(:disabled), input:not(:disabled):not([readonly]):not([type="hidden"]), select:not(:disabled), textarea:not(:disabled):not([readonly])')
  ;(first??closeButton.value)?.focus({preventScroll:true})
}
function requestClose(){if(!props.busy)emit('close')}
function cancel(event:Event){event.preventDefault();requestClose()}
function backdrop(event:MouseEvent){
  if(props.persistent)return
  const element=dialog.value;if(!element||event.target!==element)return
  const bounds=element.getBoundingClientRect()
  if(event.clientX<bounds.left||event.clientX>bounds.right||event.clientY<bounds.top||event.clientY>bounds.bottom)requestClose()
}
function closed(){
  if(disposed)return
  // Keep the mounted form and its draft when the browser closes a persistent dialog.
  if(props.open){if(props.busy||props.persistent)void syncDialog();else requestClose()}
  else restoreFocus()
}
watch([()=>props.open,()=>dialog.value],()=>void syncDialog(),{flush:'post',immediate:true})
watch(()=>props.scrollKey,async (key,previous)=>{
  if(body.value&&previous!==undefined)scrollPositions.set(previous,body.value.scrollTop)
  await nextTick()
  if(!disposed&&props.scrollKey===key&&body.value)body.value.scrollTop=scrollPositions.get(key)??0
})
onBeforeUnmount(()=>{disposed=true;revision++;if(dialog.value?.open)dialog.value.close();restoreFocus()})
</script>

<template>
  <div v-if="embedded" class="rule-form-embedded"><slot v-if="open" /></div>
  <dialog v-else ref="dialog" class="app-dialog rule-form-dialog" :class="{'stable-size':stableSize}" :aria-labelledby="titleId" @cancel="cancel" @click="backdrop" @close="closed">
    <header class="rule-form-dialog-header">
      <h2 :id="titleId">{{title}}</h2>
      <button ref="closeButton" class="rule-form-dialog-close" type="button" :disabled="busy" :aria-label="'关闭'+title" @click="requestClose"><AppIcon name="close" /></button>
    </header>
    <div ref="body" class="rule-form-dialog-body"><slot /></div>
    <footer v-if="$slots.footer" class="rule-form-dialog-footer"><slot name="footer" /></footer>
  </dialog>
</template>

<style scoped>
.rule-form-dialog {
  width: min(860px, calc(100vw - 32px));
  max-width: calc(100vw - 32px);
  max-height: calc(100dvh - 32px);
  margin: auto;
  padding: 0;
  overflow: hidden;
}
.rule-form-dialog[open] { display: flex; flex-direction: column; }
.rule-form-dialog.stable-size { height: min(700px, calc(100dvh - 32px)); }
.stable-size > .rule-form-dialog-body { flex: 1; }
.rule-form-dialog-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex: none;
  padding: var(--space-3) var(--space-5);
  border-bottom: 1px solid var(--line);
}
.rule-form-dialog-header h2 { margin: 0; font-size: var(--text-heading); overflow-wrap: anywhere; }
.rule-form-dialog-close {
  display: grid;
  place-items: center;
  flex: none;
  width: 38px;
  height: 38px;
  padding: 0;
  border: 0;
  border-radius: var(--control-radius);
  color: var(--muted);
  background: transparent;
}
.rule-form-dialog-close:hover:enabled { background: var(--surface-subtle); color: var(--ink); }
.rule-form-dialog-body {
  min-width: 0;
  min-height: 0;
  padding: var(--space-4) var(--space-5) var(--space-5);
  overflow: auto;
  overscroll-behavior: contain;
  scrollbar-gutter: stable;
}
.rule-form-dialog-footer {
  flex: none;
  padding: var(--space-3) var(--space-5);
  border-top: 1px solid var(--line);
  background: var(--canvas);
  max-height: 38dvh;
  overflow: auto;
}
.rule-form-dialog :deep(.creation-primary-actions) {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  flex-wrap: wrap;
  gap: 8px;
  margin: 0;
}
.rule-form-dialog :deep(.creation-primary-actions .notice) { flex-basis: 100%; margin: 0; }
.rule-form-dialog :deep(.download-create) { border: 0; background: transparent; padding: 0; margin: 0; }
.rule-form-dialog :deep(.btn) { font-size: var(--text-sm); min-height: var(--control-height); }
.rule-form-dialog :deep(.input) { font-size: var(--text-base); min-height: var(--field-height); }
@media (max-width: 600px) {
  .rule-form-dialog {
    width: calc(100vw - 16px);
    max-width: calc(100vw - 16px);
    max-height: calc(100dvh - 16px);
    border-radius: var(--radius);
  }
  .rule-form-dialog.stable-size { height: calc(100dvh - 16px); }
  .rule-form-dialog-header, .rule-form-dialog-footer { padding: 10px 14px; }
  .rule-form-dialog-header h2 { font-size: var(--text-heading); }
  .rule-form-dialog-body { padding: 14px; }
  .rule-form-dialog-footer { max-height: 42dvh; }
}
@media (pointer: coarse) {
  .rule-form-dialog-close, .rule-form-dialog :deep(.btn) { min-height: 44px; }
  .rule-form-dialog-close { min-width: 44px; }
}
</style>
