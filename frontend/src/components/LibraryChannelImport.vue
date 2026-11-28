<script setup lang="ts">
import { computed, onBeforeUnmount, ref, shallowReactive, watch } from 'vue'
import { api, ApiError } from '../api'
import type { ImportChannels, ImportPreview, ImportPreviewItem, ImportedPost } from '../channelImport'
import AppIcon from './AppIcon.vue'

const props = defineProps<{ authorized: boolean; available: boolean; accountId: string | null }>()
const emit = defineEmits<{ settings: []; accessError: [cause: ApiError] }>()
type Operation = 'channels' | 'scan' | 'import'

const channels = ref<ImportChannels | null>(null)
const selectedChannelId = ref('')
const candidates = shallowReactive(new Map<string, ImportPreviewItem>())
const selected = shallowReactive(new Set<string>())
const busy = ref<Operation | ''>('')
const error = ref('')
const warnings = shallowReactive(new Set<string>())
const scanningStarted = ref(false)
const scanComplete = ref(false)
const stopRequested = ref(false)
const importNeedsRefresh = ref(false)
const progress = ref<{ completed: number; total: number } | null>(null)
const canAccess = computed(() => props.authorized && props.available && !!props.accountId)
const controlsEnabled = computed(() => canAccess.value && !busy.value)
const refreshing = ref(false)
const refreshCandidates = new Map<string, ImportPreviewItem>()
const refreshWarnings = new Set<string>()
const canSelect = computed(() => canAccess.value && busy.value !== 'import' && !importNeedsRefresh.value)
const selectedChannel = computed(() => channels.value?.items.find(channel => channel.id === selectedChannelId.value))
const allSelected = computed(() => candidates.size > 0 && selected.size === candidates.size)
const canImport = computed(() => controlsEnabled.value && canSelect.value && !refreshing.value && selected.size > 0)

let generation = 0
let disposed = false
let cursor: string | null = null
const seenCursors = new Set<string>()

function clearScan() {
  refreshing.value = false
  refreshCandidates.clear()
  refreshWarnings.clear()
  candidates.clear()
  selected.clear()
  warnings.clear()
  seenCursors.clear()
  cursor = null
  scanningStarted.value = false
  scanComplete.value = false
  stopRequested.value = false
  importNeedsRefresh.value = false
  progress.value = null
  error.value = ''
}

async function execute(operation: Operation, action: (isCurrent: () => boolean, accountId: string) => Promise<void>) {
  const accountId = props.accountId
  if (!controlsEnabled.value || !accountId) return
  const request = ++generation
  const isCurrent = () => !disposed && request === generation && canAccess.value && props.accountId === accountId
  busy.value = operation
  error.value = ''
  try {
    await action(isCurrent, accountId)
  } catch (cause) {
    if (!isCurrent()) return
    const message = cause instanceof Error ? cause.message : '请求未完成。'
    if (operation === 'import') {
      importNeedsRefresh.value = true
      error.value = '导入已暂停，请刷新整个频道核对剩余主帖。' + message
    } else {
      error.value = message
    }
    if (cause instanceof ApiError && [401, 403].includes(cause.status)) emit('accessError', cause)
  } finally {
    if (request === generation) busy.value = ''
  }
}

function loadChannels() {
  return execute('channels', async isCurrent => {
    const result = await api<ImportChannels>('/library/import/channels', { timeout: 60000 })
    if (!isCurrent()) return
    if (result?.scope !== 'MANAGED_CHANNELS' || !Array.isArray(result.items)
      || result.items.some(channel => !channel || typeof channel.id !== 'string' || !channel.id || typeof channel.title !== 'string')) {
      throw new Error('频道列表格式无效，请刷新后重试。')
    }
    channels.value = result
    if (selectedChannelId.value && !selectedChannel.value) {
      selectedChannelId.value = ''
      clearScan()
    }
  })
}

function selectChannel(id: string) {
  if (!controlsEnabled.value || selectedChannelId.value === id || !channels.value?.items.some(channel => channel.id === id)) return
  selectedChannelId.value = id
  clearScan()
}

function isAlbum(albumId: string | null) {
  return albumId !== null && albumId !== '0'
}

function itemKey(item: ImportPreviewItem) {
  return isAlbum(item.albumId) ? 'album:' + item.albumId : 'message:' + item.messageId
}

function validPage(result: ImportPreview, channelId: string): boolean {
  return result?.scope === 'CHANNEL_PAGE' && result.limit === 10 && result.channel?.id === channelId
    && Array.isArray(result.items) && result.items.length <= result.limit
    && result.items.every(item => item && typeof item.messageId === 'string' && /^[1-9]\d*$/.test(item.messageId)
      && typeof item.title === 'string'
      && (item.albumId === null || typeof item.albumId === 'string' && /^(?:0|-?[1-9]\d*)$/.test(item.albumId)))
    && Array.isArray(result.warnings) && result.warnings.every(warning => typeof warning === 'string')
    && typeof result.exhausted === 'boolean' && typeof result.hasMore === 'boolean'
    && (result.hasMore
      ? !result.exhausted && typeof result.nextCursor === 'string' && !!result.nextCursor && !seenCursors.has(result.nextCursor)
      : result.nextCursor === null)
}

function yieldToPage() {
  return new Promise<void>(resolve => window.setTimeout(resolve, 0))
}

function scanChannel(restart: boolean) {
  const channel = selectedChannel.value
  if (!controlsEnabled.value || !channel || !restart && (scanComplete.value || importNeedsRefresh.value && !refreshing.value)) return
  if (restart) {
    refreshing.value = candidates.size > 0 || importNeedsRefresh.value
    refreshCandidates.clear()
    refreshWarnings.clear()
    seenCursors.clear()
    cursor = null
    scanComplete.value = false
  }
  scanningStarted.value = true
  stopRequested.value = false
  const results = refreshing.value ? refreshCandidates : candidates
  const scanWarnings = refreshing.value ? refreshWarnings : warnings
  return execute('scan', async isCurrent => {
    while (isCurrent() && !stopRequested.value) {
      const result = await api<ImportPreview>('/library/import/history', {
        method: 'POST', body: { channelId: channel.id, cursor }, timeout: 60000,
      })
      if (!isCurrent()) return
      if (!validPage(result, channel.id)) throw new Error('频道读取进度无法确认，请继续读取或刷新频道。')

      for (const item of result.items) {
        const id = itemKey(item)
        if (!results.has(id)) results.set(id, item)
      }
      for (const warning of result.warnings) scanWarnings.add(warning)
      if (result.exhausted) {
        if (refreshing.value) {
          candidates.clear()
          for (const [id, item] of results) candidates.set(id, item)
          for (const id of selected) if (!candidates.has(id)) selected.delete(id)
          warnings.clear()
          for (const warning of scanWarnings) warnings.add(warning)
          refreshCandidates.clear()
          refreshWarnings.clear()
          refreshing.value = false
        }
        importNeedsRefresh.value = false
        progress.value = null
        scanComplete.value = true
        return
      }
      if (!result.nextCursor) throw new Error('频道历史暂未读完，请继续读取。')
      cursor = result.nextCursor
      seenCursors.add(cursor)
      if (!stopRequested.value) await yieldToPage()
    }
  })
}

function togglePost(id: string) {
  if (!canSelect.value || !candidates.has(id)) return
  if (selected.has(id)) selected.delete(id)
  else selected.add(id)
}

function toggleAll() {
  if (!canSelect.value) return
  if (allSelected.value) selected.clear()
  else for (const id of candidates.keys()) selected.add(id)
}

function importSelected() {
  const channel = selectedChannel.value
  if (!canImport.value || !channel) return
  const items = [...candidates].filter(([id]) => selected.has(id))
  progress.value = { completed: 0, total: items.length }
  stopRequested.value = false
  return execute('import', async (isCurrent, accountId) => {
    for (const [id, item] of items) {
      if (!isCurrent() || stopRequested.value) return
      const result = await api<ImportedPost>('/library/import/posts', {
        method: 'POST', body: { channelId: channel.id, messageId: item.messageId }, timeout: 90000,
      })
      if (!isCurrent()) return
      const saved = result?.post
      if (!saved || saved.accountId !== accountId || saved.channelId !== channel.id || typeof result.created !== 'boolean'
        || typeof saved.key !== 'string' || !saved.key.trim()) throw new Error('导入回执无法确认。')
      const matchesItem = isAlbum(item.albumId)
        ? saved.albumId === item.albumId && Array.isArray(saved.mainMessages)
          && saved.mainMessages.some(message => message?.chatId === channel.id && message.messageId === item.messageId)
        : saved.mainMessageId === item.messageId && (saved.albumId === '0' || saved.albumId === null)
      if (!matchesItem) throw new Error('导入回执无法确认。')

      candidates.delete(id)
      selected.delete(id)
      progress.value!.completed++
      for (const warning of saved.warnings ?? []) warnings.add(warning)
      if (!stopRequested.value && progress.value!.completed < items.length) await yieldToPage()
    }
  })
}

function stop() {
  if (busy.value === 'scan' || busy.value === 'import') stopRequested.value = true
}

watch([() => props.authorized, () => props.available, () => props.accountId], (values, previous) => {
  generation++
  const interruptedImport = busy.value === 'import'
  busy.value = ''
  if (!props.authorized || !props.accountId || values[2] !== previous?.[2]) {
    channels.value = null
    selectedChannelId.value = ''
    clearScan()
  } else if (interruptedImport) {
    importNeedsRefresh.value = true
    error.value = '导入已暂停，请刷新整个频道核对剩余主帖。'
  }
  if (canAccess.value && !channels.value) void loadChannels()
}, { immediate: true })
onBeforeUnmount(() => { disposed = true; generation++ })
</script>

<template>
  <section class="channel-import" aria-labelledby="channel-import-heading">
    <header class="import-heading">
      <h2 id="channel-import-heading">导入频道</h2>
      <button class="btn" type="button" :disabled="!controlsEnabled" @click="loadChannels"><AppIcon name="refresh" />刷新频道列表</button>
    </header>
    <div v-if="!authorized || !accountId" class="notice warning" role="status">
      <span>完成 Telegram 授权后可导入自己管理的频道。</span>
      <button class="btn" type="button" @click="emit('settings')">前往设置</button>
    </div>
    <div v-else-if="!available" class="notice warning" role="status">本机服务暂不可用。</div>
    <p v-if="error" class="notice danger" role="alert">{{ error }}</p>
    <div v-if="canAccess" class="import-layout">
      <aside class="import-channel-panel" aria-label="选择频道">
        <h3>选择频道</h3>
        <p v-if="busy === 'channels'" class="import-empty" role="status">正在读取频道列表…</p>
        <p v-else-if="!channels?.items.length" class="import-empty">暂无可选频道</p>
        <details v-if="channels?.partial || channels?.warnings.length" class="import-warnings">
          <summary>{{ channels.partial ? '频道列表可能不完整' : '频道列表提示' }}</summary>
          <ul v-if="channels.warnings.length"><li v-for="warning in channels.warnings" :key="warning">{{ warning }}</li></ul>
        </details>
        <div v-if="channels?.items.length" class="import-channels">
          <button v-for="channel in channels.items" :key="channel.id" class="import-channel" type="button"
            :class="{ selected: selectedChannelId === channel.id }" :disabled="!controlsEnabled"
            :aria-pressed="selectedChannelId === channel.id" @click="selectChannel(channel.id)">
            <span class="channel-initial" aria-hidden="true">{{ (channel.title || '频').slice(0, 1) }}</span>
            <span>{{ channel.title || '未命名频道' }}</span>
          </button>
        </div>
      </aside>
      <section v-if="selectedChannel" class="import-results" aria-label="待导入主帖">
        <header class="import-results-heading">
          <div>
            <h3>{{ selectedChannel.title || '未命名频道' }}</h3>
            <p v-if="scanningStarted" class="import-status" role="status">
              {{ busy === 'scan' ? (refreshing ? '正在刷新' : '正在读取') : scanComplete ? '读取完成' : refreshing ? '刷新未完成' : '尚未读完' }} · {{ candidates.size }} 条待导入
            </p>
          </div>
          <div class="import-actions">
            <template v-if="busy === 'scan'">
              <button class="btn" type="button" :disabled="stopRequested" @click="stop">{{ stopRequested ? '正在停止…' : '停止读取' }}</button>
            </template>
            <template v-else>
              <button class="btn" type="button" v-if="scanningStarted && !scanComplete && (!importNeedsRefresh || refreshing)" :disabled="!controlsEnabled" @click="scanChannel(false)">继续读取</button>
              <button class="btn" :class="{ primary: !scanningStarted || importNeedsRefresh }" type="button" :disabled="!controlsEnabled" @click="scanChannel(true)"><AppIcon name="refresh" />刷新整个频道</button>
            </template>
          </div>
        </header>
        <details v-if="warnings.size" class="import-warnings">
          <summary>主帖读取提示</summary>
          <ul><li v-for="warning in warnings" :key="warning">{{ warning }}</li></ul>
        </details>
        <p v-if="!scanningStarted" class="import-empty">刷新后选择要导入的主帖。</p>
        <p v-else-if="scanComplete && !candidates.size" class="import-empty">没有待导入的主帖</p>
        <div v-if="candidates.size || progress" class="import-selection" role="group" aria-label="批量导入">
          <div>
            <span v-if="candidates.size">已选 {{ selected.size }} 条</span>
            <span v-if="progress" class="import-status" role="status">
              {{ busy === 'import' ? '正在导入' : '本次已导入' }} {{ progress.completed }} / {{ progress.total }} 条
            </span>
          </div>
          <div v-if="candidates.size" class="import-actions">
            <button class="btn" type="button" :disabled="!canSelect" @click="toggleAll">{{ allSelected ? '取消全选' : scanComplete ? '全选' : '全选已读取' }}</button>
            <button v-if="busy === 'import'" class="btn" type="button" :disabled="stopRequested" @click="stop">{{ stopRequested ? '正在停止…' : '停止导入' }}</button>
            <button v-else class="btn primary" type="button" :disabled="!canImport" @click="importSelected">导入选中主帖</button>
          </div>
        </div>
        <ol v-if="candidates.size" class="import-preview-list">
          <li v-for="[id, item] in candidates" :key="id" v-memo="[item, selected.has(id), canSelect]">
            <label class="import-row" :class="{ selected: selected.has(id) }">
              <input type="checkbox" :checked="selected.has(id)" :disabled="!canSelect" @change="togglePost(id)" />
              <span class="import-post-title">{{ item.title || '无文字主帖' }}</span>
              <small v-if="isAlbum(item.albumId)" class="import-album">相册</small>
            </label>
          </li>
        </ol>
      </section>
      <p v-else class="import-results import-empty">选择要刷新的频道</p>
    </div>
  </section>
</template>

<style scoped>
.import-heading, .import-results-heading, .import-selection, .import-actions {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
}
.import-heading, .import-results-heading, .import-selection { justify-content: space-between; gap: 12px; }
.import-heading { margin-bottom: 16px; }
.import-heading h2 { margin: 0; font-size: 19px; }
.import-layout {
  display: grid;
  grid-template-columns: minmax(160px, 220px) minmax(0, 1fr);
  align-items: start;
  gap: 16px;
}
.import-channel-panel, .import-results {
  min-width: 0;
  border: 1px solid var(--line);
  border-radius: var(--radius);
  background: var(--surface);
}
.import-channel-panel { padding: 14px; }
.import-channel-panel h3, .import-results-heading h3 { margin: 0; font-size: 15px; overflow-wrap: anywhere; }
.import-channels { display: grid; gap: 6px; margin-top: 12px; }
.import-channel, .import-row {
  display: flex;
  align-items: center;
  min-height: 44px;
  gap: 10px;
  text-align: left;
}
.import-channel {
  width: 100%;
  padding: 7px 9px;
  border: 1px solid transparent;
  border-radius: var(--control-radius);
  background: var(--surface);
  color: var(--ink);
  overflow-wrap: anywhere;
}
.channel-initial {
  display: grid;
  flex: 0 0 28px;
  height: 28px;
  place-items: center;
  border-radius: var(--control-radius);
  background: var(--surface-subtle);
  font-size: var(--text-xs);
}
.import-channel:hover:enabled, .import-row:hover { background: var(--surface-subtle); }
.import-channel.selected, .import-row.selected { background: var(--accent-wash); }
.import-channel.selected { border-color: var(--accent); color: var(--accent); }
.import-results-heading { padding: 16px; border-bottom: 1px solid var(--line); }
.import-status { display: block; margin-top: 3px; color: var(--muted); font-size: var(--text-sm); }
.import-empty { margin: 0; padding: 20px 12px; text-align: center; color: var(--muted); }
.import-channel-panel .import-empty { padding: 12px 0 0; text-align: left; }
.import-warnings { margin: 10px 16px; color: var(--muted); font-size: var(--text-sm); }
.import-channel-panel .import-warnings { margin-inline: 0; }
.import-warnings ul { padding-inline-start: 18px; }
.import-preview-list { padding: 0; margin: 0; list-style: none; }
.import-preview-list > li {
  border-bottom: 1px solid var(--line);
  content-visibility: auto;
  contain-intrinsic-size: auto 51px;
}
.import-row { padding: 10px 16px; cursor: pointer; }
.import-row:focus-within { outline: 2px solid var(--accent); outline-offset: -2px; }
.import-row input { margin: 0; width: 17px; height: 17px; flex: 0 0 17px; scroll-margin-block-start: 80px; }
.import-post-title { min-width: 0; flex: 1; overflow-wrap: anywhere; }
.import-album { color: var(--muted); }
.import-selection {
  position: sticky;
  top: 0;
  z-index: 1;
  padding: 12px 16px;
  border-bottom: 1px solid var(--line);
  background: var(--surface);
}
@media (max-width: 720px) {
  .import-layout { grid-template-columns: minmax(0, 1fr); gap: 12px; }
  .import-channels { display: flex; flex-wrap: wrap; }
  .import-channel { width: auto; max-width: 100%; }
}
</style>
