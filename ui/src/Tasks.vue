<script setup lang="ts">
import { computed, onUnmounted, ref, shallowRef, watch } from 'vue'
import {
  useWorkspaceApi,
  liveScan,
  drafts,
  back,
  confirmAction,
  message,
  navigate,
  refresh,
  route,
  toast,
  useBusy,
  usePoll,
} from './session'
import { bytes, type DirectoryCheck, dupNames, postLink, stamp, stateColor, taskProgress, taskStates } from './logic'
import type { Post, Task, TaskDetail, Subscription, Scan } from './models'
import Modal from './Modal.vue'
import Icon from './Icon.vue'
import Pager from './Pager.vue'

const api = useWorkspaceApi()
const states = {
  all: '全部',
  active: '进行中',
  waiting: '等待中',
  attention: '待我处理',
  paused: '已暂停',
  completed: '已完成',
}
type Filter = keyof typeof states
interface TaskPage {
  items: Task[]
  validator?: string | null
  total: number
  counts: Record<Filter, number>
  canRestore: boolean
}
const result = shallowRef<TaskPage>()
const detail = shallowRef<TaskDetail>()
const originalPost = shallowRef<Post>()
const priorTasks = ref<{id: string; offset: number}[]>([])
type SourceIssue = Pick<Subscription, 'id' | 'name' | 'source' | 'channelTitle' | 'state' | 'issue' | 'sourceIssue'>
const sources = shallowRef<SourceIssue[]>([])
const scans = shallowRef<Scan[]>([])
const repair = shallowRef<Task>()
const entry = ref('')
const editingDir = ref(false)
const newDir = ref('')
const restartPartial = ref(false)
const locationNote = ref('')
const locationError = ref('')
const locationInput = ref<HTMLInputElement>()
const resultsPending = ref(false)
const listArea = ref<HTMLElement>()
const state = ref<Filter>('all'),
  query = ref(''),
  offset = ref(0),
  limit = 25
const filesOffset = ref(0)
const { run, busy, error } = useBusy()
watch([busy, locationError], ([working, warning]) => {
  if (!working && warning) locationInput.value?.focus()
}, { flush: 'post' })
const scope = computed(() => route.value.ruleId)
const ready = ref(false)
let version = 0,
  controlsVersion = 0,
  delay: ReturnType<typeof setTimeout>
let lastScope: string | undefined
const sourceRows = computed(() =>
  sources.value.filter(
    (x) =>
      (!scope.value || x.id === scope.value) &&
      [x.name, x.source, x.channelTitle].join(' ').toLowerCase().includes(query.value.trim().toLowerCase()),
  ),
)
function close() {
  originalPost.value = undefined
  priorTasks.value = []
  editingDir.value = false
  detail.value = undefined
  repair.value = undefined
  entry.value = ''
  error.value = ''
}
function editDirectory(t: TaskDetail) {
  newDir.value = t.dir
  restartPartial.value = false
  locationNote.value = ''
  locationError.value = ''
  error.value = ''
  editingDir.value = true
}
function saveDirectory() {
  const t = detail.value
  if (!t) return
  const dir = newDir.value.trim()
  void run(async () => {
    locationError.value = ''
    locationNote.value = ''
    if (!dir || dir === t.dir) {
      locationError.value = '请输入与原目录不同的完整路径。'
      return
    }
    try {
      const d = await api<DirectoryCheck>('checkDir', { dir })
      const reset = t.partialBytes > 0 && restartPartial.value
      if (!reset && t.partialBytes > d.freeBytes) {
        throw new Error('新目录空间不足，保留断点至少需要 ' + bytes(t.partialBytes) + '。')
      }
      locationNote.value = '可用空间 ' + bytes(d.freeBytes)
      if (!(await confirmAction('更换本批的保存目录？',
        '未完成的文件将保存到 ' + dir + '。已保存的文件留在原处。' +
        (t.partialBytes ? reset ? '此批将从头下载未完成的文件。' : '将校验并复制 ' + bytes(t.partialBytes) + ' 的断点。' : '') +
        '修改后仍保持暂停。', '更换目录'))) return
      locationNote.value = t.partialBytes && !reset ? '正在复制并校验断点…' : '正在修改保存目录…'
      await api('taskAction', { id: t.id, revision: t.revision, op: 'relocate', dir, restartPartial: reset })
      editingDir.value = false
      toast('保存目录已更换，确认后可继续下载。')
    } catch (err) {
      locationNote.value = ''
      locationError.value = message(err)
      return
    }
    await Promise.all([load(), inspect(t.id, filesOffset.value)])
  })
}
function scanProgress(s: Scan) {
  const p = s.progress
  if (!p) return '已记录读取位置'
  return '已读 ' + p.posts + ' 帖 · 已选 ' + p.selected + ' 帖' +
    (p.files != null ? ' · 已选 ' + p.files + ' 个文件' : '')
}
function reopenScan(s: Scan) {
  void run(async () => {
    const { items } = await api<{ items: Scan[] }>('scans', { id: s.id })
    const scan = items.find((row) => row.id === s.id)
    if (route.value.page !== 'task') return
    if (!scan?.snapshot || scan.kind !== 'download') throw new Error('下载草稿已变化，请刷新后再试。')
    await navigate({ page: 'editor', once: true, scan })
  })
}
function op(t: Task) {
  if (t.ruleHeld) return 'rule'
  if (t.state === 'paused' || t.state === 'attention') {
    if (t.bot && t.needsEntry) return t.hasEntry ? 'recover' : 'repair'
    return t.state === 'paused' ? 'resume' : 'retry'
  }
  if (['running', 'queued', 'retry'].includes(t.state)) return 'pause'
  if (t.state === 'space') return 'checkSpace'
  return ''
}
const labels = {
  pause: '暂停',
  resume: '继续',
  retry: '重试',
  checkSpace: '检查空间',
  repair: '补充入口',
  recover: '重新请求',
  rule: '查看订阅',
}
type Op = keyof typeof labels | 'manual' | 'remove' | 'recover' | ''
const label = (t: Task) => {
  const x = op(t)
  return x ? labels[x] : ''
}
const fileState = (s: string) =>
  (taskStates as Record<string, string>)[s] ?? (s === 'skipped' ? '已跳过' : '等待确认')
function progress(t: Task) {
  return t.totalBytes > 0 ? Math.min(100, Math.round((t.bytes / t.totalBytes) * 100)) : 0
}
async function load(poll = false) {
  const seq = ++version
  const page = await api<TaskPage | { unchanged: true }>('tasks', {
    ruleId: scope.value,
    q: query.value.trim(),
    state: state.value,
    limit,
    offset: offset.value,
    ifUnchanged: poll && !resultsPending.value ? result.value?.validator : undefined,
  })
  if (seq !== version || route.value.page !== 'task' || 'unchanged' in page) return
  if (poll && result.value && listArea.value?.matches(':focus-within, :hover') &&
      page.items.map((t) => t.id).join() !== result.value.items.map((t) => t.id).join()) {
    // Keep the row under the user's cursor stable while updating its live fields.
    const byId = new Map(page.items.map((t) => [t.id, t]))
    result.value = { ...result.value, items: result.value.items.map((t) => byId.get(t.id) ?? t) }
    resultsPending.value = true
    return
  }
  resultsPending.value = false
  if (page.total <= offset.value && offset.value > 0) {
    offset.value = Math.max(0, Math.floor((page.total - 1) / limit) * limit)
    return load()
  }
  result.value = page
  ready.value = true
}
async function controls() {
  const seq = ++controlsVersion
  const [rules, list] = await Promise.all([
    api<{ items: SourceIssue[] }>('rules', { issuesOnly: true }),
    api<{ items: Scan[] }>('scans', { summary: true, kind: 'download' }),
  ])
  if (seq !== controlsVersion || route.value.page !== 'task') return
  sources.value = rules.items.filter((x) => x.state === 'attention' && x.sourceIssue !== false)
  scans.value = list.items.filter(s => s.kind === 'download')
}
async function inspect(id: string, start = 0) {
  const page = await api<TaskDetail>('task', { id, offset: start, limit })
  if (route.value.page !== 'task') return
  filesOffset.value = start
  detail.value = page
}
type TaskFile = TaskDetail['files'][number]
function viewSource(id: string, file: TaskFile) {
  void run(async () => {
    const post = await api<Post>('taskAction', { op: 'source', id, fileId: file.id })
    if (detail.value?.id === id) originalPost.value = post
  })
}
function redownload(id: string, file: TaskFile) {
  void run(async () => {
    if (!(await confirmAction('仅补下载这一个文件？',
      '将核对原消息并单独保存到 ' + file.path + '。不重下其他文件，同名时另存。', '确认补下载'))) return
    const result = await api<{id: string; existing: boolean}>('taskAction', {
      op: 'redownload', id, fileId: file.id,
    })
    toast(result.existing ? '已有补下载任务。' : '已创建单文件补下载任务。')
    if (detail.value?.id === id) await inspect(id, filesOffset.value)
  })
}
function followReplacement(id: string) {
  void run(async () => {
    const from = { id: detail.value!.id, offset: filesOffset.value }
    await inspect(id)
    if (detail.value?.id === id) priorTasks.value.push(from)
  })
}
function previousTask() {
  void run(async () => {
    const t = priorTasks.value.at(-1)
    if (!t) return
    await inspect(t.id, t.offset)
    if (detail.value?.id === t.id) priorTasks.value.pop()
  })
}
watch(
  route,
  (next) => {
    if (next.page !== 'task') {
      close()
      return
    }
    if (next.ruleId !== lastScope) {
      lastScope = next.ruleId
      query.value = ''
      state.value = 'all'
      offset.value = 0
      result.value = undefined
    }
    if (next.id)
      void run(async () => {
        await Promise.all([load(), controls(), inspect(next.id!)])
      })
  },
  { immediate: true },
)
function reload() {
  void run(async () => {
    if (detail.value) {
      await inspect(detail.value.id, filesOffset.value)
      return
    }
    if (!repair.value) await Promise.all([load(), controls()])
  })
}
usePoll(
  'task',
  async () => {
    if (!busy.value && !repair.value && !editingDir.value && !originalPost.value) {
      try {
        if (detail.value) {
          const id = detail.value.id,
            start = filesOffset.value
          const r = await api<TaskDetail>('task', { id, offset: start, limit })
          if (detail.value?.id === id && filesOffset.value === start && !busy.value) detail.value = r
        } else await Promise.all([load(true), controls()])
      } catch (err) {
        error.value = message(err)
      }
    }
  },
  3200,
)
async function change(filter: Filter, start = 0) {
  state.value = filter
  offset.value = start
  error.value = ''
  try {
    await load()
  } catch (err) {
    error.value = message(err)
  }
}
watch(query, () => {
  clearTimeout(delay)
  delay = setTimeout(() => void change(state.value), 240)
})
onUnmounted(() => clearTimeout(delay))
function action(t: Task, choice: Op = op(t)) {
  if (choice === 'rule' && t.ruleId) {
    close()
    navigate({ page: 'sub', id: t.ruleId })
    return
  }
  if (choice === 'repair') {
    close()
    repair.value = t
    return
  }
  if (!choice) return
  void run(async () => {
    const confirm =
      choice === 'remove'
        ? ['移除这个任务？', '将移除任务及未完成部分，已保存文件与去重记录保留。', '移除任务']
        : choice === 'manual'
          ? ['转为手动处理？', '当前批次将脱离订阅控制并保留断点。订阅仍可发现新内容。', '确认转为手动']
          : choice === 'recover'
            ? [
                '向原机器人重新请求？',
                '会向原机器人发送已保存的资源入口，仅核对并继续未完成文件。',
                '重新请求并继续',
              ]
            : null
    if (confirm && !(await confirmAction(confirm[0]!, confirm[1]!, confirm[2]!))) return
    await api('taskAction', { id: t.id, op: choice })
    if (choice === 'pause' && detail.value?.id === t.id) await inspect(t.id, filesOffset.value)
    else close()
    await Promise.all([load(), refresh()])
    toast(
      choice === 'remove'
        ? '任务已移除'
        : choice === 'pause'
          ? '已请求暂停，正在保留进度'
          : '已提交，请查看最新状态',
    )
  })
}
function fix() {
  const t = repair.value
  if (!t) return
  void run(async () => {
    await api('taskAction', { op: 'repair', id: t.id, entry: entry.value.trim() })
    entry.value = ''
    repair.value = undefined
    await load()
    await inspect(t.id)
  })
}
function bulk(restore: boolean) {
  void run(async () => {
    const r = restore
      ? null
      : await api<{ token: string; tasks: number; rules: number; scans: number }>('pauseScope')
    if (r && r.tasks + r.rules + r.scans === 0) {
      toast('当前没有可暂停的工作')
      return
    }
    const text = r
      ? '影响 ' +
        r.tasks +
        ' 个下载批次、' +
        r.rules +
        ' 条订阅、' +
        r.scans +
        ' 个下载选帖进度。保留已保存文件与断点。'
      : '只恢复上次批量暂停且之后没有手动更改的工作。'
    if (
      !(await confirmAction(r ? '暂停全部下载和订阅？' : '恢复上次暂停？', text, r ? '确认暂停' : '确认恢复'))
    )
      return
    const changes = await api<{ applied: number; unchanged: number; stopping?: number }>(
      r ? 'pauseAll' : 'restoreAll',
      r ? { token: r.token } : {},
    )
    const stopping = changes.stopping ?? 0
    toast((restore ? '已恢复 ' : '已暂停 ') + (changes.applied - stopping) + ' 项' +
      (stopping ? '，正在保存断点 ' + stopping + ' 项' : '') +
      (changes.unchanged ? '，未变更 ' + changes.unchanged + ' 项' : ''))
    await Promise.all([load(), controls(), refresh()])
  })
}
function forgetScan(scan: Scan) {
  void run(async () => {
    if (!(await confirmAction('丢弃这份下载草稿？', '仅清除本次选帖进度，已创建的下载和已保存的文件都会保留。', '丢弃草稿')))
      return
    await api('forgetScan', { id: scan.id })
    if (liveScan.value?.id === scan.id && liveScan.value.draft === drafts.download.value)
      drafts.download.value = undefined
    await controls()
  })
}
</script>
<template>
  <section class="downloads">
    <button v-if="scope" class="ghost back" @click="back('sub')"><Icon name="back" />返回订阅</button>
    <header>
      <div>
        <h1>{{ scope ? (route.ruleName || '订阅') + ' · 下载记录' : '下载任务' }}</h1>
      </div>
      <div class="actions">
        <button class="ghost" :disabled="busy" @click="reload"><Icon name="refresh" />刷新</button>
        <template v-if="!scope">
          <button v-if="result?.canRestore" :disabled="busy" @click="bulk(true)">恢复上次暂停</button>
          <button v-else :disabled="busy" @click="bulk(false)"><Icon name="pause" />暂停全部</button>
        </template>
      </div>
    </header>
    <div v-if="!scope && scans.length" class="box drafts banner">
      <h3 class="row"><Icon name="edit" />下载草稿</h3>
      <div v-for="s in scans" :key="s.id" class="spread draft">
        <div class="grow break">
          <strong>{{ s.title }}</strong>
          <span class="sub"> · {{ liveScan?.id === s.id && liveScan.reading ? '正在读取频道' : '尚未提交下载' }}</span>
          <small class="block">{{ scanProgress(s) }} · {{ stamp(s.updated) }}</small>
        </div>
        <div class="actions">
          <button :disabled="busy" @click="reopenScan(s)">
            回到选帖</button>
          <button v-if="liveScan?.id === s.id && liveScan.reading" @click="liveScan.stop()">停止读取</button>
          <button v-else :disabled="busy" class="ghost" @click="forgetScan(s)">丢弃草稿</button>
        </div>
      </div>
    </div>
    <div class="toolbar task-tools">
      <div class="tabs" role="group" aria-label="按下载状态筛选">
        <button
          v-for="(name, key) in states"
          :key="key"
          :class="{ on: state === key }"
          :aria-pressed="state === key"
          @click="change(key)"
        >
          {{ name }}
          <span class="count">{{
            result ? result.counts[key] + (key === 'attention' || key === 'all' ? sourceRows.length : 0) : '–'
          }}</span>
        </button>
      </div>
      <label class="search"
        ><Icon name="search" /><input
          type="search"
          placeholder="搜索任务或来源"
          aria-label="搜索任务或来源"
          v-model="query"
      /></label>
    </div>
    <p class="alert banner" role="alert" v-if="error && !detail && !repair">{{ error }}</p>
    <template v-if="state === 'all' || state === 'attention'">
      <div class="alert banner" v-for="s in sourceRows" :key="s.id">
        <div class="grow break">
          <strong class="block">订阅需要处理 · {{ s.name }}</strong>
          {{ s.issue }}
        </div>
        <button @click="navigate({ page: 'sub', id: s.id })">查看原因</button>
      </div>
    </template>
    <div class="info banner" v-if="resultsPending" role="status">
      <span class="grow">任务列表有变化</span><button @click="reload">更新列表</button>
    </div>
    <div class="empty box task-empty" v-if="!result?.items.length && !((state === 'all' || state === 'attention') && sourceRows.length)">
      <span class="empty-icon"><Icon :name="query || state !== 'all' ? 'search' : 'task'" /></span>
      <div role="status">
        <h3 v-if="error">暂时无法读取任务</h3>
        <h3 v-else-if="!ready">正在读取任务…</h3>
        <h3 v-else-if="state === 'all' && !query">还没有下载批次</h3>
        <h3 v-else>没有符合条件的下载</h3>
      </div>
      <button v-if="error" :disabled="busy" @click="reload"><Icon name="refresh" />重新读取</button>
      <button
        v-else-if="ready && (query || state !== 'all')"
        @click="
          query = '';
          change('all')
        "
      >
        清除筛选
      </button>
      <button class="primary" v-else-if="ready && !scope" @click="navigate({ page: 'editor', once: true })">
        <Icon name="plus" />新建下载
      </button>
    </div>
    <div class="box task-list" v-else-if="result?.items.length" ref="listArea" role="list" aria-label="下载批次">
      <div class="tablehead" aria-hidden="true">
        <span>任务 / 来源</span><span>状态</span><span>保存进度</span><span class="end">操作</span>
      </div>
      <div class="item" v-for="t in result.items" :key="t.id" role="listitem">
        <div class="row source">
          <span class="source-icon" :class="stateColor(t.state)">
            <Icon :name="t.bot ? 'bot' : t.ruleId ? 'sub' : 'download'" />
          </span>
          <div class="grow">
            <strong class="break">{{ t.title }}</strong
            ><small v-if="t.title === t.source && !t.manual">{{ t.ruleId ? '订阅下载' : t.bot ? '机器人下载' : '单次下载' }}</small>
            <small v-else class="break"
              >{{
                t.manual
                  ? '已转手动 · '
                  : t.ruleId
                    ? '订阅 · '
                    : t.bot && t.source !== '机器人'
                      ? '机器人 · '
                      : ''
              }}{{ t.source }}</small
            >
          </div>
        </div>
        <div class="task-state">
          <span class="status" :class="stateColor(t.state)">{{ taskStates[t.state] }}</span>
          <small v-if="t.ruleHeld">订阅已暂停</small
          ><small v-else-if="t.issue" class="break">{{ t.issue }}</small>
          <small v-if="t.state === 'retry' && t.nextAt">预计 {{ stamp(t.nextAt) }} 重试</small>
          <small v-else-if="t.speed > 0 && t.state === 'running'" class="speed">{{ bytes(t.speed) }}/s</small>
          <small v-else-if="!t.issue">{{ stamp(t.updated) }}</small>
        </div>
        <div class="task-progress">
          <div class="progress-label">
            <span>{{ taskProgress(t) }}</span>
            <strong v-if="t.state === 'running' && t.totalBytes">{{ progress(t) }}%</strong>
          </div>
          <progress v-if="t.state === 'running' && t.totalBytes" :value="progress(t)" max="100"
            aria-label="已传输字节"></progress>
          <small>{{ bytes(t.bytes) }}{{ t.totalBytes > 0 && t.state !== 'completed' ? ' / ' + bytes(t.totalBytes) : '' }}</small>
        </div>
        <div class="actions task-actions">
          <button
            v-if="op(t)"
            :class="{ primary: t.state === 'attention' }"
            :disabled="busy"
            @click="action(t)"
          >
            {{ label(t) }}
          </button>
          <button class="link" :disabled="busy" @click="run(() => inspect(t.id))">详情<Icon name="right" /></button>
        </div>
      </div>
    </div>
    <Pager
      v-if="result"
      :total="result.total"
      :offset="offset"
      :limit="limit"
      @select="change(state, $event)"
    />
    <Modal v-if="detail" :title="detail.title" :busy="busy" wide @close="close">
      <div v-if="priorTasks.length">
        <button class="link" :disabled="busy" @click="previousTask">返回原任务</button>
      </div>
      <dl>
        <dt>下载来源</dt>
        <dd>{{ detail.source }}</dd>
        <dt>状态</dt>
        <dd>{{ taskStates[detail.state] }} · {{ taskProgress(detail) }}</dd>
        <dt>保存到</dt>
        <dd>{{ detail.dir }}</dd>
        <dt>重复文件</dt>
        <dd>{{ dupNames[detail.dup] }}</dd>
      </dl>
      <p class="alert" v-if="detail.issue">{{ detail.issue }}</p>
      <form v-if="editingDir" class="stack box pad" @submit.prevent="saveDirectory">
        <fieldset class="stack grow" :disabled="busy">
          <label class="field">新的保存目录
            <input ref="locationInput" v-model.trim="newDir" required maxlength="400" autocomplete="off"
              :aria-invalid="!!locationError" aria-describedby="location-feedback"
              @input="locationError = ''; locationNote = ''" />
          </label>
          <small>只修改这批未完成的文件。已保存文件和订阅的默认目录不变。</small>
          <template v-if="detail.partialBytes">
            <small>默认校验并复制 {{ bytes(detail.partialBytes) }} 的断点，原目录中的临时文件会保留。</small>
            <label class="choice"><input type="checkbox" v-model="restartPartial" />无法读取原断点，从头下载未完成的文件</label>
          </template>
          <div class="actions">
            <button type="button" @click="editingDir = false">取消修改</button>
            <button type="submit" class="primary">检查并更换</button>
          </div>
        </fieldset>
        <div id="location-feedback" role="status" class="break" :class="{ alert: locationError }">
          {{ locationError || locationNote }}
        </div>
      </form>
      <div class="actions" v-else>
        <button v-if="detail.state === 'paused'" :disabled="busy" @click="editDirectory(detail)">更换保存目录</button>
        <button v-if="detail.ruleId" class="link" @click="navigate({ page: 'sub', id: detail.ruleId })">
          打开对应订阅
        </button>
        <button
          v-if="detail.ruleId && !detail.manual && ['paused', 'attention'].includes(detail.state)"
          @click="action(detail, 'manual')"
          :disabled="busy"
        >
          转为手动处理
        </button>
        <button
          v-if="!detail.ruleId && detail.state === 'paused'"
          class="danger"
          :disabled="busy"
          @click="action(detail, 'remove')"
        >
          移除任务
        </button>
        <button
          v-if="
            detail.bot &&
            ['paused', 'attention'].includes(detail.state) &&
            (!detail.needsEntry || detail.hasEntry)
          "
          :disabled="busy"
          @click="action(detail, 'repair')"
        >
          更换原资源入口
        </button>
        <button
          v-if="['retry', 'space', 'attention'].includes(detail.state)"
          :disabled="busy"
          @click="action(detail, 'pause')"
        >
          {{ detail.state === 'attention' ? '暂停以更换目录' : '暂停本批' }}
        </button>
      </div>
      <div v-for="f in detail.files" :key="f.id" class="spread line">
        <div class="grow break">
          <strong>{{ f.name }}</strong
          ><small class="block">{{ fileState(f.state) }} · {{ bytes(f.size) }} {{ f.issue }}</small
          ><small>{{ f.path }}</small>
          <small v-if="f.local === 'offline'" class="block">位置不可访问，请检查磁盘和权限。</small>
          <small v-else-if="f.local === 'invalid'" class="block">文件已变化，保留原文件，请核对。</small>
          <small v-else-if="f.local === 'missing'" class="block">原位置缺少文件</small>
        </div>
        <div class="actions">
          <button v-if="f.hasSource" class="link" :disabled="busy" @click="viewSource(detail.id, f)">
            查看原帖
          </button>
          <button v-if="f.replacementId" :disabled="busy" @click="followReplacement(f.replacementId)">
            查看补下载
          </button>
          <button v-else-if="f.local === 'missing'" :disabled="busy" @click="redownload(detail.id, f)">
            补下载此文件
          </button>
          <button
            v-if="f.path && ['completed', 'skipped'].includes(f.state) && (!f.local || f.local === 'saved')"
            :disabled="busy"
            @click="
              run(async () => {
                await api('locate', { id: f.id, taskId: detail!.id })
              })
            "
          >
            查看位置
          </button>
        </div>
      </div>
      <Pager
        :total="detail.totalFiles"
        :offset="filesOffset"
        :limit="limit"
        :busy="busy"
        @select="(n) => run(() => inspect(detail!.id, n))"
      />
      <p class="alert" v-if="error" role="alert">{{ error }}</p>
      <template #actions
        ><button v-if="op(detail) && !editingDir" :disabled="busy" class="primary" @click="action(detail)">
          {{ label(detail) }}
        </button></template
      >
    </Modal>
    <Modal v-if="originalPost" title="来源主帖" @close="originalPost = undefined">
      <div class="break">
        <strong>{{ originalPost.channelTitle }}</strong>
        <small v-if="originalPost.date" class="block">{{ stamp(originalPost.date) }}</small>
        <p class="multiline">{{ originalPost.text || originalPost.title }}</p>
        <small v-if="!originalPost.complete">{{ originalPost.warning || '部分附件尚未读全。' }}</small>
        <p v-for="m in originalPost.main" :key="m.id">{{ m.name }} · {{ bytes(m.size) }}</p>
      </div>
      <a v-if="postLink(originalPost)" :href="postLink(originalPost)" target="_blank" rel="noreferrer noopener">
        在 Telegram 打开原帖
      </a>
    </Modal>
    <Modal v-if="repair" title="补充原机器人入口" :busy="busy" @close="close">
      <p>{{ repair.title }} · {{ taskProgress(repair) }}</p>
      <p>保存只核对原机器人，不自动发出消息。之后可选择重新请求并继续。</p>
      <label class="field"
        >带资源编号的原机器人链接<input
          type="password"
          autocomplete="off"
          v-model="entry"
          placeholder="https://t.me/原机器人?start=资源编号"
      /></label>
      <p v-if="error" role="alert" class="alert">{{ error }}</p>
      <template #actions
        ><button class="primary" :disabled="busy || !entry.trim()" @click="fix">核对并保存</button></template
      >
    </Modal>
  </section>
</template>

<style scoped>
.downloads { container: downloads / inline-size; }
.downloads > header { flex-wrap: wrap; }
.downloads > header h1 { overflow-wrap: anywhere; }
.downloads > header button, .downloads .draft button, .downloads .task-actions button, .task-empty button {
  min-height: 44px;
}
.drafts { padding: 16px 20px; }
.drafts h3 { gap: 8px; font-size: 15px; }
.drafts h3 svg { color: var(--blue); }
.drafts .draft {
  flex-wrap: wrap;
  gap: 8px;
  margin-top: 12px;
  padding-top: 12px;
  border-top: 1px solid var(--line);
}
.drafts .draft .grow { flex-basis: 220px; }
.task-tools .search { flex: 1 1 210px; max-width: 320px; }
.task-tools .search input { min-height: 44px; }
.task-tools .search svg { top: calc(50% - 9px); }
.task-tools .tabs button { min-height: 44px; }
.task-empty {
  display: grid;
  justify-items: center;
  align-content: center;
  gap: 16px;
  padding-block: clamp(56px, 11vh, 112px);
  background: var(--surface);
}
.task-empty h3 { margin: 0; font-size: 18px; }
.empty-icon, .source-icon {
  display: inline-grid;
  place-items: center;
  color: var(--blue);
  background: var(--tint);
}
.empty-icon { width: 64px; height: 64px; border-radius: 20px; }
.empty-icon svg { width: 32px; height: 32px; }
.task-list .tablehead, .task-list .item {
  grid-template-columns: minmax(0, 1.35fr) minmax(126px, .65fr) minmax(160px, 1fr) 156px;
  gap: clamp(16px, 2cqi, 32px);
  padding-inline: clamp(16px, 2cqi, 28px);
}
.task-list .tablehead { font-weight: 550; padding-block: 12px; }
.task-list .item {
  padding-block: 16px;
  min-height: 84px;
  transition: background-color 150ms ease;
}
.source { gap: 12px; }
.source strong { font-size: 15px; }
.source-icon {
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
.task-list .task-actions { gap: 8px; }
.task-list .task-actions button { padding-inline: 11px; }
.task-list .task-actions .link { gap: 3px; padding-inline: 6px 0; min-width: 44px; }
.task-actions .link svg { width: 15px; height: 15px; }
@media (hover: hover) {
  .task-list .item:is(:hover, :focus-within) {
    background: color-mix(in srgb, var(--soft) 65%, var(--surface));
  }
}
@container downloads (max-width: 930px) {
  .task-tools .search { max-width: 100%; }
  .task-list .tablehead, .task-list .item { gap: 12px; }
  .task-list .source-icon { display: none; }
}
@container downloads (max-width: 760px) {
  .task-tools .tabs {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    width: 100%;
    gap: 4px;
  }
  .task-tools .tabs button {
    min-width: 0;
    white-space: normal;
    padding-inline: 4px;
    gap: 4px;
    font-size: 13px;
    flex-wrap: wrap;
  }
  .task-list .tablehead { display: none; }
  .task-list .tablehead + .item { border-top: 0; }
  .task-list .item {
    grid-template-columns: minmax(0, 1fr) minmax(108px, 38%);
    gap: 14px;
    padding: 16px;
  }
  .task-list .task-state { justify-items: end; text-align: right; }
  .task-list .task-actions { flex-direction: row; }
  .task-list .task-actions button { width: auto; padding-inline: 8px; }
  .task-list .task-actions .link { padding-left: 0; }
}
@container downloads (max-width: 430px) {
  .task-list .task-actions .link svg { display: none; }
  .task-list .item { padding: 14px; gap: 12px 8px; }
  .task-list .task-actions { gap: 4px; }
}
@container downloads (max-width: 335px) {
  .task-tools .tabs { grid-template-columns: repeat(2, minmax(0, 1fr)); }
}
@media (prefers-reduced-motion: reduce) {
  .task-list .item { transition: none; }
}
</style>
