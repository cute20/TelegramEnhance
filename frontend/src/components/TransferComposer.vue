<script setup lang="ts">
import { computed, getCurrentInstance, nextTick, onMounted, ref, watch } from 'vue'
import type { ApiError } from '../api'
import type { TaskCategory } from '../taskCategories'
import RuleFormDialog from './RuleFormDialog.vue'
import NewTransfer from './NewTransfer.vue'
import DownloadRules from './DownloadRules.vue'
import RuleWorkspace from './RuleWorkspace.vue'
import DownloadCreationFields from './DownloadCreationFields.vue'
import UploadCreationFields from './UploadCreationFields.vue'
import BotDownload from './BotDownload.vue'
import AppIcon from './AppIcon.vue'
import { emptyDownloadSelection, emptyUploadSelection, downloadDatesError, type CreationStage } from '../transferCreation'

const props=defineProps<{authorized:boolean;available:boolean;accountId:string|null;initialDirection?:'download'|'upload';initialMode?:'ONCE'|'RULE';defaultDownloadDirectory?:string}>()
const emit=defineEmits<{close:[];settings:[];tasks:[category:TaskCategory];saved:[direction:'download'|'upload'];accessError:[cause:ApiError]}>()
const direction=ref<'download'|'upload'>(props.initialDirection??'download'),mode=ref<'ONCE'|'RULE'>(props.initialMode??'ONCE'),locked=ref(false)
const downloadSelection=ref(emptyDownloadSelection(props.defaultDownloadDirectory)),uploadSelection=ref(emptyUploadSelection()),fieldsLocked=ref(false)
const downloadSource=ref<'POST'|'BOT'>('POST'),reviewOpen=ref(false),reviewError=ref('')
const creationStage=ref<CreationStage>('preview'),footerReady=ref(false)
const parameters = ref<HTMLElement | null>(null), review = ref<HTMLElement | null>(null)
const onceTransfer = ref<InstanceType<typeof NewTransfer> | null>(null)
const actionMountId='transfer-actions-'+(getCurrentInstance()?.uid??'standalone')
const contextKey=computed(()=>`${props.authorized}:${props.accountId??''}`)
const steps=computed(()=>mode.value==='RULE'?['填写参数','核对规则','保存为暂停']:downloadSource.value==='BOT'&&direction.value==='download'?['选择来源','浏览与选择','确认下载']:['填写参数','核对预览','确认创建'])
const botMode = computed(() => direction.value === 'download' && downloadSource.value === 'BOT')
const actionTarget=computed(()=>footerReady.value&&(reviewOpen.value||botMode.value)?'#'+actionMountId:undefined)
const currentStep=computed(()=>creationStage.value==='parameters'||!reviewOpen.value&&!botMode.value?0:['confirm','complete'].includes(creationStage.value)?2:1)
const dialogTitle = computed(() => botMode.value ? '机器人下载' : '新建传输')
const ready=computed(()=>props.authorized&&props.available&&!!props.accountId)
const dateFiltering=computed(()=>direction.value==='download'&&downloadSource.value==='POST'&&mode.value==='ONCE'&&downloadSelection.value.entry!=='POST')
const datesError=computed(()=>dateFiltering.value?downloadDatesError(downloadSelection.value.startDate,downloadSelection.value.endDate):'')
const canReview=computed(()=>{
  if(!ready.value||locked.value)return false
  if(direction.value==='upload')return !!uploadSelection.value.link.trim()&&!!uploadSelection.value.sourceDirectory.trim()&&Number.isInteger(uploadSelection.value.albumSize)&&uploadSelection.value.albumSize>=1&&uploadSelection.value.albumSize<=10
  if(downloadSource.value==='BOT')return true
  if(datesError.value)return false
  return !!downloadSelection.value.source.trim()&&!!downloadSelection.value.targetDirectory.trim()&&(!!downloadSelection.value.types.length||downloadSelection.value.includeMain)
})
const summary = computed(() => direction.value === 'upload'
  ? { source: uploadSelection.value.sourceDirectory, target: uploadSelection.value.link }
  : { source: downloadSelection.value.source, target: downloadSelection.value.targetDirectory })
function resetReview(){reviewOpen.value=false;reviewError.value='';creationStage.value='preview'}
watch([()=>props.authorized,()=>props.accountId],()=>{locked.value=false;fieldsLocked.value=false;downloadSelection.value=emptyDownloadSelection(props.defaultDownloadDirectory);uploadSelection.value=emptyUploadSelection();resetReview()})
watch(()=>props.defaultDownloadDirectory,value=>{if(value?.trim()&&!downloadSelection.value.targetDirectory.trim()&&!locked.value&&!fieldsLocked.value)downloadSelection.value={...downloadSelection.value,targetDirectory:value.trim()}})
onMounted(()=>{footerReady.value=true})
function selectDirection(value:'download'|'upload'){
  if(locked.value||value===direction.value||!['download','upload'].includes(value))return
  fieldsLocked.value=false;resetReview();direction.value=value;if(value==='download'&&downloadSource.value==='BOT')mode.value='ONCE'
}
function selectMode(value:'ONCE'|'RULE'){
  if(locked.value||value===mode.value||!['ONCE','RULE'].includes(value)||value==='RULE'&&direction.value==='download'&&downloadSource.value==='BOT')return
  fieldsLocked.value=false;resetReview();mode.value=value
}
function selectDownloadSource(value:'POST'|'BOT'){
  if(locked.value||!['POST','BOT'].includes(value)||value===downloadSource.value)return
  fieldsLocked.value=false;resetReview();downloadSource.value=value;if(value==='BOT')mode.value='ONCE'
}
async function startReview() {
  if (!canReview.value) {
    reviewError.value = datesError.value || '请填写来源和目录，并选择媒体类型。'
    return
  }
  reviewError.value = ''
  reviewOpen.value = true
  await nextTick()
  review.value?.focus({ preventScroll: true })
  if (mode.value === 'ONCE') void onceTransfer.value?.startPreview()
}
function backToParameters() {
  if (locked.value || fieldsLocked.value) return
  reviewOpen.value = false
  void nextTick(() => parameters.value?.focus({ preventScroll: true }))
}
function onLocked(value:boolean){locked.value=value;if(value&&mode.value==='RULE')creationStage.value='confirm'}
function close(){if(!locked.value)emit('close')}
function settings(){if(!locked.value)emit('settings')}
function saved(value:'download'|'upload'){if(mode.value==='RULE'&&value===direction.value){locked.value=false;creationStage.value='complete';emit('saved',value)}}
</script>
<template>
  <RuleFormDialog :open="true" :title="dialogTitle" :stable-size="reviewOpen || botMode && creationStage !== 'parameters'" :persistent="true" :scroll-key="reviewOpen ? 'review' : 'parameters'" :busy="locked" @close="close">
    <ol class="creation-steps" aria-label="创建进度">
      <li v-for="(step, index) in steps" :key="step"
        :class="{ current: currentStep === index, complete: currentStep > index }"
        :aria-current="currentStep === index ? 'step' : undefined">
        <AppIcon v-if="currentStep > index" name="check" />{{ step }}
      </li>
    </ol>

    <section v-show="!reviewOpen" ref="parameters" class="creation-parameters" tabindex="-1" aria-label="传输参数">
      <div class="creation-purpose" role="group" aria-label="传输方向">
        <button type="button" :autofocus="direction === 'download'" :aria-pressed="direction === 'download'" :disabled="locked || fieldsLocked" @click="selectDirection('download')">
          <span class="purpose-icon"><AppIcon name="download" /></span>
          <strong>下载到本机</strong><AppIcon v-if="direction === 'download'" name="check" />
        </button>
        <button type="button" :autofocus="direction === 'upload'" :aria-pressed="direction === 'upload'" :disabled="locked || fieldsLocked" @click="selectDirection('upload')">
          <span class="purpose-icon"><AppIcon name="upload" /></span>
          <strong>上传到 Telegram</strong><AppIcon v-if="direction === 'upload'" name="check" />
        </button>
      </div>
      <div class="creation-options">
        <div v-if="direction === 'download'">
          <h3>下载来源</h3>
          <div class="segmented" role="group" aria-label="下载来源">
            <button type="button" :aria-pressed="downloadSource === 'POST'" :disabled="locked || fieldsLocked" @click="selectDownloadSource('POST')">频道／主帖</button>
            <button type="button" :aria-pressed="downloadSource === 'BOT'" :disabled="locked || fieldsLocked" @click="selectDownloadSource('BOT')">机器人下载</button>
          </div>
        </div>
        <div v-if="!botMode">
          <h3>执行方式</h3>
          <div class="segmented" role="group" aria-label="执行方式">
            <button type="button" :aria-pressed="mode === 'ONCE'" :disabled="locked || fieldsLocked" @click="selectMode('ONCE')">一次性任务</button>
            <button type="button" :aria-pressed="mode === 'RULE'" :disabled="locked || fieldsLocked" @click="selectMode('RULE')">自动规则</button>
          </div>
        </div>
      </div>
      <DownloadCreationFields v-if="direction === 'download' && downloadSource === 'POST'" v-model="downloadSelection" :date-filtering="mode === 'ONCE'" :authorized="authorized" :available="available" :account-id="accountId" :disabled="locked || fieldsLocked" @access-error="emit('accessError', $event)" />
      <UploadCreationFields v-else-if="direction === 'upload'" v-model="uploadSelection" :disabled="locked || fieldsLocked || !authorized || !available" />
      <div v-if="!authorized" class="notice warning" role="status">
        <span>请先连接 Telegram。</span><button type="button" class="btn" :disabled="locked" @click="settings">前往设置</button>
      </div>
      <p v-else-if="!available" class="notice warning" role="status">本机服务暂不可用。</p>
      <p v-if="reviewError" class="notice warning" role="alert">{{ reviewError }}</p>
    </section>

    <section v-show="reviewOpen" ref="review" class="creation-review" tabindex="-1" aria-label="预览与确认">
      <dl v-if="!botMode" class="creation-context">
        <dt>来源</dt><dd :title="summary.source">{{ summary.source }}</dd>
        <dt>{{ direction === 'download' ? '保存至' : '发送至' }}</dt><dd :title="summary.target">{{ summary.target }}</dd>
      </dl>
      <NewTransfer v-if="!botMode && mode==='ONCE'" ref="onceTransfer" :key="contextKey+':'+direction" :embedded="true" :selection="downloadSelection" :upload-selection="uploadSelection" :action-target="actionTarget" :active="reviewOpen" :initial-direction="direction" :authorized="authorized" :available="available" :account-id="accountId" @stage="creationStage=$event" @fields-locked="fieldsLocked=$event" @locked="onLocked" @close="close" @settings="settings" @tasks="emit('tasks',$event)" @access-error="emit('accessError',$event)" />
      <DownloadRules v-else-if="!botMode && direction==='download'" :key="contextKey" :selection="downloadSelection" :action-target="actionTarget" :active="reviewOpen" :create-only="true" :embedded="true" :authorized="authorized" :available="available" :account-id="accountId" @locked="onLocked" @saved="saved" @close="close" @access-error="emit('accessError',$event)" />
      <RuleWorkspace v-else-if="!botMode" :key="contextKey" :selection="uploadSelection" :action-target="actionTarget" :active="reviewOpen" :create-only="true" :embedded="true" :authorized="authorized" :available="available" :account-id="accountId" @locked="onLocked" @saved="saved" @close="close" @access-error="emit('accessError',$event)" />
    </section>
    <BotDownload v-if="botMode" :key="contextKey+':bot'" :action-target="actionTarget" :default-download-directory="defaultDownloadDirectory" :authorized="authorized" :available="available" :account-id="accountId" @stage="creationStage=$event" @locked="onLocked" @tasks="emit('tasks',$event)" @access-error="emit('accessError',$event)" />

    <template #footer>
      <div class="creation-footer" :class="{ 'with-details': reviewOpen && !botMode && (creationStage !== 'preview' || mode === 'RULE'), 'bot-footer': botMode }">
        <div class="creation-footer-controls">
          <button v-if="reviewOpen" class="btn quiet" type="button" :disabled="locked || fieldsLocked" @click="backToParameters">修改参数</button>
          <button class="btn" type="button" :disabled="locked" @click="close">{{ reviewOpen || botMode ? '关闭' : '取消' }}</button>
          <button v-if="!reviewOpen && !botMode" class="btn primary" type="button" :disabled="!canReview" @click="startReview">
            {{ mode === 'RULE' ? '核对规则' : '预览内容' }}<AppIcon name="arrow" />
          </button>
        </div>
        <div :id="actionMountId" v-show="reviewOpen || botMode" class="creation-action-mount" />
      </div>
    </template>
  </RuleFormDialog>
</template>

<style scoped>
.creation-steps {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 12px;
  margin: 0 0 22px;
  padding: 0;
  list-style: none;
  color: var(--muted);
  font-size: var(--text-xs);
}
.creation-steps li {
  display: flex;
  align-items: center;
  gap: 5px;
  min-width: 0;
  padding: 7px 0 0;
  border-top: 2px solid var(--line);
}
.creation-steps .icon { width: 14px; height: 14px; }
.creation-steps .current { border-color: var(--accent); color: var(--accent); font-weight: 700; }
.creation-steps .complete { border-color: var(--accent-line); color: var(--accent); }
.creation-purpose, .creation-options {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 12px;
  margin-bottom: 20px;
}
.creation-purpose > button {
  position: relative;
  display: flex;
  align-items: center;
  gap: 10px;
  min-width: 0;
  padding: 12px;
  text-align: left;
  border: 1px solid var(--line-strong);
  border-radius: var(--radius);
  background: var(--surface);
}
.creation-purpose strong { flex: 1; min-width: 0; font-weight: 650; }
.creation-purpose > button:hover:enabled,
.creation-purpose > button[aria-pressed="true"] { border-color: var(--accent); background: var(--accent-wash); }
.purpose-icon {
  display: grid;
  place-items: center;
  width: 36px;
  height: 36px;
  flex: none;
  border-radius: var(--control-radius);
  color: var(--accent);
  background: var(--surface-subtle);
}
.creation-purpose > button > .icon { color: var(--accent); width: 15px; height: 15px; }
.creation-purpose > button { transition: background-color var(--motion-fast), border-color var(--motion-fast); }
.creation-options h3 { font-size: var(--text-sm); margin: 0 0 8px; }
.creation-context {
  display: grid;
  grid-template-columns: max-content minmax(0, 1fr);
  align-items: baseline;
  gap: 5px 16px;
  margin: 0 0 18px;
  padding: 12px 14px;
  border: 1px solid var(--line);
  border-radius: var(--control-radius);
  background: var(--surface-subtle);
  font-size: var(--text-sm);
}
.creation-context dt { color: var(--muted); }
.creation-context dd { margin: 0; min-width: 0; overflow-wrap: anywhere; }
.creation-action-mount:empty { display: none; }
.creation-action-mount { min-width: 0; max-width: 100%; }
.creation-footer { display: flex; align-items: center; justify-content: flex-end; gap: 10px; flex-wrap: wrap; }
.creation-footer-controls { display: flex; gap: 8px; flex-wrap: wrap; justify-content: flex-end; }
.creation-footer.bot-footer > .creation-action-mount:not(:empty) { flex: 1 1 300px; }
.creation-footer.with-details > .creation-action-mount:not(:empty) { order: -1; flex-basis: 100%; }
@media (max-width: 530px) {
  .creation-steps { margin-bottom: var(--space-4); }
  .creation-purpose, .creation-options { gap: var(--space-2); margin-bottom: var(--space-3); }
  .creation-purpose > button { gap: 6px; min-height: 58px; padding: 8px; }
  .creation-purpose > button > .icon { position: absolute; top: 4px; right: 4px; width: 12px; height: 12px; }
  .creation-purpose strong { font-size: var(--text-sm); }
  .purpose-icon { width: 24px; height: 24px; }
  .purpose-icon .icon { width: var(--icon-sm); height: var(--icon-sm); }
  .creation-options { grid-template-columns: minmax(0, 1fr); }
  .creation-options > div { display: grid; grid-template-columns: 4.2em minmax(0, 1fr); align-items: center; gap: var(--space-2); }
  .creation-options h3 { margin: 0; }
}
</style>
