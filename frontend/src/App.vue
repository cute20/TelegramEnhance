<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, reactive, ref, watch } from 'vue'
import AppIcon from './components/AppIcon.vue'
import LibraryWorkspace from './components/LibraryWorkspace.vue'
import TransferComposer from './components/TransferComposer.vue'
import TransferTasks from './components/TransferTasks.vue'
import RuleWorkspace from './components/RuleWorkspace.vue'
import ThumbnailCacheSettings from './components/ThumbnailCacheSettings.vue'
import DownloadSettings from './components/DownloadSettings.vue'
import LocalPreferencesSettings from './components/LocalPreferencesSettings.vue'
import { validTaskCategory, type TaskCategory } from './taskCategories'
import { api, ApiError, clearAppToken, hasAppToken, type Bootstrap, type Diagnostics, type ProxyType, type Settings, type TelegramStatus, type TransferPreferences } from './api'
import { invalidateThumbnails } from './thumbnailMemory'

type Page = 'library' | 'tasks' | 'rules' | 'settings'
type WorkbenchLocation = { page: Page; post?: { key: string; account: string } }
type AuthKind = 'phone' | 'code' | 'password' | 'email' | 'emailCode'
const navigation: { id: Page; label: string; icon: string }[] = [
  { id: 'library', label: '我的资源库', icon: 'library' },
  { id: 'tasks', label: '任务中心', icon: 'tasks' },
  { id: 'rules', label: '自动规则', icon: 'rules' },
  { id: 'settings', label: '设置', icon: 'settings' },
]
function readPreference(key:string) { try { return window.sessionStorage?.getItem(key) ?? '' } catch { return '' } }
function storePreference(key:string,value:string) { try { window.sessionStorage?.setItem(key,value) } catch { /* The page remains usable without browser storage. */ } }
const rememberedPage = readPreference('workbench-page')
const page = ref<Page>(navigation.some(item=>item.id===rememberedPage) ? rememberedPage as Page : 'settings')
const libraryLocation = ref<WorkbenchLocation['post']>()
const libraryVisited = ref(page.value === 'library')
const rulesVisited = ref(page.value === 'rules')
const pageScroll:Partial<Record<Page,number>>={}
const railCollapsed = ref(readPreference('workbench-navigation-collapsed') === 'true')
function toggleNavigation(){railCollapsed.value=!railCollapsed.value;storePreference('workbench-navigation-collapsed',String(railCollapsed.value))}
let pageChosen = !!rememberedPage
const settingsVisited = ref(page.value === 'settings')
type SettingsTab='connection'|'storage'|'diagnostics'
const settingsTab=ref<SettingsTab>(['connection','storage','diagnostics'].includes(readPreference('workbench-settings-tab'))?readPreference('workbench-settings-tab') as SettingsTab:'connection')
function selectSettingsTab(value:SettingsTab){settingsTab.value=value;storePreference('workbench-settings-tab',value)}
const currentPage = computed(() => navigation.find(item => item.id === page.value)!)
const loading = ref(hasAppToken)
const busy = ref('')
const error = ref('')
const notice = ref('')
const serviceReachable = ref(false)
const accessInvalid = ref(!hasAppToken)
const exited = ref(false)
const telegram = ref<TelegramStatus | null>(null)
watch([() => telegram.value?.userId ?? null, () => telegram.value?.authState === 'READY', accessInvalid, exited],
  ([account, ready, invalid, closed], [previousAccount, wasReady, wasInvalid, wasClosed]) => {
    if (account !== previousAccount || wasReady && !ready || invalid && !wasInvalid || closed && !wasClosed) invalidateThumbnails()
  }, { flush: 'sync' })
const diagnostics = ref<Diagnostics | null>(null)
const savedSettings = ref<Settings | null>(null)
const transferPreferences = ref<TransferPreferences>({defaultDownloadDirectory:'',downloadConcurrency:1})
const form = reactive({ apiId: '', apiHash: '', proxyType: 'DIRECT' as ProxyType, host: '', port: '', username: '', password: '' })
const authValue = ref('')
const currentTime = ref(Date.now())
const proxyResult = ref<{ level: string; message: string; milliseconds: number } | null>(null)
const proxyTestCurrent = ref(false)
const confirmation = ref<'logout' | null>(null)
const dialog = ref<HTMLDialogElement | null>(null)
const newTransferOpen = ref(false)
const transferDirection = ref<'download'|'upload'>('download'),transferMode=ref<'ONCE'|'RULE'>('ONCE')
const ruleCategory=ref<'download'|'upload'>('download'),ruleRefresh=ref(0)
function openTransfer(direction:'download'|'upload'='download',mode:'ONCE'|'RULE'='ONCE') {
  if(!canOperate.value||!['download','upload'].includes(direction)||!['ONCE','RULE'].includes(mode))return
  transferDirection.value=direction;transferMode.value=mode;newTransferOpen.value=true
}
function openRule(direction:'download'|'upload'){openTransfer(direction,'RULE')}
function ruleSaved(direction:'download'|'upload'){
  if(!['download','upload'].includes(direction))return
  newTransferOpen.value=false;ruleCategory.value=direction;ruleRefresh.value++;navigate('rules')
}
const taskRefresh = ref(0)
const taskCategory = ref<TaskCategory>('all')
function rememberLocation(location: WorkbenchLocation, replace = false) {
  const state = { ...window.history?.state, telegramWorkbench: location }
  if (replace) window.history?.replaceState(state, '')
  else window.history?.pushState(state, '')
}
function recordLibraryPost(key: string, account: string) {
  if (page.value !== 'library' || account !== telegram.value?.userId) return
  const post = { key, account }
  rememberLocation({ page: 'library', post })
  libraryLocation.value = post
}
function clearLibraryPost(userBack: boolean) {
  if (!libraryLocation.value || page.value !== 'library') return
  if (userBack && window.history?.state?.telegramWorkbench?.post) {
    window.history.back()
  } else {
    libraryLocation.value = undefined
    rememberLocation({ page: 'library' }, true)
  }
}
function restoreLocation(event: PopStateEvent) {
  const location = event.state?.telegramWorkbench as WorkbenchLocation | undefined
  if (!location || !navigation.some(item => item.id === location.page)) return
  navigate(location.page, 'restore')
  libraryLocation.value = location.page === 'library' ? location.post : undefined
}
function navigate(next: Page, historyMode: 'push' | 'replace' | 'restore' = 'push') {
  pageChosen = true
  if (!navigation.some(item => item.id === next) || page.value === next) return
  pageScroll[page.value]=Number.isFinite(window.scrollY)?window.scrollY:0
  page.value = next
  libraryLocation.value = undefined
  if (historyMode !== 'restore') rememberLocation({ page: next }, historyMode === 'replace')
  storePreference('workbench-page',next)
  if (next === 'library') libraryVisited.value = true
  if (next === 'rules') rulesVisited.value = true
  void nextTick(()=>window.scrollTo?.({top:pageScroll[next]??0,behavior:'auto'}))
  if (next === 'settings') settingsVisited.value = true
  settingsReadGeneration++
  if (next === 'settings') void refreshSettingsPage()
}
function openTasks(category: TaskCategory = 'download') {
  if (!validTaskCategory(category)) return
  taskCategory.value = category; taskRefresh.value++; newTransferOpen.value = false; navigate('tasks')
}
const canOperate = computed(() => !loading.value && !busy.value && !accessInvalid.value && !exited.value && serviceReachable.value)
let pollTimer: number | undefined
let clockTimer: number | undefined
let disposed = false
let statusRequestPending = false
let settingsReadGeneration = 0, settingsVersion = 0, settingsReadPending = false, settingsReadQueued = false

const authLabels: Record<string, string> = {
  DISCONNECTED: '尚未连接', STARTING: '正在启动', WAIT_PHONE: '等待手机号', WAIT_CODE: '等待验证码',
  WAIT_PASSWORD: '等待两步验证', WAIT_EMAIL: '等待邮箱', WAIT_EMAIL_CODE: '等待邮箱验证码',
  WAIT_REGISTRATION: '需要注册账号', WAIT_OTHER_DEVICE: '等待其他设备确认', READY: '已完成授权',
  CLOSING: '正在断开', CLOSED: '已断开', ERROR: '连接出错',
}
const connectionLabels: Record<string, string> = {
  DISCONNECTED: '未连接', UNKNOWN: '等待连接状态', CONNECTING: '正在连接 Telegram',
  CONNECTING_TO_PROXY: '正在连接代理', WAITING_FOR_NETWORK: '等待网络', UPDATING: '正在同步', READY: 'Telegram 已连接',
}
const authLabel = computed(() => telegram.value ? authLabels[telegram.value.authState] ?? `未知授权状态：${telegram.value.authState}` : '等待读取状态')
const connectionLabel = computed(() => {
  if (exited.value) return '已请求关闭项目'
  if (accessInvalid.value) return '请从启动脚本打开'
  if (loading.value) return '正在连接本机服务'
  if (!serviceReachable.value) return '本机服务连接中断'
  const state = telegram.value?.connectionState ?? 'UNKNOWN'
  if (state === 'READY' && telegram.value?.authState !== 'READY') return 'Telegram 网络已连通，账号尚未授权'
  return connectionLabels[state] ?? state
})
const connected = computed(() => serviceReachable.value && !exited.value && telegram.value?.authState === 'READY')
const online = computed(() => connected.value && telegram.value?.connectionState === 'READY')
const nativeLabel = computed(() => telegram.value ? (telegram.value.nativeLoaded ? '原生库已加载' : '原生库未加载') : '等待检查')
// Initialization errors still own a native client; disconnect it before changing settings or reconnecting.
const activeSession = computed(() => !!telegram.value && !['DISCONNECTED', 'CLOSED'].includes(telegram.value.authState))
const authStep = computed<{ kind: AuthKind; label: string; placeholder: string; type: string; autocomplete: string; help: string } | null>(() => {
  switch (telegram.value?.authState) {
    case 'WAIT_PHONE': return { kind: 'phone', label: 'Telegram 手机号', placeholder: '+86 …', type: 'tel', autocomplete: 'tel', help: '填写已有 Telegram 账号的手机号，包含国际区号。' }
    case 'WAIT_CODE': return { kind: 'code', label: '登录验证码', placeholder: '输入收到的验证码', type: 'text', autocomplete: 'one-time-code', help: '' }
    case 'WAIT_PASSWORD': return { kind: 'password', label: '两步验证密码', placeholder: '输入 Telegram 两步验证密码', type: 'password', autocomplete: 'off', help: '' }
    case 'WAIT_EMAIL': return { kind: 'email', label: '授权邮箱', placeholder: 'name@example.com', type: 'email', autocomplete: 'email', help: '' }
    case 'WAIT_EMAIL_CODE': return { kind: 'emailCode', label: '邮箱验证码', placeholder: '输入邮箱收到的验证码', type: 'text', autocomplete: 'one-time-code', help: '' }
    default: return null
  }
})
const authorizationHint = computed(() => {
  const status = telegram.value
  if (status?.authHint) return status.authHint
  if (status?.authState !== 'WAIT_CODE') return ''
  if (!status.codeDelivery || status.codeDelivery.type === 'TelegramMessage') return '验证码已请求发送到已登录的 Telegram 客户端，请查看官方 Telegram 服务消息，不是短信。'
  return 'Telegram 已要求输入登录验证码，请查看账号对应的实际收码方式。'
})
const resendCountdown = computed(() => {
  const deadline = telegram.value?.codeDelivery?.resendAvailableAt
  return deadline == null ? 0 : Math.max(0, Math.ceil((deadline - currentTime.value) / 1000))
})
const canResendCode = computed(() => telegram.value?.authState === 'WAIT_CODE'
  && !!telegram.value.codeDelivery?.nextType
  && telegram.value.codeDelivery.canResend
  && resendCountdown.value === 0)
const dirty = computed(() => {
  const saved = savedSettings.value
  return !!saved && (form.apiId !== (saved.apiId ? String(saved.apiId) : '') || !!form.apiHash || form.proxyType !== saved.proxy.type || form.host !== (saved.proxy.host ?? '') || form.port !== (saved.proxy.port ? String(saved.proxy.port) : '') || form.username !== (saved.proxy.username ?? '') || !!form.password)
})

function reportError(cause: unknown) {
  error.value = cause instanceof Error ? cause.message : '操作失败，请重试。'
  if (cause instanceof ApiError && (cause.status === 401 || cause.status === 403)) {
    accessInvalid.value = true
    stopPolling()
  }
}
function applyTelegram(status: TelegramStatus) {
  if (telegram.value?.authState !== status.authState) authValue.value = ''
  currentTime.value = Date.now()
  telegram.value = status
  if(status.authState==='READY'&&!pageChosen)navigate('library', 'replace')
}
function applySettings(settings: Settings) {
  settingsVersion++
  savedSettings.value = settings
  Object.assign(form, {
    apiId: settings.apiId ? String(settings.apiId) : '', apiHash: '', proxyType: settings.proxy.type,
    host: settings.proxy.host ?? '', port: settings.proxy.port ? String(settings.proxy.port) : '', username: settings.proxy.username ?? '', password: '',
  })
}
async function refreshSettingsPage() {
  if (disposed || exited.value || accessInvalid.value || loading.value || busy.value || !hasAppToken || page.value !== 'settings') return
  if (settingsReadPending) { settingsReadQueued = true; return }
  const request = settingsReadGeneration, version = settingsVersion, wasDirty = dirty.value
  settingsReadPending = true; settingsReadQueued = false
  const current = () => !disposed && !exited.value && !accessInvalid.value && page.value === 'settings'
    && request === settingsReadGeneration && version === settingsVersion && !busy.value
  try {
    const results = await Promise.allSettled([api<Settings>('/settings'), api<Diagnostics>('/diagnostics')])
    if (!current()) return
    const [settings, runtime] = results
    if (runtime.status === 'fulfilled') diagnostics.value = runtime.value
    // A navigation read must never replace a draft or a newer save response.
    if (settings.status === 'fulfilled' && !wasDirty && !dirty.value) applySettings(settings.value)
    const failed = results.find(result => result.status === 'rejected')
    if (failed?.status === 'rejected') reportError(failed.reason)
  } finally {
    settingsReadPending = false
    if (settingsReadQueued) { settingsReadQueued = false; void refreshSettingsPage() }
  }
}
function stopPolling() { window.clearTimeout(pollTimer); pollTimer = undefined }
function schedulePoll() {
  stopPolling()
  if (!disposed && !exited.value && !accessInvalid.value) pollTimer = window.setTimeout(poll, 2000)
}
async function readStatus() {
  if (statusRequestPending) return
  statusRequestPending = true
  try {
    const status = await api<TelegramStatus>('/telegram')
    if (!exited.value) { applyTelegram(status); serviceReachable.value = true }
  } catch (cause) {
    serviceReachable.value = false
    if (cause instanceof ApiError && [401, 403].includes(cause.status)) reportError(cause)
    throw cause
  } finally { statusRequestPending = false }
}
async function poll() {
  try {
    if (!savedSettings.value) { await bootstrap(); return }
    await readStatus()
  } catch { /* Persistent connection banner presents service interruption. */ }
  schedulePoll()
}
async function bootstrap() {
  if (exited.value || !hasAppToken) return
  stopPolling()
  loading.value = true
  error.value = ''
  try {
    const initial = await api<Bootstrap>('/bootstrap')
    if(initial.transferPreferences)transferPreferences.value=initial.transferPreferences
    applySettings(initial.settings)
    applyTelegram(initial.telegram)
    diagnostics.value = initial.diagnostics
    serviceReachable.value = true
    accessInvalid.value = false
  } catch (cause) { serviceReachable.value = false; reportError(cause) }
  finally { loading.value = false; schedulePoll() }
}
function settingsPayload() {
  const apiId = Number(form.apiId)
  if (!Number.isInteger(apiId) || apiId <= 0 || apiId > 2147483647) throw new Error('请填写有效的 Telegram API ID（正整数）。')
  if (!savedSettings.value?.apiHashStored && !form.apiHash.trim()) throw new Error('请填写 Telegram API Hash。')
  if (form.apiHash.trim() && !/^[a-fA-F0-9]{32}$/.test(form.apiHash.trim())) throw new Error('API Hash 应为 32 位十六进制字符，请检查应用凭证。')
  const port = Number(form.port)
  if ((form.proxyType === 'HTTP' || form.proxyType === 'SOCKS5')) {
    if (!form.host.trim()) throw new Error('请填写代理主机地址。')
    if (!Number.isInteger(port) || port < 1 || port > 65535) throw new Error('代理端口应为 1–65535 之间的整数。')
  }
  return { apiId, apiHash: form.apiHash.trim(), proxy: { type: form.proxyType, host: form.host.trim(), port: Number.isInteger(port) && port > 0 ? port : 0, username: form.username.trim(), password: form.password } }
}
async function saveSettings() {
  if(activeSession.value&&savedSettings.value&&(form.apiId!==String(savedSettings.value.apiId)||!!form.apiHash.trim()))
    throw new Error('修改 API ID 或 API Hash 请先断开 Telegram；代理可以直接保存并应用。')
  const saved = await api<Settings>('/settings', { method: 'PUT', body: settingsPayload(), timeout: 65000 })
  applySettings(saved)
  proxyTestCurrent.value = false
}
async function run(label: string, action: () => Promise<void>) {
  if (!canOperate.value) return
  busy.value = label; error.value = ''; notice.value = ''
  try { await action() } catch (cause) { reportError(cause) } finally { busy.value = '' }
}
function save() {
  return run('save', async () => {
    await saveSettings()
    notice.value = activeSession.value ? '代理设置已保存并应用。切换期间可能短暂重连，Telegram 登录会话保留。' : '设置已保存到本机。'
  })
}
function connect() {
  return run('connect', async () => {
    await saveSettings()
    await api('/telegram/connect', { method: 'POST' })
    await readStatus()
    notice.value = '已提交连接请求，请继续按授权状态完成验证。'
  })
}
function authenticate() {
  const step = authStep.value
  if (!step) return
  return run('auth', async () => {
    const value = step.kind === 'password' ? authValue.value : authValue.value.trim()
    if (!value) throw new Error(`请填写${step.label}。`)
    try { await api('/telegram/auth', { method: 'POST', body: { kind: step.kind, value } }); await readStatus() }
    finally { authValue.value = '' }
  })
}
function resendCode() {
  // Recheck the absolute server deadline at click time as well as in the UI.
  currentTime.value = Date.now()
  if (!canResendCode.value) return
  return run('resend', async () => {
    const status = await api<TelegramStatus>('/telegram/auth/resend', { method: 'POST' })
    applyTelegram(status)
    authValue.value = ''
    notice.value = '已请求 Telegram 重新发送验证码，请按更新后的提示查看收码方式。'
  })
}
function disconnect() {
  return run('disconnect', async () => {
    await api('/telegram/disconnect', { method: 'POST' }); authValue.value = ''; await readStatus()
    notice.value = '已请求断开 Telegram，保留本机会话。下次连接将尝试复用有效授权。'
  })
}
function testProxy() {
  return run('proxy', async () => {
    if (dirty.value) throw new Error('请先保存当前设置，再检查已保存的代理配置。')
    proxyResult.value = await api('/proxy/test', { method: 'POST', timeout: 30000 })
    proxyTestCurrent.value = true
  })
}
function refreshDiagnostics() {
  return run('diagnostics', async () => { diagnostics.value = await api<Diagnostics>('/diagnostics'); notice.value = '本机诊断已更新。' })
}
async function openConfirmation(kind: 'logout') { confirmation.value = kind; await nextTick(); dialog.value?.showModal() }
function closeConfirmation() { dialog.value?.close(); confirmation.value = null }
async function confirmAction() {
  const kind = confirmation.value
  closeConfirmation()
  if (kind === 'logout') {
    await run('logout', async () => {
      await api('/telegram/logout', { method: 'POST' }); authValue.value = ''; await readStatus()
      notice.value = '已请求注销此设备的 Telegram 会话，下次连接需要重新授权。'
    })
  }
}
function exitProject() {
  return run('exit', async () => {
    stopPolling()
    try {
      await api('/app/exit', { method: 'POST' }); exited.value = true; stopPolling(); window.clearInterval(clockTimer); serviceReachable.value = false
      authValue.value = ''; form.apiHash = ''; form.password = ''; clearAppToken(); notice.value = ''
    } catch (cause) { schedulePoll(); throw cause }
  })
}
onMounted(() => { clockTimer = window.setInterval(() => { currentTime.value = Date.now() }, 1000); return bootstrap() })
onMounted(() => {
  rememberLocation({ page: page.value }, true)
  if (window.history) window.history.scrollRestoration = 'manual'
  window.addEventListener?.('popstate', restoreLocation)
})
onBeforeUnmount(() => {
  window.removeEventListener?.('popstate', restoreLocation)
})
onBeforeUnmount(() => { disposed = true; stopPolling(); window.clearInterval(clockTimer) })
</script>

<template>
  <a class="skip-link" href="#main">跳到主内容</a>
  <div :class="['shell', { 'rail-collapsed': railCollapsed }]">
    <aside id="workspace-rail" class="rail">
      <div class="brand">
        <span class="brand-mark"><AppIcon name="telegram" /></span>
        <span class="brand-name">Telegram 资源台</span>
        <button type="button" class="icon-btn navigation-toggle" :title="railCollapsed ? '展开导航' : '折叠导航'"
          :aria-label="railCollapsed ? '展开导航' : '折叠导航'" aria-controls="workspace-rail" :aria-expanded="!railCollapsed" @click="toggleNavigation">
          <AppIcon name="panel" />
        </button>
      </div>
      <nav class="workspace-nav" aria-label="主导航">
        <button v-for="item in navigation" :key="item.id" type="button"
          :class="['nav-item', { active: page === item.id }]"
          :aria-current="page === item.id ? 'page' : undefined"
          :aria-label="item.label" :title="item.label" @click="navigate(item.id)">
          <AppIcon :name="item.icon" /><span>{{ item.label }}</span>
        </button>
      </nav>
      <div class="rail-footer">
        <button class="rail-account" type="button" :title="connectionLabel" :aria-label="'Telegram 账号 · ' + connectionLabel" @click="navigate('settings'); selectSettingsTab('connection')">
          <span class="avatar"><AppIcon name="telegram" /><span :class="['connection-dot', { online }]" /></span>
          <span class="rail-account-text">
            <strong>{{ connected ? telegram?.displayName || 'Telegram 账号' : 'Telegram 账号' }}</strong>
            <small>{{ connectionLabel }}</small>
          </span>
        </button>
        <div class="rail-actions" role="group" aria-label="项目操作">
          <button class="btn primary new-transfer" type="button" title="新建传输" aria-label="新建传输" :disabled="!canOperate" @click="openTransfer()">
            <AppIcon name="plus" /><span>新建传输</span>
          </button>
          <button class="btn quiet close-project" type="button" title="关闭项目" :aria-label="busy === 'exit' ? '正在关闭项目' : '关闭项目'" :disabled="!canOperate" @click="exitProject">
            <AppIcon name="power" /><span>{{ busy === 'exit' ? '正在关闭…' : '关闭项目' }}</span>
          </button>
        </div>
      </div>
    </aside>

    <div class="workspace">
      <main id="main" tabindex="-1" aria-labelledby="workspace-title">
        <h1 id="workspace-title" class="visually-hidden">{{ currentPage.label }}</h1>
        <div v-if="exited" class="notice success service-notice" role="status">
          <AppIcon name="check" /><span>项目正在退出。再次使用时请运行启动脚本。</span>
        </div>
        <div v-else-if="accessInvalid" class="notice warning service-notice" role="alert">
          <AppIcon name="lock" /><span>请运行启动脚本打开资源台。</span>
        </div>
        <div v-else-if="!loading && !serviceReachable" class="notice warning service-notice" role="alert">
          <AppIcon name="info" /><span>本机服务连接中断。</span><button class="btn" :disabled="!!busy" @click="bootstrap">重新连接</button>
        </div>
        <div v-if="error" class="notice danger" role="alert"><AppIcon name="info" /><span>{{ error }}</span><button class="icon-btn dismiss" aria-label="关闭错误提示" @click="error = ''"><AppIcon name="close" /></button></div>
        <div v-if="notice" class="notice success" role="status"><AppIcon name="check" /><span>{{ notice }}</span><button class="icon-btn dismiss" aria-label="关闭提示" @click="notice = ''"><AppIcon name="close" /></button></div>

        <section v-if="settingsVisited" v-show="page === 'settings'" class="settings-page" aria-label="设置">
          <div class="settings-section-nav section-tabs" role="group" aria-label="设置分组">
            <button type="button" :aria-pressed="settingsTab === 'connection'" @click="selectSettingsTab('connection')">账号与连接</button>
            <button type="button" :aria-pressed="settingsTab === 'storage'" @click="selectSettingsTab('storage')">传输与存储</button>
            <button type="button" :aria-pressed="settingsTab === 'diagnostics'" @click="selectSettingsTab('diagnostics')">本机诊断</button>
          </div>
          <div v-if="loading" class="loading-panel" role="status"><span class="spinner" />正在读取设置…</div>
          <template v-else>
            <div v-show="settingsTab === 'connection'" class="settings-grid">
              <form id="settings-form" autocomplete="off" @submit.prevent="save" @input="proxyTestCurrent = false">
                <fieldset :disabled="!canOperate">
                  <section class="settings-section" aria-labelledby="credentials-heading">
                    <div class="section-heading">
                      <span class="section-icon"><AppIcon name="lock" /></span>
                      <h2 id="credentials-heading">应用凭证</h2>
                    </div>
                    <div class="form-grid credential-fields">
                      <div class="field">
                        <label for="api-id">API ID</label>
                        <input id="api-id" v-model="form.apiId" :disabled="activeSession" class="input mono" inputmode="numeric" pattern="[0-9]+" placeholder="填写 API ID" spellcheck="false" required />
                      </div>
                      <div class="field">
                        <label for="api-hash">API Hash</label>
                        <input id="api-hash" v-model="form.apiHash" :disabled="activeSession" class="input mono" type="password" autocomplete="new-password"
                          :placeholder="savedSettings?.apiHashStored ? '已保存' : '填写 32 位 API Hash'" :required="!savedSettings?.apiHashStored" spellcheck="false" />
                      </div>
                    </div>
                    <p v-if="activeSession" class="section-footnote">断开 Telegram 后可修改凭证。</p>
                    <p v-else-if="!savedSettings?.apiHashStored" class="section-footnote">在 Telegram 的 API development tools 获取凭证。</p>
                  </section>

                  <section class="settings-section" aria-labelledby="proxy-heading">
                    <div class="section-heading">
                      <span class="section-icon"><AppIcon name="rules" /></span>
                      <h2 id="proxy-heading">网络代理</h2>
                    </div>
                    <div class="field">
                      <label for="proxy-type">连接方式</label>
                      <select id="proxy-type" v-model="form.proxyType" class="input">
                        <option value="DIRECT">直连</option>
                        <option value="SYSTEM">使用系统代理</option>
                        <option value="SOCKS5">SOCKS5 代理</option>
                        <option value="HTTP">HTTP 代理</option>
                      </select>
                      <small v-if="form.proxyType === 'SYSTEM'">读取 Windows 手动代理。修改系统代理后在此重新保存。</small>
                    </div>
                    <template v-if="form.proxyType === 'HTTP' || form.proxyType === 'SOCKS5'">
                      <div class="form-grid proxy-address">
                        <div class="field">
                          <label for="proxy-host">代理主机</label>
                          <input id="proxy-host" v-model="form.host" class="input mono" placeholder="127.0.0.1" spellcheck="false" required />
                        </div>
                        <div class="field">
                          <label for="proxy-port">端口</label>
                          <input id="proxy-port" v-model="form.port" class="input mono" inputmode="numeric" pattern="[0-9]+" placeholder="7890" required />
                        </div>
                      </div>
                      <div class="form-grid">
                        <div class="field">
                          <label for="proxy-username">用户名 <span class="optional">可选</span></label>
                          <input id="proxy-username" v-model="form.username" class="input" autocomplete="off" spellcheck="false" />
                        </div>
                        <div class="field">
                          <label for="proxy-password">密码 <span class="optional">可选</span></label>
                          <input id="proxy-password" v-model="form.password" class="input" type="password" autocomplete="new-password"
                            :placeholder="savedSettings?.proxy.passwordStored ? '已保存，留空沿用' : ''" />
                        </div>
                      </div>
                    </template>
                    <div v-if="proxyResult" :class="['proxy-result', { stale: !proxyTestCurrent }]" role="status">
                      <strong>{{ proxyTestCurrent ? '检查结果' : '上次检查 · 配置已更改' }}</strong>
                      <span>{{ proxyResult.message }}</span><small>{{ proxyResult.milliseconds }} ms</small>
                    </div>
                    <div class="settings-actions">
                      <button type="submit" class="btn primary" :disabled="!canOperate">{{ busy === 'save' ? '正在保存…' : activeSession ? '保存并应用代理' : '保存设置' }}</button>
                      <button type="button" class="btn" :disabled="!canOperate || dirty || !savedSettings" @click="testProxy">
                        <AppIcon :name="busy === 'proxy' ? 'clock' : 'link'" />{{ busy === 'proxy' ? '正在检查…' : '检查连接' }}
                      </button>
                      <span v-if="dirty" class="unsaved"><span class="connection-dot" />未保存</span>
                    </div>
                  </section>
                </fieldset>
              </form>

              <section class="settings-section authorization" aria-labelledby="auth-heading">
                <div class="section-heading">
                  <span class="section-icon"><AppIcon name="telegram" /></span>
                  <h2 id="auth-heading">Telegram 账号</h2>
                </div>
                <div class="account-box">
                  <span :class="['account-avatar', { online }]"><AppIcon :name="online ? 'check' : 'telegram'" /></span>
                  <div class="account-identity">
                    <strong>{{ connected ? telegram?.displayName || 'Telegram 账号' : authLabel }}</strong>
                    <small v-if="connected && telegram?.userId">ID {{ telegram.userId }}</small>
                  </div>
                  <span v-if="connected" :class="['status-pill', online ? 'green' : 'neutral']">{{ online ? '已连接' : connectionLabel }}</span>
                </div>
                <div v-if="telegram?.error" class="notice danger telegram-error" role="alert"><AppIcon name="info" /><span>{{ telegram.error }}</span></div>
                <p v-if="authorizationHint" class="auth-hint">{{ authorizationHint }}</p>
                <form v-if="authStep && !exited" class="auth-form" autocomplete="off" @submit.prevent="authenticate">
                  <div class="field">
                    <label for="auth-value">{{ authStep.label }}</label>
                    <div class="input-action">
                      <input id="auth-value" :key="authStep.kind" v-model="authValue" class="input" :type="authStep.type" :autocomplete="authStep.autocomplete"
                        :placeholder="authStep.placeholder" :disabled="!canOperate" spellcheck="false" required />
                      <button type="submit" class="btn primary" :disabled="!canOperate || !authValue">{{ busy === 'auth' ? '正在提交…' : '提交验证' }}<AppIcon name="arrow" /></button>
                    </div>
                    <small v-if="authStep.help">{{ authStep.help }}</small>
                  </div>
                  <div v-if="telegram?.authState === 'WAIT_CODE' && telegram.codeDelivery?.nextType" class="code-delivery-options">
                    <p v-if="resendCountdown > 0" class="section-footnote">{{ resendCountdown }} 秒后可重新请求验证码。</p>
                    <button v-else type="button" class="btn" :disabled="!canOperate || !canResendCode" @click="resendCode">
                      <AppIcon name="refresh" />{{ busy === 'resend' ? '正在重新请求…' : '重新请求验证码' }}
                    </button>
                  </div>
                </form>
                <div v-else-if="telegram?.authState === 'WAIT_REGISTRATION'" class="notice warning"><AppIcon name="info" /><span>请在 Telegram 客户端完成注册后重新连接。</span></div>
                <div v-else-if="telegram?.authState === 'WAIT_OTHER_DEVICE'" class="notice info"><AppIcon name="info" /><span>请在另一台已登录的设备上确认授权。</span></div>
                <div v-else-if="telegram && !authLabels[telegram.authState]" class="notice warning"><AppIcon name="info" /><span>暂不支持此授权状态（{{ telegram.authState }}）。</span></div>
                <div class="settings-actions session-actions">
                  <button v-if="!activeSession" type="button" class="btn primary" :disabled="!canOperate" @click="connect">
                    <AppIcon name="telegram" />{{ busy === 'connect' ? '正在连接…' : '保存并连接 Telegram' }}
                  </button>
                  <template v-else>
                    <button type="button" class="btn" :disabled="!canOperate || telegram?.authState === 'CLOSING'" @click="disconnect">
                      {{ busy === 'disconnect' ? '正在断开…' : '断开连接' }}
                    </button>
                    <button type="button" class="btn text-danger" :disabled="!canOperate || telegram?.authState === 'CLOSING'" @click="openConfirmation('logout')">注销会话</button>
                  </template>
                </div>
              </section>
            </div>

            <div v-show="settingsTab === 'storage'" class="settings-storage">
              <LocalPreferencesSettings :active="page === 'settings' && settingsTab === 'storage'" :available="serviceReachable && !loading && !accessInvalid && !exited" @updated="transferPreferences = $event" @access-error="reportError" />
              <DownloadSettings :active="page === 'settings' && settingsTab === 'storage'" :available="serviceReachable && !loading && !accessInvalid && !exited" @access-error="reportError" />
              <ThumbnailCacheSettings :active="page === 'settings' && settingsTab === 'storage'" :available="serviceReachable && !loading && !accessInvalid && !exited" @access-error="reportError" />
            </div>

            <details v-show="settingsTab === 'diagnostics'" :open="settingsTab === 'diagnostics'" class="settings-section runtime-section">
              <summary>运行环境 <span :class="['status-pill', { green: telegram?.nativeLoaded }]">{{ nativeLabel }}</span></summary>
              <dl class="runtime-list">
                <dt>原生版本</dt><dd>{{ telegram?.nativeVersion || '—' }}</dd>
                <dt>Java</dt><dd>{{ diagnostics?.javaVersion || '—' }}</dd>
                <dt>平台</dt><dd>{{ diagnostics ? diagnostics.os + ' · ' + diagnostics.architecture : '—' }}</dd>
                <dt>SQLite 模式</dt><dd>{{ diagnostics?.database.journalMode || '—' }}</dd>
                <dt>同步策略</dt><dd>{{ diagnostics?.database.synchronous || '—' }}</dd>
                <dt>数据库完整性</dt><dd>{{ diagnostics?.database.integrity || '—' }}</dd>
                <dt>数据库版本</dt><dd>{{ diagnostics?.database.schemaVersion ?? '—' }}</dd>
                <dt>凭证保护</dt><dd>{{ diagnostics?.dpapi || '—' }}</dd>
                <dt>应用数据路径</dt><dd><code>{{ diagnostics?.dataDirectory || '—' }}</code></dd>
              </dl>
              <div class="settings-actions"><button type="button" class="btn" :disabled="!canOperate" @click="refreshDiagnostics"><AppIcon name="refresh" />{{ busy === 'diagnostics' ? '正在检查…' : '刷新诊断' }}</button></div>
            </details>
          </template>
        </section>

        <LibraryWorkspace v-if="libraryVisited" v-show="page === 'library'" :authorized="telegram?.authState === 'READY'" :available="page === 'library' && serviceReachable && !loading && !accessInvalid && !exited" :account-id="telegram?.userId ?? null" :history-post="libraryLocation ?? null" @open-post="recordLibraryPost" @close-post="clearLibraryPost" @settings="navigate('settings')" @access-error="reportError" />
        <section v-if="rulesVisited" v-show="page === 'rules'" class="rules-page" aria-label="自动规则">
          <RuleWorkspace @tasks="openTasks" :active="page === 'rules'" :category="ruleCategory" :refresh-version="ruleRefresh" :authorized="telegram?.authState === 'READY'" :available="serviceReachable && !loading && !accessInvalid && !exited" :account-id="telegram?.userId ?? null" @create="openRule" @access-error="reportError" />
        </section>
        <TransferTasks v-show="page === 'tasks'" :active="page === 'tasks'" v-model:category="taskCategory" :refresh-version="taskRefresh" :authorized="telegram?.authState === 'READY'" :available="serviceReachable && !loading && !accessInvalid && !exited" :account-id="telegram?.userId ?? null" @access-error="reportError" />
      </main>
    </div>
  </div>

  <TransferComposer v-if="newTransferOpen" :initial-direction="transferDirection" :initial-mode="transferMode" :default-download-directory="transferPreferences.defaultDownloadDirectory" :authorized="telegram?.authState === 'READY'" :available="serviceReachable && !loading && !accessInvalid && !exited" :account-id="telegram?.userId ?? null" @close="newTransferOpen = false" @settings="newTransferOpen = false; navigate('settings')" @saved="ruleSaved" @tasks="openTasks" @access-error="reportError" />
  <dialog ref="dialog" class="app-dialog confirmation-dialog" aria-labelledby="confirmation-heading" @cancel="confirmation = null">
    <div class="dialog-heading"><span class="dialog-icon"><AppIcon name="shield" /></span><h2 id="confirmation-heading">注销本机 Telegram 会话？</h2></div>
    <p>下次连接需要重新验证此设备。</p>
    <div class="dialog-actions"><button class="btn" autofocus @click="closeConfirmation">取消</button><button class="btn danger-button" @click="confirmAction">确认注销</button></div>
  </dialog>
</template>
