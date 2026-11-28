<script setup lang="ts">
import AppIcon from './AppIcon.vue'
import {computed,nextTick,onBeforeUnmount,ref,watch} from 'vue'
import {api,ApiError} from '../api'
import type {TaskCategory} from '../taskCategories'
import {formatMediaBytes} from '../library'
import {validCenterPage,validPauseReceipt,canDeleteCenterTask,validCenterDelete,centerStateLabels,centerPhaseLabels,centerActionLabel,centerProgress,centerEta,centerRetrySummary,centerScanScope,centerScanHint,registeredScan,validScanDetail,type ScanDetail,type CenterKind,type CenterStatus,type CenterPage,type CenterRow,type PauseReceipt} from '../taskCenter'
import UploadTasks from './UploadTasks.vue'
import DownloadTasks from './DownloadTasks.vue'
import DownloadBatches from './DownloadBatches.vue'
import RuleDownloadTasks from './RuleDownloadTasks.vue'
const props=withDefaults(defineProps<{authorized:boolean;available:boolean;accountId:string|null;active?:boolean;category?:TaskCategory;refreshVersion?:number}>(),{active:true})
const emit=defineEmits<{accessError:[cause:ApiError];'update:category':[value:TaskCategory]}>()
const categoryKind=(category:TaskCategory|undefined):CenterKind=>category==='upload'?'upload':category==='scan'?'scan':category==='download'||category==='batches'?'download':'all'
const selected=ref<CenterKind>(categoryKind(props.category)),status=ref<CenterStatus>('all'),offset=ref(0),limit=20
const page=ref<CenterPage|null>(null),loading=ref(false),error=ref(''),notice=ref(''),busy=ref(''),detail=ref<CenterRow|null>(null),detailRefresh=ref(0)
const cachedDetails=ref<CenterRow[]>([])
const deleteDialog=ref<HTMLDialogElement|null>(null),deleteConfirmation=ref<{row:CenterRow;generation:number;account:string|null}|null>(null)
const deleteUnknown=ref<Record<string,boolean>>({})
const scanDetails=ref<Record<string,ScanDetail>>({}),scanErrors=ref<Record<string,string>>({}),scanLoading=ref('')
let scanRequest=0
const pauseOperation=ref(''),pauseReceipt=ref<PauseReceipt|null>(null),pauseUnknown=ref(false),pausePending=ref(false)
type PauseScope = { uploads: number; downloads: number; uploadRules: number; downloadRules: number; scans: number }
const pauseDialog = ref<HTMLDialogElement | null>(null)
const pauseScope = ref<PauseScope | null>(null)
const pauseScopeError = ref('')
let pauseScopeRequest = 0
let disposed=false,generation=0,actionRequest=0,pending=false,queued=false,timer:ReturnType<typeof setTimeout>|undefined
const tabs:{id:CenterKind;label:string}[]=[{id:'all',label:'全部'},{id:'upload',label:'上传'},{id:'download',label:'下载'},{id:'scan',label:'扫描'}]
const statuses:{id:Exclude<CenterStatus,'all'>;label:string;description?:string}[]=[{id:'active',label:'进行中'},{id:'attention',label:'需要处理'},{id:'waiting',label:'等待 / 暂停'},{id:'completed',label:'已结束',description:'包括已完成和已取消的任务；以每行具体状态为准。'}]
const ready=()=>!disposed&&props.active!==false&&props.authorized&&props.available&&!!props.accountId
const current=(context:number,account:string|null)=>ready()&&context===generation&&account===props.accountId
const pageNumber=computed(()=>Math.floor(offset.value/limit)+1),pageCount=computed(()=>Math.max(1,Math.ceil((page.value?.total??0)/limit)))
function stop(){clearTimeout(timer);timer=undefined}
function access(cause:unknown){if(cause instanceof ApiError&&[401,403].includes(cause.status))emit('accessError',cause)}
function schedule(){stop();if(ready()&&!busy.value&&!pausePending.value&&!pending&&!deleteConfirmation.value)timer=setTimeout(()=>void load(true),3000)}
async function load(quiet=false){
  if(!ready())return;if(pending){queued=true;return}pending=true;stop();const context=generation,account=props.accountId,start=offset.value,kind=selected.value,filter=status.value
  if(!quiet)loading.value=true
  try{const result=await api<CenterPage>(`/transfers/center?kind=${kind}&status=${filter}&limit=${limit}&offset=${start}`)
    if(!current(context,account))return;if(!validCenterPage(result))throw new Error('任务汇总回执无法确认，请刷新核对。')
    if(start>0&&start>=result.total){offset.value=Math.max(0,Math.floor(Math.max(0,result.total-1)/limit)*limit);queued=true;return}
    page.value=result;error.value='';deleteUnknown.value={};if(deleteConfirmation.value&&!currentDeleteRow(deleteConfirmation.value.row)){clearDeleteConfirmation();notice.value='任务状态已变化，请重新核对后删除。'}cachedDetails.value=cachedDetails.value.map(saved=>result.items.find(row=>row.category===saved.category&&row.id===saved.id)??saved);if(detail.value){const fresh=result.items.find(row=>row.category===detail.value!.category&&row.id===detail.value!.id);if(fresh)detail.value=fresh}
  }catch(cause){if(current(context,account)){error.value=cause instanceof Error?cause.message:'读取任务未完成';access(cause)}}
  finally{pending=false;if(current(context,account))loading.value=false;if(queued&&ready()){queued=false;void load()}else schedule()}
}
function select(kind:CenterKind){if(!tabs.some(tab=>tab.id===kind))return;clearDeleteConfirmation();selected.value=kind;offset.value=0;generation++;page.value=null;detail.value=null;void load();emit('update:category',kind)}
function filter(value:CenterStatus){clearDeleteConfirmation();status.value=value;offset.value=0;generation++;page.value=null;detail.value=null;void load()}
function paginate(delta:number){if(loading.value)return;clearDeleteConfirmation();offset.value=Math.max(0,Math.min((pageCount.value-1)*limit,offset.value+delta*limit));generation++;void load()}
const detailKey=(row:CenterRow)=>row.category+':'+row.id
function scanHint(row:CenterRow){const saved=scanDetails.value[detailKey(row)];return centerScanHint(saved?{...row,state:saved.state,actions:saved.current?saved.actions:[]}:row)}
function scanState(row:CenterRow){const state=scanDetails.value[detailKey(row)]?.state??row.state;return centerStateLabels[state]??state}
async function loadScanDetail(row:CenterRow){
  if(!registeredScan(row)||!ready()||!detailActive(row)||scanLoading.value===detailKey(row))return
  const key=detailKey(row),ticket=++scanRequest,context=generation,account=props.accountId
  scanLoading.value=key;delete scanErrors.value[key]
  const valid=()=>ticket===scanRequest&&current(context,account)&&detailActive(row)
  try{const result=await api<unknown>('/transfers/center/scans/'+encodeURIComponent(row.id));if(!valid())return
    if(!validScanDetail(result,row))throw new Error('扫描详情身份或修订号无法确认，请手动重新核对。')
    scanDetails.value[key]=result
  }catch(cause){if(valid()){scanErrors.value[key]=cause instanceof ApiError&&[400,404].includes(cause.status)?'未找到这条扫描的已登记历史，可能属于旧版导入记录。请回原面板核对，当前不会认领或恢复扫描。':(cause instanceof Error?cause.message:'扫描详情读取未完成。');access(cause)}}
  finally{if(ticket===scanRequest)scanLoading.value=''}
}
function showDetail(row:CenterRow){if(!cachedDetails.value.some(saved=>saved.id===row.id&&saved.category===row.category))cachedDetails.value.push(row);detail.value=row;void loadScanDetail(row);void nextTick().then(()=>{if(detailActive(row)&&typeof document!=='undefined')document.getElementById('task-detail-'+row.category+'-'+row.id)?.focus()})}
function closeDetail(){const row=detail.value;detail.value=null;scanRequest++;scanLoading.value='';void nextTick().then(()=>{if(row&&typeof document!=='undefined')document.getElementById('task-open-'+row.category+'-'+row.id)?.focus()})}
function detailActive(row:CenterRow){return props.active!==false&&detail.value?.id===row.id&&detail.value?.category===row.category}
function openDetail(row:CenterRow){if(detail.value?.id===row.id&&detail.value?.category===row.category)closeDetail();else showDetail(row)}
function confirmsAction(result:unknown,row:CenterRow){if(!result||typeof result!=='object'||!('item' in result)||!result.item||typeof result.item!=='object')return false;const item=result.item as {id?:unknown;state?:unknown;rule?:{id?:unknown}};return item.id===row.id&&typeof item.state==='string'||item.rule?.id===row.id}
function currentDeleteRow(saved:CenterRow){return page.value?.items.find(row=>row.id===saved.id&&row.category===saved.category&&row.state===saved.state&&row.updatedAt===saved.updatedAt&&canDeleteCenterTask(row))}
function clearDeleteConfirmation(){deleteDialog.value?.close();deleteConfirmation.value=null}
function cancelDelete(){clearDeleteConfirmation();schedule()}
async function prepareDelete(row:CenterRow){
  if(!ready()||busy.value||pausePending.value||deleteUnknown.value[detailKey(row)])return
  const fresh=currentDeleteRow(row);if(!fresh)return
  stop();deleteConfirmation.value={row:JSON.parse(JSON.stringify(fresh)) as CenterRow,generation,account:props.accountId};const confirmation=deleteConfirmation.value
  await nextTick()
  if(deleteConfirmation.value===confirmation&&current(confirmation.generation,confirmation.account)&&currentDeleteRow(confirmation.row))deleteDialog.value?.showModal()
}
async function confirmDelete(){
  const confirmation=deleteConfirmation.value
  if(!confirmation||!ready()||busy.value||pausePending.value)return
  const fresh=currentDeleteRow(confirmation.row)
  clearDeleteConfirmation()
  if(!current(confirmation.generation,confirmation.account)||!fresh){notice.value='任务状态已变化，请重新核对后删除。';schedule();return}
  await performAction(fresh,'delete')
}
function actionNotice(row:CenterRow,verb:string){
  if(row.kind==='scan'&&verb==='pause')return '暂停已受理；当前有界读取结束后停止后续步骤，并保留检查点。'
  if(row.kind==='scan'&&verb==='resume')return '检查点已恢复，尚未自动读取。请回原面板使用原检查点和修订号显式继续。'
  return verb==='pause'?(row.kind==='upload'?'暂停已受理；正在发送的组仍会核对原回执。':'暂停已受理，保存检查点后停止后续处理。'):'操作已受理，正在核对最新状态。'
}
async function action(row:CenterRow,verb:string){
  if(!ready()||busy.value||pausePending.value||!row.actions.includes(verb))return
  if(verb==='delete'){await prepareDelete(row);return}
  if(verb==='retry-check'){showDetail(row);notice.value='在上传详情核对失败成员；成功、仍在发送或结果不明的成员不会重发。';return}
  await performAction(row,verb)
}
async function performAction(row:CenterRow,verb:string){
  if(verb==='delete')generation++
  const context=generation,ticket=++actionRequest,account=props.accountId;busy.value=row.category+':'+row.id;stop();notice.value=''
  try{const result=await api('/transfers/center/action',{method:'POST',body:{category:row.category,id:row.id,action:verb},...(verb==='recover-pending'?{timeout:150000}:{})});if(!current(context,account))return;if(verb==='delete'?!validCenterDelete(result,row):!confirmsAction(result,row))throw new Error('任务操作回执无法确认');if(verb==='delete'){if(detail.value?.id===row.id&&detail.value.category===row.category)detail.value=null;cachedDetails.value=cachedDetails.value.filter(saved=>saved.id!==row.id||saved.category!==row.category);notice.value='任务记录已删除，已下载完成的文件已保留。'}else notice.value=actionNotice(row,verb);detailRefresh.value++;void load()}
  catch(cause){if(current(context,account)){if(verb==='delete')deleteUnknown.value={...deleteUnknown.value,[detailKey(row)]:true};error.value=(cause instanceof Error?cause.message:'操作未完成')+(verb==='delete'?' 请刷新任务列表核对删除结果，不会自动重试删除。':' 请刷新核对，操作不会自动重试。');access(cause)}}
  finally{if(ticket===actionRequest)busy.value='';schedule()}
}
function operationKey(){return 'transfer-center-pause:'+props.accountId}
function rememberOperation(){try{if(pauseOperation.value)sessionStorage.setItem(operationKey(),pauseOperation.value)}catch{/* Server receipt remains queryable. */}}
function cancelPauseConfirmation() {
  pauseScopeRequest++
  pauseDialog.value?.close()
  pauseScope.value = null
  pauseScopeError.value = ''
}
async function openPauseConfirmation() {
  if (!ready() || pausePending.value || busy.value || pauseUnknown.value || !pauseDialog.value) return
  const request = ++pauseScopeRequest
  pauseScope.value = null
  pauseScopeError.value = ''
  if (!pauseDialog.value.open) pauseDialog.value.showModal()
  try {
    const scope = await api<PauseScope>('/transfers/center/pause-all/scope')
    if (request !== pauseScopeRequest) return
    if (!scope || ![scope.uploads, scope.downloads, scope.uploadRules, scope.downloadRules, scope.scans]
      .every(count => Number.isSafeInteger(count) && count >= 0)) throw new Error('影响范围无法确认。')
    pauseScope.value = scope
  } catch (cause) {
    if (request !== pauseScopeRequest) return
    pauseScopeError.value = cause instanceof Error ? cause.message : '影响范围读取失败。'
    access(cause)
  }
}
function confirmPause() {
  if (!pauseDialog.value?.open || !pauseScope.value || !ready() || pausePending.value || busy.value || pauseUnknown.value) return
  cancelPauseConfirmation()
  void pauseAll()
}
async function pauseAll(repeat=false){
  if(!ready()||pausePending.value||busy.value||pauseUnknown.value&&!repeat)return
  if(!repeat){pauseOperation.value=crypto.randomUUID();pauseReceipt.value=null;rememberOperation()}
  if(!pauseOperation.value)return
  const context=generation,account=props.accountId,operation=pauseOperation.value;pausePending.value=true;pauseUnknown.value=true;stop()
  try{const result=await api<PauseReceipt>('/transfers/center/pause-all',{method:'POST',body:{operationId:operation}});if(!current(context,account))return;if(!validPauseReceipt(result,operation))throw new Error('全部暂停回执无法确认');pauseReceipt.value=result;pauseUnknown.value=result.state!=='COMPLETED';detailRefresh.value++;void load()}
  catch(cause){if(current(context,account)){pauseUnknown.value=true;error.value=(cause instanceof Error?cause.message:'暂停结果未确认')+' 请按原操作号核对；不会自动重放。';access(cause)}}
  finally{if(props.accountId===account&&pauseOperation.value===operation)pausePending.value=false;schedule()}
}
async function lookupPause(){
  if(!ready()||!pauseOperation.value||pausePending.value)return;const context=generation,account=props.accountId,operation=pauseOperation.value;pausePending.value=true
  try{const result=await api<PauseReceipt|null>('/transfers/center/pause-all/'+encodeURIComponent(operation));if(!current(context,account))return;if(result===null){pauseUnknown.value=true;notice.value='尚未查到原操作回执，可再次核对或显式提交同一操作号。';return}if(!validPauseReceipt(result,operation))throw new Error('暂停回执无法确认');pauseReceipt.value=result;pauseUnknown.value=result.state!=='COMPLETED';error.value='';void load()}
  catch(cause){if(current(context,account)){error.value=cause instanceof Error?cause.message:'回执核对未完成';access(cause)}}finally{if(props.accountId===account&&pauseOperation.value===operation)pausePending.value=false;schedule()}
}
watch([()=>props.authorized,()=>props.available,()=>props.accountId],()=>{generation++;stop();page.value=null;detail.value=null;error.value='';notice.value='';busy.value='';loading.value=false;offset.value=0;pauseReceipt.value=null;pauseOperation.value='';pauseUnknown.value=false;pausePending.value=false;try{const saved=sessionStorage.getItem(operationKey());if(saved&&/^[0-9a-f-]{36}$/.test(saved)){pauseOperation.value=saved;pauseUnknown.value=true}}catch{}void load()},{immediate:true})
watch([()=>props.authorized,()=>props.accountId],()=>{actionRequest++;scanRequest++;scanDetails.value={};scanErrors.value={};scanLoading.value='';cachedDetails.value=[];deleteUnknown.value={}})
watch([()=>props.authorized,()=>props.available,()=>props.accountId,()=>props.active],()=>clearDeleteConfirmation(),{flush:'sync'})
watch([()=>props.authorized,()=>props.available,()=>props.accountId,()=>props.active],cancelPauseConfirmation,{flush:'sync'})
watch(()=>props.category,category=>{if(category&&selected.value!==categoryKind(category)){clearDeleteConfirmation();selected.value=categoryKind(category);offset.value=0;generation++;detail.value=null;void load()}})
watch([()=>props.active,()=>props.refreshVersion],()=>{clearDeleteConfirmation();generation++;stop();loading.value=false;if(ready())void load()})
onBeforeUnmount(()=>{clearDeleteConfirmation();cancelPauseConfirmation();disposed=true;generation++;scanRequest++;stop()})
</script>
<template>
  <section class="transfer-tasks" aria-label="统一任务中心">
    <div v-show="authorized" class="center-overview">
      <div class="center-counts" role="group" aria-label="按任务状态筛选">
        <button v-for="item in statuses" :key="item.id" type="button" :class="['count-card',item.id,{selected:status===item.id}]" :aria-pressed="status===item.id" :title="item.description" @click="filter(status===item.id?'all':item.id)">
          <strong>{{ page?.counts[item.id] ?? '—' }}</strong><span>{{ item.label }}</span>
        </button>
      </div>
      <button type="button" class="btn quiet center-pause" :disabled="!ready() || pausePending || !!busy || pauseUnknown" @click="openPauseConfirmation">{{ pausePending ? '正在受理…' : '暂停整个账号' }}</button>
    </div>
    <div v-show="authorized" class="center-toolbar">
      <div class="segmented center-tabs" role="group" aria-label="任务类型">
        <button v-for="tab in tabs" :key="tab.id" type="button" :aria-pressed="selected === tab.id" @click="select(tab.id)">{{ tab.label }}</button>
      </div>
      <div class="center-tools">
        <button v-if="status !== 'all'" type="button" class="btn quiet" @click="filter('all')">清除状态筛选</button>
        <button type="button" class="btn" :disabled="!ready() || loading" @click="load()"><AppIcon name="refresh" />刷新</button>
      </div>
    </div>
    <dialog ref="pauseDialog" class="app-dialog center-delete-dialog" aria-labelledby="center-pause-title" aria-describedby="center-pause-description" @cancel.prevent="cancelPauseConfirmation">
      <h2 id="center-pause-title">暂停整个账号</h2>
      <p id="center-pause-description">暂停当前账号的传输与扫描，并停用已启用的自动规则。执行时会按当时的状态重新核对。</p>
      <ul v-if="pauseScope" class="center-pause-scope">
        <li>暂停 {{ pauseScope.uploads }} 个上传、{{ pauseScope.downloads }} 个下载、{{ pauseScope.scans }} 项扫描</li>
        <li>停用 {{ pauseScope.uploadRules }} 条上传规则、{{ pauseScope.downloadRules }} 条下载规则</li>
      </ul>
      <p v-else-if="pauseScopeError" role="alert">{{ pauseScopeError }}</p>
      <p v-else role="status">正在核对影响范围…</p>
      <div class="delete-actions">
        <button type="button" class="btn" autofocus @click="cancelPauseConfirmation">取消</button>
        <button v-if="pauseScopeError" type="button" class="btn" @click="openPauseConfirmation">重试</button>
        <button v-else type="button" class="btn danger" :disabled="!pauseScope || !ready() || !!busy" @click="confirmPause">确认暂停</button>
      </div>
    </dialog>
    <p v-if="!authorized || !accountId" class="center-empty center-placeholder">连接 Telegram 后查看任务。</p>
    <p v-else-if="!available" class="notice warning">本机服务暂不可用。</p>
    <div v-if="error" class="notice danger" role="alert">{{error}}</div><div v-if="notice" class="notice" role="status">{{notice}}</div>
    <section v-if="pauseReceipt||pauseUnknown" class="center-receipt" aria-label="全部暂停回执"><strong>全部暂停 · {{pauseReceipt?.state==='COMPLETED'?'受理结束':pauseReceipt?.state==='NEEDS_REVIEW'?'中断后待核对':'结果待核对'}}</strong><p v-if="pauseReceipt">受理 {{pauseReceipt.accepted.length}} 项 · 未确认 {{pauseReceipt.failed.length}} 项 · 处理中 / 中断待核对 {{pauseReceipt.pending.length}} 项</p><p v-if="pauseReceipt" v-for="warning in pauseReceipt.warnings" :key="warning">{{warning}}</p><ul v-if="pauseReceipt?.failed.length"><li v-for="item in pauseReceipt.failed" :key="item.category+item.id">{{item.category}} · {{item.id}}：{{item.message}}</li></ul><p><small>操作号：{{pauseOperation}}</small></p><div class="receipt-actions"><button class="btn" :disabled="pausePending||!ready()" @click="lookupPause">核对本次暂停结果</button><button v-if="pauseUnknown&&!pauseReceipt" class="btn" :disabled="pausePending||!ready()" @click="pauseAll(true)">提交同一操作号</button></div></section>
    <div v-show="authorized" class="center-table-wrap" :aria-busy="loading"><table class="data-table center-table" role="table" aria-label="任务列表"><thead><tr><th scope="col">任务</th><th scope="col">状态</th><th scope="col">进度</th><th scope="col">操作</th></tr></thead><tbody>
      <tr v-if="!page?.items.length"><td colspan="4" class="center-empty"><span role="status">{{ loading ? '正在读取任务…' : error ? '任务列表读取失败' : '当前筛选下没有任务' }}</span></td></tr>
      <template v-for="row in page?.items??[]" :key="row.category+':'+row.id"><tr :class="{expanded:detail?.category===row.category&&detail?.id===row.id}">
        <td class="task-name" :title="row.targetDirectory?'保存目录：'+row.targetDirectory:row.subtitle"><div class="task-title-line"><span class="kind-badge"><AppIcon :name="row.kind === 'scan' ? 'search' : row.kind" />{{ row.kind === 'upload' ? '上传' : row.kind === 'download' ? '下载' : '扫描' }}</span><strong :title="row.title">{{row.title||'未命名任务'}}</strong></div><small :title="row.subtitle">{{row.subtitle}}</small></td>
        <td><span :class="['center-state',row.state==='CANCELLED'?'cancelled':row.statusGroup]">{{centerStateLabels[row.state]??row.state}}</span><small v-if="(centerPhaseLabels[row.phase] ?? row.phase) !== (centerStateLabels[row.state] ?? row.state)">{{ centerPhaseLabels[row.phase] ?? row.phase }}</small><template v-if="row.category==='download'&&row.state==='QUEUED'&&row.phase==='RETRY_WAIT'"><small class="retry-schedule">{{row.retry?centerRetrySummary(row):'已安排自动重试，可打开详情核对时间。'}}</small><small class="retry-help">无需手动继续；暂停会取消自动重试。</small></template><small v-if="row.error" :class="['row-error',{'retry-reason':row.phase==='RETRY_WAIT'}]" :title="row.error">{{row.error}}</small></td>
        <td class="task-progress"><div class="progress-summary"><strong v-if="centerProgress(row)!==null">{{centerProgress(row)}}%</strong><span v-if="centerProgress(row)!==null&&row.totalBytes">{{formatMediaBytes(row.transferredBytes)}} / {{formatMediaBytes(row.totalBytes)}}</span><span v-else-if="centerProgress(row)===null">已观察 {{row.resolvedFiles}} 项 · 总量未知</span></div><div v-if="centerProgress(row)!==null" class="progress-track" role="progressbar" :aria-valuenow="centerProgress(row)!" aria-valuemin="0" aria-valuemax="100" :aria-label="row.kind==='upload'?'字节上传进度，正式回执另行核对':row.kind==='download'?'处理进度，下载字节与保存回执分别显示':'已处理进度'"><span :style="{width:centerProgress(row)+'%'}"></span></div><small class="progress-facts"><span v-if="row.kind==='upload'">已归档 {{row.resolvedFiles}} / {{row.totalFiles}}</span><template v-else-if="row.kind==='download'"><span>已处理 {{row.resolvedFiles}} / {{row.totalFiles}}</span><span v-if="row.skippedFiles">跳过 {{row.skippedFiles}}</span></template><span v-if="row.speedBytesPerSecond!==null">{{formatMediaBytes(row.speedBytesPerSecond)}}/s<span v-if="row.etaSeconds!==null"> · {{centerEta(row.etaSeconds)}}</span></span></small></td>
        <td class="task-actions"><button v-for="verb in row.actions.filter(value=>value!=='retry-check')" :key="verb" class="btn" :disabled="!!busy||pausePending||!ready()||verb==='delete'&&!!deleteUnknown[detailKey(row)]" @click="action(row,verb)">{{centerActionLabel(row,verb)}}</button><button class="btn detail-button" :id="'task-open-'+row.category+'-'+row.id" :aria-expanded="detail?.category===row.category&&detail?.id===row.id" @click="openDetail(row)">{{detail?.category===row.category&&detail?.id===row.id?'收起':'详情'}}</button></td>
      </tr></template>
    </tbody></table></div>
    <section v-for="saved in cachedDetails" :key="saved.category+saved.id" v-show="detailActive(saved)" class="center-detail-panel" :id="'task-detail-'+saved.category+'-'+saved.id" tabindex="-1" aria-label="任务详情" @keydown.esc.stop="closeDetail"><header class="detail-heading"><h3>任务详情</h3><button class="btn" @click="closeDetail">关闭详情</button></header><UploadTasks v-if="saved.category==='upload'" :focus-id="saved.detailId" :authorized="authorized" :available="available" :account-id="accountId" :active="detailActive(saved)" :refresh-version="detailRefresh" @access-error="emit('accessError',$event)"/><DownloadTasks v-else-if="saved.category==='download'" :focus-id="saved.detailId" :authorized="authorized" :available="available" :account-id="accountId" :active="detailActive(saved)" :refresh-version="detailRefresh" @access-error="emit('accessError',$event)"/><DownloadBatches v-else-if="saved.category==='batch'" :focus-id="saved.detailId" :authorized="authorized" :available="available" :account-id="accountId" :active="detailActive(saved)" :refresh-version="detailRefresh" @access-error="emit('accessError',$event)"/><RuleDownloadTasks v-else-if="saved.category==='rule-download'" :focus-id="saved.detailId" :authorized="authorized" :available="available" :account-id="accountId" :active="detailActive(saved)" :refresh-version="detailRefresh" @access-error="emit('accessError',$event)"/><div v-else class="scan-detail"><strong>{{centerScanScope(saved)}} · {{saved.title}}</strong><p>{{centerPhaseLabels[saved.phase]??saved.phase}} · {{scanState(saved)}}</p><p>已观察 / 处理 {{saved.resolvedFiles}} 项{{ saved.totalFiles ? ' / ' + saved.totalFiles + ' 项' : '' }}。</p><p v-if="saved.targetDirectory">处理位置：<code>{{saved.targetDirectory}}</code></p><p v-if="saved.error">{{saved.error}}</p><section v-if="registeredScan(saved)" class="scan-snapshot" aria-label="已登记扫描详情"><p v-if="scanLoading===detailKey(saved)" role="status">正在核对已登记的扫描详情…</p><p v-if="scanErrors[detailKey(saved)]" class="scan-read-error" role="status">{{scanErrors[detailKey(saved)]}}</p><dl v-if="scanDetails[detailKey(saved)]"><dt>记录归属</dt><dd>{{scanDetails[detailKey(saved)]!.current?'当前会话记录':'历史记录 · 只读'}}</dd><dt>检查点状态</dt><dd>{{centerStateLabels[scanDetails[detailKey(saved)]!.state]??scanDetails[detailKey(saved)]!.state}}</dd><dt>原始 scanId / runId</dt><dd><code>{{scanDetails[detailKey(saved)]!.sourceId}}</code></dd><dt>修订号</dt><dd>{{scanDetails[detailKey(saved)]!.revision}}</dd></dl><button class="btn" type="button" :disabled="scanLoading===detailKey(saved)||!ready()" @click="loadScanDetail(saved)">重新核对详情</button></section><p>{{scanHint(saved)}}</p><details class="scan-identity"><summary>检查点与历史记录</summary><p>原检查点：<code>{{saved.detailId}}</code></p><p>历史记录：<code>{{saved.id}}</code></p></details></div></section>
    <footer v-if="page?.total" class="center-footer"><span>共 {{ page.total }} 条</span><div v-if="pageCount > 1"><button class="btn" :disabled="offset===0||loading||!ready()" @click="paginate(-1)">上一页</button><span>{{pageNumber}} / {{pageCount}}</span><button class="btn" :disabled="offset+limit>=(page?.total??0)||loading||!ready()" @click="paginate(1)">下一页</button></div></footer>
    <p v-for="warning in page?.warnings??[]" :key="warning" class="center-note">{{warning}}</p>
    <dialog ref="deleteDialog" class="app-dialog center-delete-dialog" aria-labelledby="center-delete-title" aria-describedby="center-delete-description" @cancel.prevent="cancelDelete"><template v-if="deleteConfirmation"><h2 id="center-delete-title">删除任务</h2><strong>{{deleteConfirmation.row.title||'未命名任务'}}</strong><p v-if="deleteConfirmation.row.targetDirectory" class="delete-directory">保存目录：{{deleteConfirmation.row.targetDirectory}}</p><p id="center-delete-description">删除这条任务记录及未完成的临时文件，已下载完成的文件会保留；删除后不能继续该任务。</p><div class="delete-actions"><button type="button" class="btn" autofocus @click="cancelDelete">取消</button><button type="button" class="btn danger" :disabled="!!busy||pausePending||!ready()" @click="confirmDelete">确认删除</button></div></template></dialog>
  </section>
</template>
<style scoped>
.transfer-tasks { min-width: 0; }
.center-counts {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  border: 1px solid var(--line);
  border-radius: var(--radius);
  background: var(--surface);
  box-shadow: var(--shadow);
  margin-bottom: 18px;
}
.count-card {
  position: relative;
  display: flex;
  align-items: center;
  min-width: 0;
  gap: 12px;
  min-height: 66px;
  padding: 12px 16px;
  text-align: left;
  border: 0;
  background: transparent;
  color: var(--muted);
  transition: background-color var(--motion-fast);
}
.count-card:first-child { border-radius: var(--radius) 0 0 var(--radius); }
.count-card:last-child { border-radius: 0 var(--radius) var(--radius) 0; }
.count-card + .count-card { border-left: 1px solid var(--line); }
.count-card strong { color: var(--ink); font-size: 25px; font-weight: 650; font-variant-numeric: tabular-nums; line-height: 1; }
.count-card.attention strong { color: var(--warning); }
.count-card.selected { background: var(--accent-wash); color: var(--accent-hover); }
.count-card:hover { background: var(--surface-subtle); }
.count-card.selected::after { content: ""; position: absolute; inset: auto 14px 0; height: 2px; background: var(--accent); border-radius: 2px; }
.center-toolbar, .center-tools, .receipt-actions { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; }
.center-toolbar { justify-content: space-between; gap: 10px; margin-bottom: 12px; }
.center-overview { display: flex; align-items: center; flex-wrap: wrap; gap: var(--space-2) var(--space-4); margin-bottom: var(--space-4); }
.center-overview .center-counts { flex: 1 1 540px; min-width: 0; margin: 0; }
.center-pause { margin-inline-start: auto; color: var(--muted); }
.center-pause-scope { margin: 12px 0 18px; padding-inline-start: 20px; color: var(--muted); }
.center-table-wrap { border: 1px solid var(--line); border-radius: var(--radius); background: var(--surface); box-shadow: var(--shadow); overflow: hidden; }
.center-table { table-layout: fixed; }
.center-table th:first-child { width: 28%; }
.center-table th:nth-child(2) { width: 22%; }
.center-table th:nth-child(3) { width: 27%; }
.center-table td { vertical-align: middle; }
.center-table tr.expanded { background: var(--accent-wash); }
.center-table td small { display: block; margin-top: 4px; color: var(--muted); font-size: var(--text-xs); line-height: 1.5; }
.task-name > small { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.task-title-line { display: flex; align-items: center; gap: 8px; min-width: 0; }
.task-title-line strong { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-weight: 700; }
.kind-badge { display: inline-flex; align-items: center; flex: none; gap: 4px; font-size: var(--text-xs); color: var(--accent); }
.kind-badge .icon { width: 15px; height: 15px; }
.center-state { display: inline-block; border-radius: var(--control-radius); padding: 3px 8px; background: var(--surface-subtle); color: var(--muted); font-size: var(--text-xs); font-weight: 650; }
.center-state.active { background: var(--accent-wash); color: var(--accent-hover); }
.center-state.attention { background: var(--warning-wash); color: var(--warning); }
.center-state.completed { background: var(--success-wash); color: var(--success); }
.center-table td .row-error { color: var(--warning); overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
.center-table td .retry-reason { white-space: normal; overflow-wrap: anywhere; }
.progress-track { height: 5px; border-radius: var(--control-radius); background: var(--surface-pressed); overflow: hidden; margin: 6px 0; }
.progress-track > span { display: block; height: 100%; border-radius: var(--control-radius); background: var(--accent); transition: width var(--motion-standard); }
.progress-summary { display: flex; align-items: baseline; gap: 3px 8px; flex-wrap: wrap; font-variant-numeric: tabular-nums; }
.progress-summary > span { font-size: var(--text-xs); color: var(--muted); }
.center-table td .progress-facts { display: flex; align-items: baseline; gap: 2px 8px; flex-wrap: wrap; margin-top: 0; font-variant-numeric: tabular-nums; }
.task-actions .btn { min-height: var(--control-height); padding-inline: 9px; margin: 2px 4px 2px 0; }
.detail-button { color: var(--accent); }
.center-detail-panel {
  position: fixed;
  z-index: 30;
  top: 16px;
  right: 16px;
  width: min(860px, calc(100vw - 32px));
  max-height: calc(100dvh - 32px - var(--dock-height, 0px));
  padding: 16px;
  overflow: auto;
  overscroll-behavior: contain;
  background: var(--canvas);
  border: 1px solid var(--line-strong);
  border-radius: var(--radius);
  box-shadow: var(--dialog-shadow);
}
.detail-heading { display: flex; justify-content: space-between; align-items: center; gap: 12px; margin-bottom: 12px; }
.detail-heading h3 { margin: 0; font-size: 16px; }
.center-footer, .center-footer > div { display: flex; align-items: center; justify-content: space-between; flex-wrap: wrap; gap: 8px 12px; color: var(--muted); font-size: var(--text-sm); }
.center-footer { margin-top: 14px; }
.center-note { margin-top: 12px; font-size: var(--text-sm); color: var(--muted); }
.center-empty { padding: 42px 10px; text-align: center; color: var(--muted); }
.center-placeholder { border: 1px solid var(--line); border-radius: var(--radius); background: var(--surface); }
.center-receipt, .scan-snapshot { padding: 14px; margin: 12px 0; border: 1px solid var(--line); border-radius: var(--radius); background: var(--surface); overflow-wrap: anywhere; }
.center-receipt p, .scan-detail p { margin: 6px 0; color: var(--muted); }
.scan-snapshot dl { display: grid; grid-template-columns: max-content minmax(0, 1fr); gap: 6px 12px; margin: 0 0 12px; font-size: var(--text-sm); }
.scan-snapshot dt { color: var(--muted); }
.scan-snapshot dd { margin: 0; overflow-wrap: anywhere; }
.scan-identity { margin-top: 12px; color: var(--muted); font-size: var(--text-sm); overflow-wrap: anywhere; }
.center-delete-dialog {
  width: min(520px, calc(100vw - 24px));
  padding: 22px;
  overflow-wrap: anywhere;
}
.center-delete-dialog h2 { margin: 0 0 14px; font-size: 19px; }
.center-delete-dialog p { margin-top: 6px; }
.delete-directory { color: var(--muted); font-size: var(--text-xs); }
.delete-actions { display: flex; justify-content: flex-end; flex-wrap: wrap; gap: 8px; margin-top: 18px; }
@media (max-width: 1060px) {
  .count-card { gap: 8px; padding-inline: 10px; }
  .task-title-line { flex-wrap: wrap; gap: 3px 6px; }
}
@media (max-width: 860px) {
  .center-table, .center-table tbody { display: block; }
  .center-table thead { position: absolute; clip-path: inset(50%); width: 1px; height: 1px; overflow: hidden; }
  .center-table tbody tr { display: grid; grid-template-columns: minmax(0, .8fr) minmax(0, 1.2fr); padding: 12px; border-bottom: 1px solid var(--line); }
  .center-table tbody tr:last-child { border-bottom: 0; }
  .center-table td { border: 0; padding: 5px; }
  .center-table td:is(.task-name, .task-actions, .center-empty) { grid-column: 1 / -1; }
  .task-title-line { flex-wrap: nowrap; gap: 8px; }
  .center-table td.center-empty { padding: 28px 5px; }
}
@media (max-width: 560px) {
  .center-counts { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .count-card:first-child { border-radius: var(--radius) 0 0 0; }
  .count-card:last-child { border-radius: 0 0 var(--radius) 0; }
  .count-card:nth-child(odd) { border-left: 0; }
  .count-card:nth-child(n + 3) { border-top: 1px solid var(--line); }
  .count-card { min-height: 52px; }
  .count-card strong { font-size: 22px; }
}
</style>
