<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { api, ApiError } from '../api'
import { validBotPreview, validBotWaitSettings, validBotPreparation, botObservationDelay, botOperationId, botMediaNames, type BotPreview, type BotButton, type BotMedia, type BotPreparation } from '../botDownload'
import { taskLabels, validTask, type DownloadTask } from '../downloadTasks'
import { formatMediaBytes } from '../library'
import AppIcon from './AppIcon.vue'

const props = withDefaults(defineProps<{ authorized: boolean; available: boolean; accountId: string | null; active?: boolean; actionTarget?: string; defaultDownloadDirectory?: string }>(), { active: true })
const emit = defineEmits<{ locked: [value: boolean]; tasks: [category: 'download']; accessError: [cause: ApiError]; stage: [value: 'parameters' | 'preview' | 'confirm' | 'complete'] }>()
const source = ref(''), targetDirectory = ref(''), preview = ref<BotPreview | null>(null), selected = ref<string[]>([])
const recoveryRequest = ref('')
const busy = ref(''), error = ref(''), notice = ref(''), display = ref<'list' | 'cards'>('list')
const manualButton = ref<BotButton | null>(null), pressUnknown = ref(false)
const createdTask = ref<DownloadTask | null>(null)
const waitSeconds = ref(5), timeoutSeconds = ref(120), observing = ref(false), previewReadPending = ref(false)
const waitUnknown = ref(false), localTimedOut = ref(false), observedNow = ref(Date.now()), waitReceivedAt = ref(Date.now())
const groupIntervalSeconds = ref(60)
const validGroupInterval = computed(() => Number.isInteger(groupIntervalSeconds.value) && groupIntervalSeconds.value >= 1 && groupIntervalSeconds.value <= 300)
const cooldownSeconds = ref(0)
let cooldownTimer: ReturnType<typeof setTimeout> | undefined
const autoPagination = ref(true), autoPaging = ref(false)
let autoPageTimer: ReturnType<typeof setTimeout> | undefined
let autoPaginationEpoch = 0
const autoVisited = new Set<string>()
let observationTimer: ReturnType<typeof setTimeout> | undefined, observationDeadlineTimer: ReturnType<typeof setTimeout> | undefined
let observationEpoch = 0, observationDeadline = 0, windowStartedAt = 0
let waitRevision: number | null = null
type Create = { operationId: string; sourceId: string; revision: number; mediaKeys: string[]; targetDirectory: string }
const createRequest = ref<Create | null>(null)
const preparation = ref<BotPreparation | null>(null), pollingCreation = ref(false)
let preparationTimer: ReturnType<typeof setTimeout> | undefined, preparationEpoch = 0
const preparingCreate = ref(false), creationRecheckRequired = ref(false)
const creationFeedback = ref('')
type PreviewFlight = { done: Promise<boolean>; finish: (accepted: boolean) => void }
let previewFlight: PreviewFlight | null = null
let generation = 0, disposed = false, pressRevision: number | null = null
const base = '/transfers/download/bots'
const ready = computed(() => !disposed && props.authorized && props.available && !!props.accountId)
const inputLocked = computed(() => !!busy.value || !!createRequest.value || preparingCreate.value)
const browsingLocked = computed(() => inputLocked.value || autoPaging.value)
const controls = computed(() => preview.value?.messages.find(message => message.id === preview.value?.controlMessageId)?.buttons ?? [])
const recommendation = computed(() => controls.value.find(button => button.id === preview.value?.recommendedButtonId) ?? null)
const manualControls = computed(() => preview.value?.paginationStatus === 'END' ? [] : controls.value.filter(button => button.supported && button.id !== recommendation.value?.id))
const waitingExpired = computed(() => localTimedOut.value || !!preview.value?.wait?.timedOut)
const waitSettingsValid = computed(() => validBotWaitSettings(waitSeconds.value, timeoutSeconds.value))
const canBrowsePage = computed(() => ready.value && !inputLocked.value && !previewReadPending.value && !observing.value && !pressUnknown.value && !waitUnknown.value && !waitingExpired.value && waitSettingsValid.value && preview.value?.state === 'READY' && !createdTask.value)
const canPress = computed(() => canBrowsePage.value && !cooldownSeconds.value)
const canContinueWait = computed(() => ready.value && !inputLocked.value && !previewReadPending.value && !observing.value && !waitUnknown.value && waitSettingsValid.value && !!preview.value && (preview.value.state !== 'READY' || pressUnknown.value || waitingExpired.value) && !createdTask.value)
const remainingSeconds = computed(() => {
  const wait = preview.value?.wait
  return Math.max(0, Math.ceil(wait ? (wait.remainingMs - Math.max(0, observedNow.value - waitReceivedAt.value)) / 1000 : (observationDeadline - observedNow.value) / 1000))
})
const visibleMedia = computed(() => preview.value?.media ?? [])
const selectable = computed(() => visibleMedia.value.filter(media => media.size > 0))
const selectedKeys = computed(() => new Set(selected.value))
const selectableKeys = computed(() => new Set(selectable.value.map(media => media.key)))
const allSelected = computed(() => !!selectable.value.length && selectable.value.every(media => selectedKeys.value.has(media.key)))
const businessBusy = computed(() => !!busy.value && busy.value !== 'refresh')
const validSelection = computed(() => selected.value.length > 0 && selected.value.every(key => selectableKeys.value.has(key)))
const canCreate = computed(() => ready.value && !!preview.value && validSelection.value && !!targetDirectory.value.trim() && !autoPaging.value && !preparingCreate.value && !creationRecheckRequired.value && !businessBusy.value && !createRequest.value && !createdTask.value)
const creationHint = computed(() => !props.authorized ? '请先连接 Telegram。' : !ready.value ? '连接暂不可用，请恢复连接后再下载。'
  : preparingCreate.value ? '正在核对已选媒体…' : createRequest.value ? '请先核对上一次创建结果。' : createdTask.value ? ''
  : autoPaging.value ? '正在自动采集，可停止采集后下载已读取的媒体。' : businessBusy.value ? '请等待当前操作完成后再下载。' : !preview.value ? '请先读取本次资源。'
  : creationRecheckRequired.value ? '请先刷新消息核对已选媒体，再点击下载。' : !selected.value.length ? '请选择要下载的媒体。'
  : !validSelection.value ? '所选媒体已变化，请重新核对选择。' : !targetDirectory.value.trim() ? '请填写保存目录。'
  : '')
const downloadStatus = computed(() => busy.value === 'create' ? '正在创建下载任务…' : preparingCreate.value ? '正在核对已选媒体…'
  : busy.value === 'lookup' ? '正在核对创建结果…' : createdTask.value ? `下载任务已创建，共 ${createdTask.value.total} 个文件 · ${taskLabels[createdTask.value.state]}。`
  : createRequest.value && preparation.value?.state === 'PREPARING' ? `${creationFeedback.value ? creationFeedback.value + ' ' : ''}正在后台核对 ${createRequest.value.mediaKeys.length} 个媒体，完成后自动创建下载任务。${pollingCreation.value ? '' : ' 页面等待已停止，可核对原准备结果。'}`
  : createRequest.value ? `${creationFeedback.value || '创建结果尚未确认。'} 请点击“核对创建结果”确认原任务，不会重复提交。` : creationFeedback.value)
const pageLabel = computed(() => {
  const view = preview.value
  if (!view) return ''
  const position = view.currentPage === null ? '' : '第 ' + view.currentPage + (view.totalPages === null ? '' : ' / ' + view.totalPages) + ' 页／组'
  if (view.paginationStatus === 'END') return position ? position + ' · 已到末页' : '已到末页'
  return position || '分页位置未知'
})
const reviewingAutoPage = computed(() => autoPaging.value && observing.value && pressUnknown.value)
const paginationNotice = computed(() => reviewingAutoPage.value
  ? '翻页回执待确认，正在自动核对回复。' : observing.value && preview.value?.state === 'WAITING' ? null : preview.value?.warning)
const creationStage = computed(() => createdTask.value ? 'complete' : preview.value && (validSelection.value || !!createRequest.value) ? 'confirm' : preview.value ? 'preview' : 'parameters')
watch(creationStage, value => emit('stage', value), { immediate: true, flush: 'sync' })
watch(() => props.defaultDownloadDirectory, value => {
  if (!inputLocked.value && !targetDirectory.value.trim() && value?.trim()) targetDirectory.value = value
}, { immediate: true })
watch([busy, createRequest, preparingCreate, autoPaging], () => emit('locked', autoPaging.value || ['press','wait','create'].includes(busy.value) || !!createRequest.value || preparingCreate.value), { flush: 'sync' })
watch([() => props.authorized, () => props.accountId], () => {
  recoveryRequest.value = ''
  pauseCreationPolling(); preparation.value = null; stopAutoPagination(); stopObservation(); generation++; busy.value = ''; preview.value = null; selected.value = []; manualButton.value = null
  createRequest.value = null; createdTask.value = null; pressUnknown.value = false; pressRevision = null; error.value = ''; notice.value = ''
  preparingCreate.value = false; creationRecheckRequired.value = false; creationFeedback.value = ''
  waitUnknown.value = false; waitRevision = null; localTimedOut.value = false
})
watch([source,recoveryRequest], () => { if (!busy.value && !createRequest.value && !preparingCreate.value) { stopAutoPagination(); stopObservation(); generation++; preview.value = null; selected.value = []; createdTask.value = null; manualButton.value = null; pressUnknown.value = false; pressRevision = null; waitUnknown.value = false; waitRevision = null; localTimedOut.value = false; creationRecheckRequired.value = false; creationFeedback.value = '' } })
watch(() => props.available, value => { if (!value) { pauseCreationPolling(); stopAutoPagination('连接暂不可用，已停止自动翻页。'); stopObservation() } }, { flush: 'sync' })
watch(() => props.active, value => { if (value === false) { pauseCreationPolling(); stopAutoPagination(); pauseObservationQueue() } }, { flush: 'sync' })
const current = (ticket: number, account: string | null) => !disposed && generation === ticket && props.accountId === account && props.authorized
function failed(cause: unknown, fallback: string) {
  error.value = cause instanceof Error ? cause.message : fallback
  if (cause instanceof ApiError && [401, 403].includes(cause.status)) emit('accessError', cause)
}
function creationFailed(message: string) { error.value = message; creationFeedback.value = message }
function beginPreviewRead(): PreviewFlight {
  let finish!: (accepted: boolean) => void
  const done = new Promise<boolean>(resolve => { finish = resolve })
  const flight = { done, finish }; previewFlight = flight; previewReadPending.value = true
  return flight
}
function finishPreviewRead(flight: PreviewFlight, accepted: boolean) {
  if (previewFlight === flight) { previewFlight = null; previewReadPending.value = false }
  flight.finish(accepted)
}
function discardInvalidPreview(cause: unknown): boolean {
  if (!(cause instanceof ApiError) || cause.status !== 400) return false
  stopAutoPagination(); stopObservation(); preview.value = null; selected.value = []; manualButton.value = null; createdTask.value = null
  pressUnknown.value = false; pressRevision = null; waitUnknown.value = false; waitRevision = null; localTimedOut.value = false; notice.value = ''
  return true
}
function apply(value: unknown, expectedId: string | null) {
  if (!validBotPreview(value) || expectedId !== null && value.id !== expectedId
    || expectedId !== null && preview.value?.id === expectedId && value.revision < preview.value.revision) throw new Error('机器人预览回执无法确认，请刷新消息核对。')
  preview.value = value; manualButton.value = null
  updateCooldown(value)
  creationRecheckRequired.value = false; creationFeedback.value = ''
  observedNow.value = Date.now(); waitReceivedAt.value = observedNow.value
  const keys = new Set(value.media.map(media => media.key)); selected.value = selected.value.filter(key => keys.has(key))
  if (pressRevision !== null && value.revision > pressRevision && value.state === 'READY') { pressUnknown.value = false; pressRevision = null }
  if (waitRevision !== null && value.revision > waitRevision && (value.wait != null || value.state === 'READY')) { waitUnknown.value = false; waitRevision = null }
  if (value.state === 'READY' && !pressUnknown.value && !waitUnknown.value && !value.wait?.timedOut) localTimedOut.value = false
}
function updateCooldown(view: BotPreview) {
  clearTimeout(cooldownTimer)
  const deadline = Date.now() + (view.cooldownMs ?? 0)
  function tick() {
    cooldownSeconds.value = Math.max(0, Math.ceil((deadline - Date.now()) / 1000))
    if (cooldownSeconds.value) cooldownTimer = setTimeout(tick, Math.min(1000, deadline - Date.now()))
    else if (autoPaging.value) scheduleAutoPage()
  }
  if (view.cooldownMs && view.state === 'READY' && view.paginationStatus !== 'END') tick()
  else cooldownSeconds.value = 0
}
watch(() => preview.value?.id, id => {
  if (!id) { clearTimeout(cooldownTimer); cooldownSeconds.value = 0 }
}, { flush: 'sync' })
function pauseObservationQueue() { clearTimeout(observationTimer); clearTimeout(observationDeadlineTimer); observationTimer = undefined; observationDeadlineTimer = undefined; observing.value = false }
function stopObservation() { pauseObservationQueue(); observationEpoch++ }
function stopAutoPagination(message?: string) {
  const running = autoPaging.value
  autoPaginationEpoch++
  clearTimeout(autoPageTimer); autoPageTimer = undefined; autoPaging.value = false
  if (running && message) notice.value = message
}
function startAutoPagination() {
  if (!canBrowsePage.value || props.active === false || autoPaging.value) return
  autoVisited.clear(); autoPaging.value = true; manualButton.value = null; error.value = ''
  notice.value = ''
  scheduleAutoPage()
}
function scheduleAutoPage() {
  clearTimeout(autoPageTimer); autoPageTimer = undefined
  if (!autoPaging.value) return
  if (!ready.value || props.active === false || createRequest.value || createdTask.value || preparingCreate.value) { stopAutoPagination(); return }
  if (waitingExpired.value || waitUnknown.value) { stopAutoPagination('分页结果需要核对，已停止自动采集。'); return }
  // Keep an acknowledged callback pending while serial GETs verify its stable reply.
  if (inputLocked.value || previewReadPending.value || observing.value) return
  if (pressUnknown.value) { stopAutoPagination('分页结果需要核对，已停止自动采集。'); return }
  if (preview.value?.state !== 'READY' || cooldownSeconds.value) return
  if (preview.value.paginationStatus === 'END') { stopAutoPagination('已采集到最后一页／组，可以选择媒体后台下载。'); return }
  if (preview.value.paginationStatus !== 'MORE' || !recommendation.value || !waitSettingsValid.value) { stopAutoPagination('未识别到可靠的下一页，已停止自动采集，请核对分页按钮。'); return }
  const epoch = autoPaginationEpoch
  autoPageTimer = setTimeout(() => {
    autoPageTimer = undefined
    const next = recommendation.value, saved = preview.value
    if (epoch !== autoPaginationEpoch || !autoPaging.value || !canPress.value || !next || !saved) return
    const position = JSON.stringify([saved.controlMessageId, saved.currentPage, next.row, next.column, next.text,
      saved.messages.map(message => [message.id, message.text, message.media.map(media => [media.key, media.type, media.size, media.fileName])])])
    if (autoVisited.has(position)) { stopAutoPagination('分页位置没有变化，已停止自动采集，请刷新消息核对。'); return }
    void press(next, true, position)
  }, 0)
}
function expireObservation() { stopAutoPagination(); stopObservation(); localTimedOut.value = true; observedNow.value = Date.now(); notice.value = '等待已超时，请核对当前媒体；需要继续时点击“继续等待”，不会再次翻页。' }
function stopWaiting() { stopAutoPagination(); stopObservation(); notice.value = '已停止自动观察，机器人原请求保持；可手动刷新或继续等待。' }
function armObservationDeadline(epoch: number) {
  clearTimeout(observationDeadlineTimer)
  const remaining = observationDeadline - Date.now()
  if (remaining <= 0) { if (epoch === observationEpoch) expireObservation(); return }
  observationDeadlineTimer = setTimeout(() => { observationDeadlineTimer = undefined; if (epoch === observationEpoch) expireObservation() }, remaining)
}
function scheduleObservation(epoch: number, first = false) {
  if (epoch !== observationEpoch || !observing.value || !ready.value || props.active === false) return
  const now = Date.now(), wait = preview.value?.wait
  observedNow.value = now
  if (wait?.timedOut || now >= observationDeadline) { expireObservation(); return }
  if (wait) observationDeadline = Math.min(observationDeadline, waitReceivedAt.value + wait.remainingMs)
  const remaining = Math.max(0, observationDeadline - now)
  if (!remaining) { expireObservation(); return }
  armObservationDeadline(epoch)
  const elapsed = wait ? wait.elapsedMs + Math.max(0, now - waitReceivedAt.value) : Math.max(0, now - windowStartedAt)
  observationTimer = setTimeout(() => { observationTimer = undefined; void observe(epoch) }, botObservationDelay(wait?.waitSeconds ?? waitSeconds.value, elapsed, remaining, first))
}
function startObservation() {
  stopObservation()
  if (props.active === false || !ready.value || !preview.value || createRequest.value || createdTask.value || preview.value.wait?.timedOut || (preview.value.state === 'READY' && !pressUnknown.value)) return
  const now = Date.now(), wait = preview.value.wait
  observationDeadline = wait ? Math.min(now + wait.remainingMs, windowStartedAt + wait.timeoutSeconds * 1000) : windowStartedAt + timeoutSeconds.value * 1000
  localTimedOut.value = false; observing.value = true
  scheduleObservation(observationEpoch, true)
}
async function observe(epoch: number) {
  const saved = preview.value
  if (epoch !== observationEpoch || !observing.value || !ready.value || !saved) return
  if (Date.now() >= observationDeadline) { expireObservation(); return }
  if (previewReadPending.value || busy.value || createRequest.value) { stopObservation(); return }
  const ticket = generation, account = props.accountId
  const flight = beginPreviewRead(); let accepted = false
  try {
    const value = await api<unknown>(base + '/preview/' + saved.id, { timeout: 60000 })
    if (!current(ticket, account) || !ready.value || epoch !== observationEpoch) return
    if (Date.now() >= observationDeadline) { expireObservation(); return }
    apply(value, saved.id)
    accepted = true
    if (preview.value?.state === 'READY' && !pressUnknown.value && !waitUnknown.value) stopObservation()
    else if (preview.value?.wait?.timedOut || Date.now() >= observationDeadline) expireObservation()
  } catch (cause) {
    if (current(ticket, account) && epoch === observationEpoch) {
      const invalid = discardInvalidPreview(cause)
      stopAutoPagination()
      if (!invalid) stopObservation()
      failed(cause, '观察回复未完成。')
      if (!invalid) error.value += ' 自动观察已停止，请手动刷新核对。'
    }
  } finally {
    finishPreviewRead(flight, accepted)
    if (epoch === observationEpoch && observing.value) scheduleObservation(epoch)
    if (accepted) scheduleAutoPage()
  }
}
async function open() {
  if (!ready.value || browsingLocked.value || previewReadPending.value || !source.value.trim() || !validGroupInterval.value) return
  stopAutoPagination(); stopObservation()
  const ticket = ++generation, account = props.accountId, input = source.value.trim(), autoEpoch = autoPaginationEpoch
  preview.value = null; selected.value = []; manualButton.value = null; createdTask.value = null
  creationRecheckRequired.value = false; creationFeedback.value = ''
  pressUnknown.value = false; pressRevision = null; waitUnknown.value = false; waitRevision = null; localTimedOut.value = false
  busy.value = 'open'; error.value = ''; notice.value = ''
  let accepted = false
  try {
    const value = await api<unknown>(base + '/preview', { method: 'POST', body: { source: input, ...(groupIntervalSeconds.value !== 60 ? { groupIntervalSeconds: groupIntervalSeconds.value } : {}), ...(recoveryRequest.value.trim() ? { recoveryRequest: recoveryRequest.value.trim() } : {}) }, timeout: 60000 })
    if (!current(ticket, account)) return
    apply(value, null); selected.value = []; createdTask.value = null; pressUnknown.value = false; pressRevision = null; waitUnknown.value = false; waitRevision = null; localTimedOut.value = false
    accepted = true
  } catch (cause) { if (current(ticket, account)) failed(cause, '读取机器人会话未完成。') }
  finally { if (current(ticket, account)) { busy.value = ''; if (accepted && autoPagination.value && autoEpoch === autoPaginationEpoch) startAutoPagination() } }
}
async function read(kind: 'refresh' = 'refresh') {
  if (kind !== 'refresh') return
  const saved = preview.value
  if (!saved || !ready.value || browsingLocked.value || previewReadPending.value || createdTask.value) return
  const resume = observing.value
  stopObservation()
  const ticket = generation, account = props.accountId, epoch = observationEpoch; busy.value = kind; const flight = beginPreviewRead(); error.value = ''; notice.value = ''
  if (resume) { observing.value = true; armObservationDeadline(epoch) }
  let accepted = false
  try {
    const value = await api<unknown>(base + '/preview/' + saved.id, { timeout: 60000 })
    if (current(ticket, account) && epoch === observationEpoch) {
      if (resume && Date.now() >= observationDeadline) { expireObservation(); return }
      apply(value, saved.id); accepted = true
      if (resume && preview.value?.state === 'READY' && !pressUnknown.value && !waitUnknown.value) stopObservation()
      else if (resume && preview.value?.wait?.timedOut) expireObservation()
    }
  } catch (cause) {
    if (current(ticket, account) && epoch === observationEpoch) {
      if (!discardInvalidPreview(cause) && resume) stopObservation()
      failed(cause, '读取消息未完成，请手动刷新。')
    }
  }
  finally {
    if (current(ticket, account)) {
      busy.value = ''
      if (props.active !== false && !preparingCreate.value && resume && accepted && epoch === observationEpoch && ready.value && preview.value && (preview.value.state !== 'READY' || pressUnknown.value || waitUnknown.value)) {
        observing.value = true; scheduleObservation(epoch)
      }
    }
    finishPreviewRead(flight, accepted)
  }
}
function chooseButton(button: BotButton) {
  if (autoPaging.value || !canPress.value || !button.supported) return
  manualButton.value = button
}
async function press(button: BotButton, automatic = false, position?: string) {
  const saved = preview.value
  if (!saved || autoPaging.value && !automatic || !canPress.value || !button.supported || !controls.value.some(value => value.id === button.id)) return
  let operationId: string
  try { operationId = botOperationId() }
  catch (cause) { stopAutoPagination(); failed(cause, '无法生成安全操作号，尚未点击分页按钮。'); return }
  const ticket = generation, account = props.accountId
  stopObservation(); windowStartedAt = Date.now(); localTimedOut.value = false; waitUnknown.value = false
  busy.value = 'press'; error.value = ''; notice.value = ''; manualButton.value = null; pressRevision = saved.revision
  try {
    const value = await api<unknown>(base + '/preview/' + saved.id + '/press', { method: 'POST', body: { operationId, revision: saved.revision, buttonId: button.id, waitSeconds: waitSeconds.value, timeoutSeconds: timeoutSeconds.value }, timeout: 60000 })
    if (!current(ticket, account)) return
    apply(value, saved.id); pressUnknown.value = preview.value?.state === 'NEEDS_REVIEW'
    if (preview.value?.state === 'READY' && cooldownSeconds.value) {
      pressUnknown.value = false; pressRevision = null
      return
    }
    if (position) autoVisited.add(position)
  } catch (cause) {
    if (current(ticket, account)) { stopAutoPagination(); pressUnknown.value = true; failed(cause, '翻页结果尚未确认。'); error.value += ' 请刷新消息核对，不会自动重复翻页。' }
  } finally { if (current(ticket, account)) { busy.value = ''; startObservation(); scheduleAutoPage() } }
}
async function continueWait() {
  const saved = preview.value
  if (!saved || !canContinueWait.value) return
  stopObservation(); windowStartedAt = Date.now(); waitRevision = saved.revision
  const ticket = generation, account = props.accountId; busy.value = 'wait'; error.value = ''; notice.value = ''; waitUnknown.value = true
  let accepted = false
  try {
    const value = await api<unknown>(base + '/preview/' + saved.id + '/wait', { method: 'POST', body: { revision: saved.revision, waitSeconds: waitSeconds.value, timeoutSeconds: timeoutSeconds.value }, timeout: 60000 })
    if (!current(ticket, account)) return
    apply(value, saved.id); waitUnknown.value = false; waitRevision = null; localTimedOut.value = false; accepted = true
    notice.value = '已继续等待回复，没有再次点击分页按钮。'
  } catch (cause) {
    if (current(ticket, account)) {
      if (cause instanceof ApiError && cause.status >= 400 && cause.status < 500) { waitUnknown.value = false; waitRevision = null }
      failed(cause, '继续等待的结果尚未确认。'); error.value += ' 请刷新消息核对，不会自动重复提交。'
    }
  } finally { if (current(ticket, account)) { busy.value = ''; if (accepted) startObservation() } }
}
function select(key: string) {
  if (inputLocked.value || createdTask.value || !selectableKeys.value.has(key)) return
  if (selectedKeys.value.has(key)) selected.value = selected.value.filter(value => value !== key)
  else selected.value = [...selected.value, key]
}
function selectAll() {
  if (inputLocked.value || createdTask.value) return
  selected.value = allSelected.value ? [] : selectable.value.map(media => media.key)
}
const directoryKey = (value: string) => value.trim().replaceAll('/', '\\').replace(/\\+$/, '').toLocaleLowerCase('en-US')
function taskMatches(value: unknown, request: Create): value is DownloadTask {
  return validTask(value as DownloadTask) && (value as DownloadTask).total === request.mediaKeys.length
    && directoryKey((value as DownloadTask).targetDirectory) === directoryKey(request.targetDirectory)
}
function pauseCreationPolling() {
  clearTimeout(preparationTimer); preparationTimer = undefined; preparationEpoch++; pollingCreation.value = false
}
function stopCreationWaiting() {
  pauseCreationPolling()
  stopAutoPagination()
  notice.value = '已停止页面等待，后台准备仍在进行；可点击“核对创建结果”查看原结果。'
}
function acceptPreparation(value: unknown, request: Create) {
  if (!validBotPreparation(value) || value.operationId !== request.operationId
    || value.state === 'READY' && !taskMatches(value.task, request)) throw new Error('下载准备回执与本次选择不符，请核对原创建结果。')
  preparation.value = value; creationFeedback.value = ''
  if (value.state === 'READY') {
    pauseCreationPolling(); createdTask.value = value.task; createRequest.value = null
    notice.value = '下载任务已创建，可到任务中心查看进度。'
  } else if (value.state === 'FAILED') {
    pauseCreationPolling(); stopAutoPagination(); createRequest.value = null; creationFailed(value.error!)
  }
}
function startCreationPolling() {
  pauseCreationPolling()
  if (!ready.value || props.active === false || !createRequest.value || preparation.value?.state !== 'PREPARING') return
  pollingCreation.value = true; scheduleCreationPoll(preparationEpoch)
}
function scheduleCreationPoll(epoch: number) {
  if (epoch !== preparationEpoch || !pollingCreation.value || !ready.value || props.active === false || !createRequest.value) return
  preparationTimer = setTimeout(() => { preparationTimer = undefined; void pollCreation(epoch) }, 2000)
}
async function pollCreation(epoch: number) {
  const request = createRequest.value
  if (!request || epoch !== preparationEpoch || !pollingCreation.value || !ready.value || props.active === false) return
  if (busy.value || preparingCreate.value || previewReadPending.value) { pauseCreationPolling(); return }
  const ticket = generation, account = props.accountId; busy.value = 'lookup'
  let accepted = false
  try {
    const result = await api<unknown>(base + '/preparations/' + request.operationId)
    if (!current(ticket, account) || epoch !== preparationEpoch || !ready.value) return
    acceptPreparation(result, request); accepted = true
  } catch (cause) {
    if (current(ticket, account) && epoch === preparationEpoch) {
      pauseCreationPolling(); stopAutoPagination(); failed(cause, '读取准备进度未完成，请核对原创建结果。'); creationFeedback.value = error.value
    }
  } finally {
    if (current(ticket, account)) busy.value = ''
    if (accepted) { scheduleCreationPoll(epoch); scheduleAutoPage() }
  }
}
async function create() {
  const saved = preview.value
  if (!saved || !canCreate.value) { if (!disposed && !createRequest.value && !createdTask.value) creationFeedback.value = creationHint.value || '当前媒体尚未就绪，请核对选择后再下载。'; return }
  const ticket = generation, account = props.accountId
  pauseCreationPolling(); preparation.value = null
  const epoch = preparationEpoch
  preparingCreate.value = true; pauseObservationQueue(); manualButton.value = null; error.value = ''; notice.value = ''; creationFeedback.value = ''
  try {
    const keys = [...selected.value], directory = targetDirectory.value.trim()
    const version = (media: BotMedia) => JSON.stringify([media.key, media.type, media.size, media.fileName, media.message.chatId, media.message.messageId])
    const savedMedia = new Map(saved.media.map(media => [media.key, media]))
    const versions = new Map(keys.map(key => [key, version(savedMedia.get(key)!)]))
    const flight = previewFlight
    if (flight && !await flight.done) {
      if (current(ticket, account)) { creationRecheckRequired.value = true; creationFailed(error.value || '消息核对未完成，请刷新消息核对后再下载。') }
      return
    }
    if (!current(ticket, account)) return
    if (!ready.value) { creationFailed('连接暂不可用，请恢复连接后核对已选媒体。'); return }
    const latest = preview.value
    if (!latest || latest.id !== saved.id) { creationFailed('本次资源已变化，请重新读取资源后选择媒体。'); return }
    const latestMedia = new Map(latest.media.map(media => [media.key, media]))
    if (keys.some(key => { const media = latestMedia.get(key); return !media || version(media) !== versions.get(key) })) {
      creationFailed('所选媒体已变化或不再可见，请核对当前媒体后再次点击下载。'); return
    }
    const request: Create = { operationId: botOperationId(), sourceId: latest.id, revision: latest.revision, mediaKeys: keys, targetDirectory: directory }
    createRequest.value = request; busy.value = 'create'
    try {
      const result = await api<unknown>(base + '/preparations', { method: 'POST', body: request, timeout: 60000 })
      if (!current(ticket, account)) return
      acceptPreparation(result, request)
    } catch (cause) {
      if (current(ticket, account)) {
        stopAutoPagination()
        failed(cause, '创建任务结果尚未确认。')
        if (cause instanceof ApiError && cause.status >= 400 && cause.status < 500) createRequest.value = null
        else error.value += ' 参数已冻结，请核对创建结果，不会自动重新提交。'
        creationFeedback.value = error.value
      }
    } finally { if (current(ticket, account)) busy.value = '' }
  } catch (cause) {
    if (current(ticket, account)) {
      stopAutoPagination()
      failed(cause, '准备下载任务未完成，请核对后重试。')
      if (createRequest.value) error.value += ' 参数已冻结，请核对创建结果，不会自动重新提交。'
      creationFeedback.value = error.value
    }
  } finally { if (current(ticket, account)) {
    preparingCreate.value = false; if (epoch === preparationEpoch) startCreationPolling()
    scheduleAutoPage()
  } }
}
async function lookup() {
  const request = createRequest.value
  if (!request || !ready.value || busy.value || props.active === false) return
  pauseCreationPolling()
  const ticket = generation, account = props.accountId, epoch = preparationEpoch; busy.value = 'lookup'; error.value = ''
  let accepted = false
  try {
    const result = await api<unknown>(base + '/preparations/' + request.operationId)
    if (!current(ticket, account) || epoch !== preparationEpoch || !ready.value) return
    acceptPreparation(result, request); accepted = true
  } catch (cause) { if (current(ticket, account) && epoch === preparationEpoch) { failed(cause, '核对任务未完成。'); creationFeedback.value = error.value } }
  finally { if (current(ticket, account)) { busy.value = ''; if (accepted) { startCreationPolling(); scheduleAutoPage() } } }
}
function continueBrowsing() {
  if (!ready.value || inputLocked.value || autoPaging.value || !createdTask.value) return
  preparation.value = null; createdTask.value = null; selected.value = []; notice.value = '可继续翻页或选择另一批媒体。'; creationFeedback.value = ''
}
function viewTasks() {
  if (autoPaging.value) stopAutoPagination('已停止自动采集。')
  emit('tasks', 'download')
}
onBeforeUnmount(() => { clearTimeout(cooldownTimer); pauseCreationPolling(); stopAutoPagination(); stopObservation(); disposed = true; generation++ })
</script>

<template>
  <section class="bot-download" aria-label="机器人下载">
    <div class="bot-source-panel">
    <p v-if="!preview" class="bot-help">先在 Telegram 打开机器人发来的目标页或组。</p>
    <div class="bot-source"><label>原资源链接或机器人用户名<input v-model="source" class="input" :disabled="browsingLocked" placeholder="机器人资源链接或 @用户名" maxlength="2048" autocomplete="off" @keydown.enter.prevent="open" /></label><button type="button" class="btn primary" :disabled="!ready || browsingLocked || previewReadPending || !source.trim() || !validGroupInterval" @click="open">{{ busy === 'open' ? '读取中…' : '读取当前页／组' }}</button></div>
    <label class="bot-auto-option"><input v-model="autoPagination" type="checkbox" :disabled="browsingLocked" />自动翻页采集至末页</label>
    <details class="bot-disclosure bot-advanced">
      <summary>高级等待设置</summary>
      <div class="bot-wait-settings">
        <label>分组翻页间隔（秒）
          <input v-model.number="groupIntervalSeconds" class="input" type="number" min="1" max="300" step="1" :disabled="browsingLocked" aria-describedby="bot-group-interval-help" />
          <small id="bot-group-interval-help">仅限“下一组（2/14）”，读取时生效。</small>
        </label>
        <label>回复稳定等待（秒）
          <input v-model.number="waitSeconds" class="input" type="number" min="2" max="60" step="1" :disabled="!ready || browsingLocked || observing || previewReadPending" aria-describedby="bot-quiet-help" />
          <small id="bot-quiet-help">最后一条回复后，需连续多久没有变化。</small>
        </label>
        <label>最长等待（秒）
          <input v-model.number="timeoutSeconds" class="input" type="number" min="15" max="300" step="1" :disabled="!ready || browsingLocked || observing || previewReadPending" aria-describedby="bot-timeout-help" />
          <small id="bot-timeout-help">每次翻页的回复时限，超时暂停采集。</small>
        </label>
      </div>
    </details>
    <details class="bot-disclosure bot-manual">
      <summary>自动恢复入口（选填）</summary>
      <label class="bot-field">原资源链接或完整口令
        <input v-model="recoveryRequest" class="input" :disabled="browsingLocked" placeholder="含 start 参数的链接，或 /start 资源编号" maxlength="4096" autocomplete="off" />
      </label>
      <p class="bot-help">用于原文件失效时重新获取。原链接含 start 参数时会自动保存。</p>
    </details>
    </div>
    <p v-if="!validGroupInterval" class="notice warning">分组翻页间隔应为 1～300 秒。</p>
    <p v-if="!waitSettingsValid" class="notice warning" role="status">稳定等待为 2～60 秒。最长等待为 15～300 秒，且至少是稳定等待的两倍。</p>
    <p v-if="!authorized" class="notice warning">请先在设置中连接 Telegram。</p>
    <div v-if="error" class="notice warning" role="alert">{{ error }}</div><p v-if="notice" class="bot-notice" role="status">{{ notice }}</p>
    <template v-if="preview">
      <div class="bot-session">
      <header class="bot-preview-heading"><div><strong>{{ preview.bot.title }}</strong><span class="status-pill">{{ pageLabel }}</span></div><button type="button" class="btn" :disabled="!ready || browsingLocked || previewReadPending || !!createdTask" @click="read('refresh')"><AppIcon name="refresh" />{{ busy === 'refresh' ? '读取中…' : '刷新消息' }}</button></header>
      <div class="bot-auto-status" role="status"><template v-if="autoPaging"><strong>正在自动采集</strong><button type="button" class="btn" @click="stopAutoPagination('已停止自动采集。')">停止自动采集</button></template><button v-else-if="preview.paginationStatus !== 'END' && !createdTask" type="button" class="btn" :disabled="!canBrowsePage" @click="startAutoPagination">自动采集后续页／组</button></div>
      <p v-if="cooldownSeconds" class="bot-help"><AppIcon name="clock" />{{ cooldownSeconds }} 秒后可翻页</p>
      <p v-if="paginationNotice" :class="['notice', { warning: !reviewingAutoPage }]" role="status">{{ paginationNotice }}</p>
      <div v-if="preview.state !== 'READY' || pressUnknown || waitUnknown || waitingExpired" class="bot-wait-status" role="status"><strong v-if="waitingExpired">等待回复超时</strong><strong v-else-if="waitUnknown">请刷新消息核对等待状态</strong><strong v-else-if="observing">等待回复稳定 · 最多剩余 {{ remainingSeconds }} 秒</strong><strong v-else>已停止等待回复</strong><button v-if="observing" type="button" class="btn" @click="stopWaiting">停止等待</button><button v-else type="button" class="btn" :disabled="!canContinueWait" @click="continueWait">{{ busy === 'wait' ? '提交中…' : '继续等待' }}</button></div>
      <div v-if="recommendation" v-show="!autoPaging" class="bot-buttons"><button type="button" class="btn primary bot-next" :disabled="!canPress || autoPaging" @click="press(recommendation)">{{ busy === 'press' ? '翻页中…' : '下一页／组：' + recommendation.text }}</button></div>
      <details v-if="manualControls.length" v-show="!autoPaging" class="bot-disclosure bot-manual"><summary>其他分页按钮</summary><div class="bot-buttons"><button v-for="button in manualControls" :key="button.id" type="button" class="btn" :disabled="!canPress || autoPaging" @click="chooseButton(button)">{{ button.text }}</button></div></details>
      <div v-if="manualButton" class="bot-confirm" role="group" aria-label="确认分页按钮"><p>将点击“{{ manualButton.text }}”。请确认这是你要使用的分页按钮。</p><button type="button" class="btn primary" :disabled="!canPress || autoPaging" @click="press(manualButton)">确认点击</button><button type="button" class="btn" @click="manualButton=null">取消</button></div>
      <details v-if="preview.messages.length" class="bot-disclosure bot-messages"><summary>机器人回复（{{ preview.messages.length }}）</summary><article v-for="message in preview.messages" :key="message.id"><p>{{ message.text || '媒体消息' }}</p><small v-if="message.media.length">{{ message.media.length }} 个媒体</small></article></details>
      </div>
      <div class="bot-media-toolbar"><div><strong>已读取 {{ visibleMedia.length }} 个媒体</strong><span class="bot-selection-count" aria-live="polite">已选 {{ selected.length }} 个</span></div><div class="segmented bot-view-switch" role="group" aria-label="机器人媒体显示方式"><button type="button" :class="{selected:display==='list'}" :aria-pressed="display==='list'" @click="display='list'">列表</button><button type="button" :class="{selected:display==='cards'}" :aria-pressed="display==='cards'" @click="display='cards'">卡片</button></div></div>
      <button v-if="selectable.length" type="button" class="btn bot-select-all" :disabled="inputLocked || !!createdTask" @click="selectAll">{{ allSelected ? '取消全选' : '全选媒体' }}</button>
      <div :class="['bot-media',display]"><label v-for="media in visibleMedia" :key="media.key" class="bot-media-item"><input type="checkbox" :checked="selectedKeys.has(media.key)" :disabled="inputLocked || !!createdTask || media.size<=0" @change="select(media.key)" /><span class="bot-media-icon"><AppIcon :name="media.type==='PHOTO'?'photo':media.type==='VIDEO'?'video':media.type==='AUDIO'?'audio':'file'" /></span><span class="bot-media-info"><strong>{{ media.fileName }}</strong><small>{{ botMediaNames[media.type] }} · {{ formatMediaBytes(media.size) }}</small><span v-if="media.caption">{{ media.caption }}</span></span></label></div>
      <p v-if="!visibleMedia.length" class="bot-help">当前页／组没有可下载媒体。</p>
      <label class="bot-directory">保存目录<input v-model="targetDirectory" class="input" :disabled="inputLocked || !!createdTask" placeholder="例如 D:\TelegramDownloads" autocomplete="off" /></label>
      <p v-if="preview.recoveryAvailable === false" class="bot-help" role="status">尚未识别资源口令。若原文件失效，可在任务详情补填。</p>
    </template>
    <Teleport :disabled="!actionTarget" :to="actionTarget || 'body'" defer><div v-if="preview || downloadStatus" class="bot-download-footer">
      <p v-if="creationHint && !downloadStatus" class="bot-help" role="status">{{ creationHint }}</p>
      <p v-if="downloadStatus" :class="['notice','bot-download-feedback',createdTask?'success':preparingCreate || busy==='lookup' || pollingCreation && preparation?.state==='PREPARING'?'':'warning']" role="status" aria-live="polite">{{ downloadStatus }}</p>
      <div v-if="preview || createRequest || createdTask" class="bot-download-actions"><template v-if="createRequest"><button type="button" class="btn primary" :disabled="!ready || !!busy" @click="lookup">核对创建结果</button><button v-if="pollingCreation" type="button" class="btn" @click="stopCreationWaiting">停止等待</button></template><button v-else-if="!createdTask" type="button" class="btn primary" :disabled="!canCreate" @click="create()">{{ preparingCreate && busy !== 'create' ? '正在核对已选媒体…' : busy === 'create' ? '创建中…' : '下载选中媒体' }}</button><template v-if="createdTask"><button type="button" class="btn primary" @click="viewTasks">查看下载任务</button><button type="button" class="btn" :disabled="!ready || browsingLocked" @click="continueBrowsing">继续浏览机器人</button></template></div>
    </div></Teleport>
  </section>
</template>

<style scoped>
.bot-download { min-width: 0; }
.bot-source-panel, .bot-session { padding: 16px; margin-bottom: 14px; border: 1px solid var(--line); border-radius: var(--radius); }
.bot-source-panel { background: var(--surface-subtle); }
.bot-source { display: flex; align-items: flex-end; gap: 8px; }
.bot-source > label { flex: 1; min-width: 0; }
.bot-source > .btn { min-height: max(42px, var(--control-height)); flex: none; }
.bot-source > label, .bot-field, .bot-directory, .bot-wait-settings label { display: grid; gap: 6px; font-size: var(--text-sm); font-weight: 650; }
.bot-field, .bot-directory { margin-top: 12px; }
.bot-help, .bot-notice { color: var(--muted); font-size: var(--text-sm); margin: 8px 0; }
.bot-help .icon { display: inline-block; vertical-align: text-bottom; width: 15px; height: 15px; margin-right: 5px; }
.bot-notice { color: var(--success); }
.bot-auto-option { display: flex; align-items: center; gap: 8px; width: fit-content; margin: 12px 0; cursor: pointer; }
.bot-auto-option input, .bot-media-item input { width: 16px; height: 16px; margin: 0; flex: none; }
.bot-disclosure { margin-top: 10px; font-size: var(--text-sm); }
.bot-disclosure > summary { width: fit-content; color: var(--accent); font-weight: 600; }
.bot-wait-settings { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 12px; margin-top: 10px; align-items: start; }
.bot-wait-settings small { display: block; color: var(--muted); font-size: var(--text-xs); font-weight: 400; }
.bot-preview-heading, .bot-auto-status, .bot-wait-status, .bot-media-toolbar { display: flex; align-items: center; justify-content: space-between; flex-wrap: wrap; gap: 8px 12px; }
.bot-preview-heading > div, .bot-media-toolbar > div:first-child { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; min-width: 0; }
.bot-preview-heading strong, .bot-media-toolbar strong { color: var(--ink); font-size: 16px; overflow-wrap: anywhere; }
.bot-preview-heading span, .bot-selection-count { color: var(--muted); font-size: var(--text-sm); }
.bot-auto-status { justify-content: flex-start; margin-top: 10px; }
.bot-auto-status:empty { display: none; }
.bot-auto-status > strong { color: var(--accent); font-size: var(--text-sm); }
.bot-wait-status { padding: 9px 12px; margin-top: 10px; border-radius: var(--control-radius); background: var(--accent-wash); font-size: var(--text-sm); }
.bot-session .notice { margin: 10px 0; }
.bot-buttons, .bot-download-actions { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; margin-top: 10px; }
.bot-buttons .btn { max-width: 100%; overflow-wrap: anywhere; }
.bot-confirm { padding: 12px; margin-top: 8px; border-radius: var(--control-radius); background: var(--surface-subtle); }
.bot-confirm p { margin-bottom: 7px; overflow-wrap: anywhere; }
.bot-confirm .btn { margin-right: 8px; }
.bot-messages article { padding: 8px 0; border-bottom: 1px solid var(--line); }
.bot-messages article p, .bot-media-info > span { white-space: pre-wrap; overflow-wrap: anywhere; }
.bot-messages small { color: var(--muted); }
.bot-media-toolbar { margin: 18px 0 10px; }
.bot-select-all { margin-bottom: 10px; }
.bot-media { border: 1px solid var(--line); border-radius: var(--control-radius); }
.bot-media:empty { display: none; }
.bot-media-item { display: flex; align-items: center; gap: 10px; padding: 10px 12px; min-width: 0; cursor: pointer; }
.bot-media-item + .bot-media-item { border-top: 1px solid var(--line); }
.bot-media-item:hover { background: var(--surface-subtle); }
.bot-media-item:has(input:checked) { background: var(--accent-wash); }
.bot-media-icon { display: grid; place-items: center; flex: none; width: 36px; height: 36px; border-radius: var(--control-radius); background: var(--surface-subtle); color: var(--accent); }
.bot-media-info { min-width: 0; display: grid; overflow-wrap: anywhere; }
.bot-media-info small, .bot-media-info > span { font-size: var(--text-xs); color: var(--muted); }
.bot-media.cards { display: grid; gap: 10px; grid-template-columns: repeat(auto-fill, minmax(min(160px, 100%), 1fr)); border: 0; }
.bot-media.cards .bot-media-item { align-items: flex-start; flex-wrap: wrap; border: 1px solid var(--line); border-radius: var(--control-radius); }
.bot-media.cards .bot-media-info { flex-basis: 100%; }
.bot-download-footer { display: flex; align-items: center; justify-content: space-between; flex-wrap: wrap; gap: 8px 12px; }
.bot-download-footer .notice, .bot-download-footer .bot-help { margin: 0; }
.bot-download-actions { margin: 0 0 0 auto; justify-content: flex-end; }
@media (max-width: 560px) {
  .bot-source { flex-wrap: wrap; }
  .bot-source > label { flex-basis: 100%; }
  .bot-wait-settings { grid-template-columns: minmax(0, 1fr); }
  .bot-source-panel, .bot-session { padding: 12px; }
}
</style>
