<script setup lang="ts">
import { computed, getCurrentInstance, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { api, ApiError } from '../api'
import type { Media } from '../library'
import { mediaTypes, selectedPreviewMedia, validDownloadPreview, type DownloadPreview } from '../downloadPreview'
import AppIcon from './AppIcon.vue'
import MediaCollection from './MediaCollection.vue'
import MediaViewSwitch from './MediaViewSwitch.vue'
import InfiniteLoad from './InfiniteLoad.vue'
import { validTask, type CreateDownload, type DownloadTask } from '../downloadTasks'
import UploadPreparation from './UploadPreparation.vue'
import DownloadChannelPreview from './DownloadChannelPreview.vue'
import type { TaskCategory } from '../taskCategories'
import type { CreationStage, DownloadCreationSelection, UploadCreationSelection } from '../transferCreation'

const props = defineProps<{ authorized: boolean; available: boolean; accountId: string | null; active?:boolean; embedded?:boolean; initialDirection?:'download'|'upload'; selection?:DownloadCreationSelection; uploadSelection?:UploadCreationSelection; actionTarget?:string; previewOnly?: boolean; browseSource?: { sourceMode?: 'CHANNEL' | 'POST'; source: string; tags: string; keywords: string } }>()
const emit = defineEmits<{ close: []; settings: []; tasks: [category: TaskCategory]; accessError: [cause: ApiError]; locked:[value:boolean]; fieldsLocked:[value:boolean]; stage:[value:CreationStage] }>()
const childStage=ref<CreationStage>('preview')
const dialog = ref<HTMLDialogElement | null>(null)
const uploadPreparation = ref<InstanceType<typeof UploadPreparation> | null>(null)
const channelPreview = ref<InstanceType<typeof DownloadChannelPreview> | null>(null)
const sourceFormId='download-preview-form-'+(getCurrentInstance()?.uid??'standalone')
const direction = ref<'download' | 'upload'>(props.initialDirection??'download')
const downloadSourceKind = ref<'post'|'channel'>(props.selection ? props.selection.entry==='POST'?'post':'channel' : props.previewOnly && props.browseSource?.sourceMode !== 'POST' ? 'channel' : 'post')
const channelDownloadLocked=ref(false)
const channelTransitionLocked=ref(false),uploadTransitionLocked=ref(false)
const channelFieldsLocked=ref(false),uploadFieldsLocked=ref(false)
const link = ref(props.selection?.entry==='POST'?props.selection.source:props.previewOnly && props.browseSource?.sourceMode === 'POST' ? props.browseSource.source : '')
const preview = ref<DownloadPreview | null>(null)
const collectedMedia = ref<Media[]>([])
const originPages = ref<Record<string, number>>({})
const mediaView = ref<'list' | 'cards'>('list')
const autoEpoch = ref(0)
const selectedTypes = ref<Media['type'][]>(props.selection?[...props.selection.types]:props.previewOnly ? mediaTypes.map(item => item.type) : ['VIDEO'])
const allTypesSelected = computed(() => mediaTypes.every(item => selectedTypes.value.includes(item.type)))
const includeMain = ref(props.selection?.includeMain??!!props.previewOnly)
const busy = ref(false)
const error = ref('')
const needsPreview = ref(false)
const targetDirectory = ref(props.selection?.targetDirectory??'')
const excludedKeys = ref<string[]>([])
const manualSelection = ref<string[] | null>(null)
const creating = ref(false), createUncertain = ref(false)
const createError = ref('')
const createdTask = ref<DownloadTask | null>(null)
let frozenRequest: CreateDownload | null = null
const downloadLocked = computed(() => creating.value || createUncertain.value || !!createdTask.value || channelDownloadLocked.value)
const projectedStage=computed<CreationStage>(()=>direction.value==='upload'||downloadSourceKind.value==='channel'?childStage.value:createdTask.value?'complete':preview.value||creating.value||createUncertain.value?'confirm':'preview')
watch(projectedStage,value=>{if(props.embedded)emit('stage',value)},{immediate:true,flush:'sync'})
const canAccess = computed(() => props.authorized && props.available && !!props.accountId)
watch([creating,createUncertain,channelTransitionLocked,uploadTransitionLocked],()=>{
  if(props.embedded)emit('locked',creating.value||createUncertain.value||channelTransitionLocked.value||uploadTransitionLocked.value)
},{immediate:true,flush:'sync'})
watch([busy,downloadLocked,channelFieldsLocked,uploadFieldsLocked],()=>{
  if(props.selection||props.uploadSelection)emit('fieldsLocked',direction.value==='upload'?uploadFieldsLocked.value:busy.value||downloadLocked.value||channelFieldsLocked.value)
},{immediate:true,flush:'sync'})
const items = computed(() => selectedPreviewMedia(preview.value?.comments ? {
  ...preview.value, comments: { ...preview.value.comments, media: collectedMedia.value },
} : preview.value, selectedTypes.value, includeMain.value))
const commentMatches = computed(() => items.value.filter(item => item.source === 'COMMENT').length)
const mainMatches = computed(() => items.value.filter(item => item.source === 'MAIN').length)
const selectedDownloadKeys = computed(() => items.value.filter(item => manualSelection.value === null ? !excludedKeys.value.includes(item.key) : manualSelection.value.includes(item.key)).map(item => item.key))
const emptyText = computed(() => !selectedTypes.value.length
  ? includeMain.value ? '未选择评论媒体类型，当前仅显示主帖自身媒体。' : '未选择媒体类型，请选择要浏览的评论媒体。'
  : preview.value?.exhausted
  ? '已读范围没有符合条件的媒体，评论历史已读到边界。'
  : preview.value?.canContinue ? '已读范围没有符合条件的媒体。向下滚动继续读取，零媒体不表示评论读完。'
    : '当前预览没有符合条件的媒体，评论范围尚未核全，请查看上方提示。')
let generation = 0
let disposed = false

function toggleType(type: Media['type']) {
  if (busy.value || downloadLocked.value) return
  selectedTypes.value = selectedTypes.value.includes(type)
    ? selectedTypes.value.filter(item => item !== type) : [...selectedTypes.value, type]
}
function toggleAllTypes() {
  if (busy.value || downloadLocked.value) return
  selectedTypes.value = allTypesSelected.value ? [] : mediaTypes.map(item => item.type)
}
function continueBrowsing() { autoEpoch.value++ }
function loadMore() {
  if (!selectedTypes.value.length) return
  if (!busy.value && !needsPreview.value && !downloadLocked.value && preview.value?.canContinue) void readPreview(true)
}
function toggleDownload(key: string) {
  if (props.previewOnly || downloadLocked.value) return
  const list = manualSelection.value ?? excludedKeys.value
  const result = list.includes(key) ? list.filter(item => item !== key) : [...list, key]
  if (manualSelection.value === null) excludedKeys.value = result; else manualSelection.value = result
}
function resetDownload() { creating.value = false; createUncertain.value = false; createError.value = ''; createdTask.value = null; frozenRequest = null; excludedKeys.value = []; manualSelection.value = null }
async function createDownload(retry = false) {
  if (props.previewOnly || creating.value || !canAccess.value || !preview.value || createdTask.value) return
  if (!retry) {
    if (downloadLocked.value || !targetDirectory.value.trim() || !selectedDownloadKeys.value.length) return
    frozenRequest = { operationId: crypto.randomUUID(), sourceId: preview.value.id, mediaKeys: [...selectedDownloadKeys.value], includeMain: includeMain.value, targetDirectory: targetDirectory.value.trim() }
  }
  if (!frozenRequest) return
  const request = generation, account = props.accountId, wasUncertain = createUncertain.value
  creating.value = true; createError.value = ''
  try {
    const result = await api<DownloadTask>('/transfers/download/tasks', { method: 'POST', timeout: 120000, body: frozenRequest })
    if (disposed || request !== generation || account !== props.accountId) return
    if (!validTask(result)) throw new Error('任务创建回执无法确认。')
    createdTask.value = result; createUncertain.value = false
  } catch (cause) {
    if (disposed || request !== generation) return
    // A later rejected retry cannot disprove an earlier request that may still commit.
    if (!wasUncertain && cause instanceof ApiError && cause.status === 400 && cause.code === 'CREATION_REJECTED') {
      frozenRequest = null; createUncertain.value = false; createError.value = ''
      preview.value = null; collectedMedia.value = []; originPages.value = {}; needsPreview.value = false
      error.value = cause.message + ' 本次未创建任务，可修改设置后重新预览。'
    } else { createUncertain.value = true; createError.value = (cause instanceof Error ? cause.message : '创建未完成。') + ' 请先核对任务；重试将使用同一操作号。' }
    if (cause instanceof ApiError && [401, 403].includes(cause.status)) emit('accessError', cause)
  } finally { if (!disposed && request === generation) creating.value = false }
}
async function lookupDownload() {
  if (props.previewOnly || !frozenRequest || creating.value || !canAccess.value) return
  const request = generation; creating.value = true
  try {
    const result = await api<{ task: DownloadTask | null }>('/transfers/download/tasks/by-operation/' + frozenRequest.operationId)
    if (disposed || request !== generation) return
    if (result.task && validTask(result.task)) { createdTask.value = result.task; createUncertain.value = false; createError.value = '' }
    else createError.value = '尚未查到任务；后台可能仍在准备。可稍后核对，或重试相同创建请求。'
  } catch { if (!disposed && request === generation) createError.value = '任务状态核对未完成，请到任务中心刷新查看。' }
  finally { if (!disposed && request === generation) creating.value = false }
}
async function readPreview(next = false) {
  if (!canAccess.value || busy.value || downloadLocked.value || !props.accountId) return
  const previous = next ? preview.value : null
  if (next && (!previous?.canContinue || needsPreview.value)) return
  if (!next && !link.value.trim()) { error.value = '请填写频道主帖链接。'; return }
  const account = props.accountId, currentLink = link.value, request = ++generation
  const isCurrent = () => !disposed && request === generation && canAccess.value && props.accountId === account && link.value === currentLink
  busy.value = true; error.value = ''; needsPreview.value = false
  if (!next) { preview.value = null; collectedMedia.value = []; originPages.value = {}; continueBrowsing() }
  try {
    const result = await api<DownloadPreview>(next ? '/transfers/download/preview/next' : '/transfers/download/preview', {
      method: 'POST', timeout: 120000,
      body: next && previous ? { id: previous.id, cursor: previous.comments?.nextCursor, pageNumber: previous.pageNumber } : { link: currentLink.trim() },
    })
    if (!isCurrent()) return
    if (!validDownloadPreview(result, account, previous ?? undefined)) throw new Error('来源预览回执无法确认。')
    const merged = new Map(collectedMedia.value.map(item => [item.key, item]))
    const origins = { ...originPages.value }
    for (const media of result.comments?.media ?? []) { merged.set(media.key, media); origins[media.key] = result.pageNumber }
    collectedMedia.value = [...merged.values()]; originPages.value = origins
    preview.value = result
  } catch (cause) {
    if (!isCurrent()) return
    needsPreview.value = true
    error.value = (cause instanceof Error ? cause.message : '来源读取未完成。') + ' 请重新预览来源，不会自动重试。'
    if (cause instanceof ApiError && [401, 403].includes(cause.status)) emit('accessError', cause)
  } finally { if (isCurrent()) busy.value = false }
}
function startPreview() {
  if (!canAccess.value) return
  if (direction.value === 'upload') return uploadPreparation.value?.startPreview()
  if (downloadSourceKind.value === 'channel') return channelPreview.value?.startPreview()
  if (!preview.value) return readPreview()
}
defineExpose({ startPreview })

function resetPreview() { generation++; busy.value = false; preview.value = null; collectedMedia.value = []; originPages.value = {}; error.value = ''; needsPreview.value = false; resetDownload(); continueBrowsing() }
function backToChannel() {
  if (downloadLocked.value || !(props.selection&&props.selection.entry!=='POST')&&(!props.previewOnly||props.browseSource?.sourceMode==='POST')) return
  resetPreview()
  downloadSourceKind.value = 'channel'
}
async function openChannelPost(value:string){if(downloadLocked.value||busy.value)return;downloadSourceKind.value='post';link.value=value;await nextTick();await readPreview()}
watch(direction, resetPreview)
watch(downloadSourceKind, resetPreview)
watch(link, resetPreview)
watch([()=>props.selection?.entry,()=>props.selection?.source],()=>{
  if(!props.selection||downloadLocked.value)return
  resetPreview()
  downloadSourceKind.value=props.selection.entry==='POST'?'post':'channel'
  link.value=props.selection.entry==='POST'?props.selection.source:''
},{flush:'sync'})
watch([()=>props.selection?.tags,()=>props.selection?.keywords,()=>props.selection?.startDate,()=>props.selection?.endDate],()=>{
  if(!props.selection||props.selection.entry==='POST'||downloadLocked.value)return
  resetPreview();downloadSourceKind.value='channel'
},{flush:'sync'})
watch([()=>JSON.stringify(props.selection?.types),()=>props.selection?.includeMain,()=>props.selection?.targetDirectory],()=>{
  if(!props.selection||downloadLocked.value||busy.value)return
  selectedTypes.value=[...props.selection.types];includeMain.value=props.selection.includeMain;targetDirectory.value=props.selection.targetDirectory
},{flush:'sync'})
watch([() => props.authorized, () => props.available, () => props.accountId], (value, previous) => {
  const identityChanged=!previous||value[0]!==previous[0]||value[2]!==previous[2]
  if(identityChanged){resetPreview();if(previous&&props.accountId!==previous[2])link.value='';return}
  generation++;busy.value=false;continueBrowsing()
  if(frozenRequest&&(creating.value||createUncertain.value||createdTask.value)){
    if(!createdTask.value){createUncertain.value=true;creating.value=false;createError.value='连接中断，已保留创建请求；恢复连接后请核对任务，不会自动重复创建。'}
    return
  }
  preview.value=null;collectedMedia.value=[];originPages.value={};needsPreview.value=false;error.value=''
})
onMounted(() => { if(!props.embedded)dialog.value?.showModal(); if (props.previewOnly && downloadSourceKind.value === 'post') void readPreview() })
onBeforeUnmount(() => { disposed = true; generation++; if(props.selection||props.uploadSelection)emit('fieldsLocked',false); if(!props.embedded)dialog.value?.close() })
</script>

<template>
  <component :is="embedded?'section':'dialog'" ref="dialog" class="transfer-dialog" :class="{embedded}" :aria-labelledby="embedded?undefined:'transfer-heading'" @cancel.prevent="emit('close')">
    <header v-if="!embedded" class="transfer-heading"><div><h2 id="transfer-heading">{{ previewOnly ? '浏览帖子' : '新建传输' }}</h2></div><button class="icon-btn" :aria-label="previewOnly ? '关闭帖子浏览' : '关闭新建传输'" @click="emit('close')"><AppIcon name="close" /></button></header>
    <div v-if="!previewOnly&&!embedded" class="transfer-direction"><button type="button" :class="{ selected: direction === 'download' }" :aria-pressed="direction === 'download'" :disabled="busy || downloadLocked" @click="direction = 'download'">下载</button><button type="button" :class="{ selected: direction === 'upload' }" :aria-pressed="direction === 'upload'" :disabled="busy || downloadLocked" @click="direction = 'upload'">上传准备</button></div>
    <UploadPreparation v-if="!previewOnly && direction === 'upload'" ref="uploadPreparation" :selection="uploadSelection" :action-target="actionTarget" :authorized="authorized" :available="available" :account-id="accountId" @stage="childStage=$event" @fields-locked="uploadFieldsLocked=$event" @transition-locked="uploadTransitionLocked=$event" @settings="emit('settings')" @tasks="emit('tasks', 'upload')" @access-error="emit('accessError', $event)" />
    <template v-else>
    <div v-if="!previewOnly&&!selection" class="download-source-kind" role="group" aria-label="下载来源方式"><button type="button" :aria-pressed="downloadSourceKind==='post'" :class="{selected:downloadSourceKind==='post'}" :disabled="busy||downloadLocked" @click="downloadSourceKind='post'">主帖链接</button><button type="button" :aria-pressed="downloadSourceKind==='channel'" :class="{selected:downloadSourceKind==='channel'}" :disabled="busy||downloadLocked" @click="downloadSourceKind='channel'">频道扫描预览</button></div>
    <button v-if="(selection&&selection.entry!=='POST'||previewOnly&&browseSource?.sourceMode!=='POST')&&downloadSourceKind==='post'" class="btn browse-back" :disabled="downloadLocked" @click="backToChannel">返回帖子列表</button>
    <DownloadChannelPreview v-show="downloadSourceKind==='channel'" ref="channelPreview" :selection="selection" :action-target="downloadSourceKind==='channel'?actionTarget:undefined" :active="active!==false&&downloadSourceKind==='channel'" :authorized="authorized" :available="available" :account-id="accountId" :read-only="previewOnly" :initial-source="previewOnly && browseSource?.sourceMode !== 'POST' ? browseSource : undefined" @stage="childStage=$event" @open-post="openChannelPost" @locked="channelDownloadLocked=$event" @fields-locked="channelFieldsLocked=$event" @transition-locked="channelTransitionLocked=$event" @tasks="emit('tasks', 'batches')" @access-error="emit('accessError',$event)" />
    <template v-if="downloadSourceKind==='post'">
    <p v-if="!previewOnly&&!selection" class="transfer-intro">输入可访问的主帖链接，读取评论媒体。</p>
    <div v-if="!canAccess" class="notice warning" role="status"><span>{{ authorized ? '本机连接暂不可用，请恢复连接后重新预览。' : '请先连接 Telegram，再预览下载来源。' }}</span><button v-if="!authorized" class="btn" @click="emit('settings')">前往设置</button></div>
    <form v-if="!selection" :id="sourceFormId" class="transfer-source" @submit.prevent="readPreview()"><label for="transfer-link">频道主帖链接</label><div><input id="transfer-link" v-model="link" class="input" type="url" placeholder="https://t.me/…" autocomplete="off" spellcheck="false" :disabled="busy || !canAccess || downloadLocked" :readonly="previewOnly" required /><Teleport :to="actionTarget||'body'" :disabled="!actionTarget||!!preview||previewOnly" defer><div class="creation-primary-actions"><button class="btn" :class="{'primary':!actionTarget||!preview}" type="submit" :form="sourceFormId" :disabled="busy || !canAccess || downloadLocked || !link.trim()"><AppIcon name="search" />{{ busy ? '正在读取…' : previewOnly ? '刷新帖子' : preview || needsPreview ? '重新预览来源' : '预览下载来源' }}</button></div></Teleport></div><small>读取这一条主帖，评论随滚动继续加载；不会自动加入频道或保存到资源库。</small></form>
    <Teleport v-else :to="actionTarget||'body'" :disabled="!actionTarget||!!preview||previewOnly" defer><div class="download-select-tools creation-primary-actions"><button class="btn" :class="{'primary':!actionTarget||!preview}" :disabled="busy||!canAccess||downloadLocked||!link.trim()" @click="readPreview()"><AppIcon name="search" />{{busy?'正在读取…':preview||needsPreview?'重新预览来源':'预览下载来源'}}</button></div></Teleport>
    <div v-if="error" class="notice danger" role="alert">{{ error }}</div>
    <template v-if="preview">
      <div class="transfer-context"><div><small>{{ preview.post.channelTitle }}</small><strong>{{ preview.post.title }}</strong></div><span class="status-pill" :class="preview.post.mainCoverage === 'COMPLETE' ? 'green' : 'neutral'">{{ preview.post.mainCoverage === 'COMPLETE' ? '主帖范围已核全' : '主帖范围待核实' }}</span></div>
      <div v-if="preview.warnings.length" class="transfer-warnings" role="status"><p v-for="warning in preview.warnings" :key="warning">{{ warning }}</p></div>
      <fieldset v-if="!selection" class="transfer-filters" :disabled="busy || downloadLocked"><legend>评论媒体类型 · 可多选</legend><div class="filter-chips"><button type="button" :class="{ selected: allTypesSelected }" :aria-pressed="allTypesSelected" @click="toggleAllTypes">全部</button><button v-for="item in mediaTypes" :key="item.type" type="button" :class="{ selected: selectedTypes.includes(item.type) }" :aria-pressed="selectedTypes.includes(item.type)" @click="toggleType(item.type)">{{ item.label }}</button></div><label class="transfer-include"><input v-model="includeMain" type="checkbox" />包含主帖自身全部媒体</label></fieldset>
      <div class="transfer-page-bar"><span>{{ preview.comments ? `本次已读取 ${preview.observedMessages} 条评论消息` : '当前未取得可读取的评论线程' }}</span><strong>{{ preview.exhausted ? '评论历史已到边界' : preview.canContinue ? '向下滚动继续读取' : '评论范围尚未核全' }}</strong></div>
      <div class="transfer-browse-bar"><p class="transfer-count">已展示评论媒体 {{ commentMatches }} 个<span v-if="includeMain"> · 主帖媒体 {{ mainMatches }} 个</span></p><MediaViewSwitch v-model="mediaView" /></div>
      <Teleport :to="actionTarget||'body'" :disabled="!actionTarget" defer><section v-if="!previewOnly" class="download-create" aria-label="创建下载任务"><div class="download-select-tools"><span>已勾选 {{ selectedDownloadKeys.length }} 个</span><button class="btn" :disabled="downloadLocked" @click="manualSelection = null; excludedKeys = []">全选已加载</button><button class="btn" :disabled="downloadLocked" @click="manualSelection = []">清空选择</button></div><template v-if="!selection"><label for="download-directory">保存根目录</label><input id="download-directory" v-model="targetDirectory" class="input" placeholder="例如 D:\TelegramDownloads" autocomplete="off" :disabled="downloadLocked" /></template><p>任务仅包含本次勾选的媒体；重复媒体也会下载，校验后单独放入指定目录下的“重复媒体”文件夹。</p><button v-if="!createdTask && !createUncertain" class="btn primary" :disabled="busy || creating || !targetDirectory.trim() || !selectedDownloadKeys.length || !canAccess" @click="createDownload()">{{ creating ? '正在准备下载任务…' : `创建并开始下载（${selectedDownloadKeys.length}）` }}</button><div v-if="createError" class="notice warning" role="alert">{{ createError }}</div><div v-if="createUncertain" class="download-select-tools"><button class="btn" :disabled="creating" @click="lookupDownload">核对下载任务</button><button class="btn" :disabled="creating" @click="createDownload(true)">重试相同创建请求</button></div><div v-if="createdTask" class="notice success" role="status"><span>下载任务已保存，包含 {{ createdTask.total }} 个文件。<template v-if="createdTask.skipped">历史已下载，跳过 {{ createdTask.skipped }} 个。</template></span><button class="btn" @click="emit('tasks', 'download')">查看任务</button></div></section></Teleport>
      <MediaCollection :items="items" :layout="mediaView" :empty-text="emptyText" :post-key="preview.post.key" :account-id="accountId" :download-preview-id="preview.id" :origins="originPages" :version="0" :authorized="authorized" :available="canAccess && !needsPreview" :selectable="!previewOnly" :selected-keys="selectedDownloadKeys" :selection-disabled="downloadLocked" @toggle-media="toggleDownload" />
      <InfiniteLoad :has-more="preview.canContinue" :busy="busy" :blocked="needsPreview || downloadLocked || !canAccess || !selectedTypes.length" :version="preview.pageNumber + ':' + autoEpoch" :context="preview.id + ':' + mediaView + ':' + selectedTypes.join(',') + ':' + includeMain" @load="loadMore" />
      <details class="transfer-text"><summary>主帖全文</summary><p>{{ preview.post.text || '主帖没有文字' }}</p></details>
    </template>
    <footer v-if="!actionTarget" class="transfer-footer"><span v-if="!embedded">预览不会写入业务索引；关闭或重启后请重新预览。</span><button type="button" class="btn" :disabled="embedded&&(creating||createUncertain||channelTransitionLocked||uploadTransitionLocked)" @click="emit('close')">{{embedded?'取消':'关闭预览'}}</button></footer>
    </template>
    <footer v-else-if="!actionTarget" class="transfer-footer"><span v-if="!embedded">{{ previewOnly ? '仅浏览规则来源，不创建下载任务。' : '扫描和准备清单只读；确认“创建并开始批量下载”后才下载原媒体。' }}</span><button type="button" class="btn" :disabled="embedded&&(creating||createUncertain||channelTransitionLocked||uploadTransitionLocked)" @click="emit('close')">{{embedded?'取消':'关闭预览'}}</button></footer>
    </template>
  </component>
</template>

<style scoped>
.transfer-dialog.embedded{width:auto;max-width:none;max-height:none;overflow:visible;border:0;border-radius:0;padding:0;box-shadow:none;margin:0;background:transparent}
.download-source-kind{display:flex;gap:6px;margin:18px 0}.download-source-kind button{padding:8px 13px;border:1px solid var(--line);border-radius: var(--control-radius);background:white;color:var(--muted);font-size: var(--text-xs)}.download-source-kind button.selected{background:var(--ink);color:white;border-color:var(--ink)}
.transfer-direction>button{display:flex;gap:7px;align-items:center;padding:7px 12px;border:1px solid var(--line);border-radius: var(--control-radius);background:var(--surface);color:var(--muted);font-size: var(--text-xs);cursor:pointer}.transfer-direction>button:disabled{opacity:.5;cursor:default}
.download-create{padding:14px;background:var(--surface-subtle);border:1px solid var(--line);border-radius: var(--control-radius);margin:15px 0}.download-select-tools{display:flex;align-items:center;gap:8px;flex-wrap:wrap;font-size: var(--text-xs);color:var(--muted);margin-bottom:12px}.download-select-tools .btn{min-height: var(--control-height);font-size: var(--text-xs);padding:4px 7px}.download-create>label{display:block;font-size: var(--text-xs);margin:10px 0 7px}.download-create>p{font-size: var(--text-xs);line-height:1.9;color:var(--muted);margin:8px 0 12px}.download-create>.btn{font-size: var(--text-xs)}.download-create .notice{margin-top:12px}
.transfer-browse-bar{display:flex;justify-content:space-between;gap:15px;align-items:center;margin:12px 0}.transfer-browse-bar .transfer-count{margin:0}
.source-media-cell{display:flex;align-items:flex-start;gap:10px}.source-media-image{position:relative;flex:0 0 80px;width:80px;height:60px;display:grid;place-items:center;border-radius: var(--control-radius);background:var(--surface-subtle)}.source-media-image>.icon{width:24px;height:24px;color:var(--muted)}.source-media-text{min-width:0;flex:1}.source-video-marker{position:absolute;right:4px;bottom:4px;pointer-events:none;width:0;height:0;border-top:4px solid transparent;border-bottom:4px solid transparent;border-left:6px solid var(--surface);filter:drop-shadow(0 1px 1px var(--ink))}
.transfer-dialog{width:min(900px,calc(100vw - 32px));max-width:none;max-height:calc(100vh - 40px);overflow:auto;border:1px solid var(--line);border-radius: var(--radius);padding:25px 28px;color:var(--muted);background:var(--surface);box-shadow:var(--dialog-shadow)}.transfer-dialog::backdrop{background:var(--scrim)}.transfer-heading{display:flex;justify-content:space-between;align-items:center}.transfer-heading h2{font-size:21px;margin:4px 0 0;color:var(--ink)}.transfer-direction{display:flex;align-items:center;gap:18px;margin:22px 0 13px;font-size: var(--text-xs)}.transfer-direction>span{display:flex;gap:7px;align-items:center;padding:7px 12px}.transfer-direction .selected{background:var(--ink);color:var(--surface);border-radius: var(--control-radius)}.unavailable{color:var(--muted)}.transfer-intro{font-size: var(--text-xs);line-height:1.9;margin-bottom:12px;color:var(--muted)}.transfer-limit{display:flex;gap:6px;align-items:flex-start;padding:10px;background:var(--surface-subtle);border-radius: var(--control-radius);font-size: var(--text-xs);line-height:1.8}.transfer-limit>.icon{width:15px;flex-shrink:0}.transfer-source{margin:20px 0}.transfer-source>label{display:block;font-size: var(--text-xs);margin-bottom:8px}.transfer-source>div{display:flex;gap:9px}.transfer-source .input{flex:1;min-width:0}.transfer-source .btn{flex-shrink:0;font-size: var(--text-xs)}.transfer-source>small{display:block;font-size: var(--text-xs);line-height:1.9;color:var(--muted);margin-top:7px}.transfer-context{display:flex;justify-content:space-between;align-items:flex-start;gap:15px;padding:14px 0;border-top:1px solid var(--line)}.transfer-context>div{min-width:0}.transfer-context small{display:block;font-size: var(--text-xs);color:var(--muted)}.transfer-context strong{display:block;font-size: var(--text-sm);line-height:1.8;overflow-wrap:anywhere;margin-top:4px}.transfer-context>.status-pill{white-space:nowrap;flex-shrink:0}.transfer-warnings{padding:10px 13px;background:var(--warning-wash);border-left:2px solid var(--warning-line);font-size: var(--text-xs);line-height:1.9;color:var(--warning);margin-bottom:14px}.transfer-filters{border:0;padding:0;margin:16px 0}.transfer-filters legend{font-size: var(--text-xs);margin-bottom:9px}.transfer-filters .filter-chips{display:flex;gap:6px;flex-wrap:wrap}.filter-chips button{border:1px solid var(--line);background:var(--surface);border-radius: var(--control-radius);padding:6px 10px;color:var(--muted);font-size: var(--text-xs)}.filter-chips button.selected{background:var(--ink);color:var(--surface);border-color:var(--ink)}.transfer-include{display:flex;align-items:center;gap:7px;font-size: var(--text-xs);margin-top:13px}.transfer-include input{accent-color:var(--accent)}.transfer-page-bar{display:flex;align-items:center;gap:10px;flex-wrap:wrap;padding:10px 12px;background:var(--surface-subtle);border:1px solid var(--line);border-radius: var(--control-radius);font-size: var(--text-xs);line-height:1.8}.transfer-page-bar strong{font-weight:500;color:var(--muted)}.transfer-page-bar>.btn{margin-left:auto;font-size: var(--text-xs);min-height: var(--control-height)}.transfer-count{font-size: var(--text-xs);margin:14px 0 10px}.transfer-count>small{display:block;color:var(--muted);font-size: var(--text-xs);line-height:1.9}.transfer-empty{padding:28px 15px;text-align:center;font-size: var(--text-xs);line-height:1.9;background:var(--surface-subtle);color:var(--muted)}.transfer-table-scroll{overflow-x:auto;border:1px solid var(--line);border-radius: var(--control-radius)}.transfer-table-scroll table{width:100%;border-collapse:collapse;table-layout:fixed;min-width:440px;font-size: var(--text-xs)}.transfer-table-scroll th{text-align:left;background:var(--surface-subtle);color:var(--muted);font-size: var(--text-xs);font-weight:400;padding:10px}.transfer-table-scroll th:first-child{width:63%}.transfer-table-scroll th:last-child{width:17%}.transfer-table-scroll td{vertical-align:top;padding:11px 10px;border-top:1px solid var(--line);overflow-wrap:anywhere}.transfer-table-scroll td strong{font-weight:500}.transfer-table-scroll td p{white-space:pre-wrap;display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden;margin:5px 0;color:var(--muted)}.transfer-table-scroll td small{display:block;color:var(--muted);font-size: var(--text-xs);line-height:1.9}.transfer-table-scroll a{color:var(--muted);text-decoration:none}.transfer-text{margin:16px 0;font-size: var(--text-xs);color:var(--muted)}.transfer-text summary{cursor:pointer}.transfer-text p{white-space:pre-wrap;overflow-wrap:anywhere;line-height:1.9;padding:10px;background:var(--surface-subtle)}.transfer-footer{display:flex;align-items:center;gap:15px;justify-content:space-between;margin-top:23px;padding-top:16px;border-top:1px solid var(--line)}.transfer-footer>span{font-size: var(--text-xs);line-height:1.9;color:var(--muted)}.transfer-footer>.btn{flex-shrink:0;font-size: var(--text-xs)}.transfer-dialog :focus-visible{outline:2px solid var(--accent);outline-offset:3px}@media(max-width:600px){.transfer-dialog{padding:18px 16px;max-height:calc(100vh - 20px);width:calc(100vw - 20px)}.transfer-source>div{flex-direction:column}.transfer-context{flex-direction:column;gap:8px}.transfer-page-bar{flex-direction:column;align-items:flex-start}.transfer-page-bar>.btn{margin-left:0}.transfer-footer{align-items:flex-start}.transfer-heading h2{font-size: var(--text-heading)}}
</style>
