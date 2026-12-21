<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, shallowRef, watch } from 'vue'
import { useWorkspaceApi, message, useBusy, liveScan, route } from './session'
import { beijingDate, matchPost, unique } from './logic'
import {
  advanceReplies,
  filesFor,
  freshHistory,
  freshProgress,
  historyStep,
  recheckReplies,
  reconcileFiles,
  type HistoryRead,
  type PostProgress,
} from './scan'
import type { Form, Picked, DraftScan } from './form'
import type { Channel, CommentPage, Media, Post, Scan } from './models'
import PostSelection from './PostSelection.vue'
import FileSelection from './FileSelection.vue'

const api = useWorkspaceApi()
const props = defineProps<{ form: Form; once: boolean; scan?: Scan }>()
const emit = defineEmits<{ selection: [value: Picked | null]; reading: [value: boolean] }>()
const { run, busy, error } = useBusy()
const draft = props.scan?.snapshot as DraftScan | undefined
const resumed =
  props.once &&
  props.form.kind === 'channel' &&
  draft?.read.channel &&
  draft.form.source.trim() === props.form.source.trim() &&
  draft.form.range === props.form.range &&
  draft.form.filter === props.form.filter &&
  draft.form.from === props.form.from &&
  draft.form.to === props.form.to &&
  draft.form.main.join() === props.form.main.join() &&
  draft.form.comments.join() === props.form.comments.join()
    ? draft
    : undefined
const h = ref<HistoryRead>(
  resumed ? { ...resumed.read, selected: [...resumed.read.selected] } : freshHistory(props.form.source),
)
const scanId = ref<string>((resumed && props.scan?.id) || crypto.randomUUID())
const sample = ref<string[]>([]),
  stopping = ref(false),
  loadingFiles = ref(false)
const selected = shallowRef<Media[]>([])
const positions = shallowRef<Record<string, PostProgress>>({ ...resumed?.prepared?.positions })
const needsCheck = ref(!!resumed)
const checking = ref(false)
const checked = ref(0)
const report = ref('')
const blocked = ref<Record<string, string>>({})
let pendingIds = new Set(resumed?.prepared?.selected ?? [])
const fixed = computed(() => props.form.kind === 'post')
const from = computed(() =>
  !props.once
    ? ''
    : props.form.range === 'month'
      ? beijingDate(Date.now() / 1000 - 29 * 86400)
      : props.form.range === 'new'
        ? props.form.from
        : '',
)
const to = computed(() => (props.form.range === 'new' ? props.form.to : ''))
const eligible = computed(() =>
  h.value.posts.filter((p) => fixed.value || !matchPost(p, props.form.filter, from.value, to.value)),
)
const unknown = computed(
  () => h.value.posts.filter((p) => !p.date && !fixed.value && (from.value || to.value)).length,
)
const wanted = computed(() => new Set(h.value.selected))
const posts = computed(() => eligible.value.filter((p) => wanted.value.has(p.id)))
const files = computed(() => {
  if (needsCheck.value) return []
  return unique(posts.value.flatMap((p) =>
    blocked.value[p.id] ? [] : filesFor(p, positions.value[p.id], props.form.main),
  ))
})
const failures = computed(() => posts.value.filter((p) =>
  !blocked.value[p.id] && (positions.value[p.id]?.error || !p.complete),
))
const remaining = computed(() =>
  posts.value.filter((p) => !blocked.value[p.id] && !positions.value[p.id]?.done),
)
const incomplete = computed(() => !!(failures.value.length || remaining.value.length || Object.keys(blocked.value).length))
const title = computed(() => h.value.channel?.title || '')
const started = computed(() => Object.keys(positions.value).length > 0)
let stopped = false
function resetFiles() {
  selected.value = []
  positions.value = {}
  blocked.value = {}
  pendingIds.clear()
  needsCheck.value = false
  report.value = ''
  sample.value = []
  error.value = ''
}
function reset() {
  h.value = freshHistory(props.form.source.trim())
  resetFiles()
  scanId.value = crypto.randomUUID()
  emit('selection', null)
}
watch(
  () => [
    props.form.source,
    props.form.kind,
    props.form.range,
    props.form.filter,
    props.form.from,
    props.form.to,
    props.form.main,
    props.form.comments,
  ],
  reset,
  { deep: true },
)
watch(busy, (b) => emit('reading', b))
watch([selected, posts, incomplete, needsCheck], () => {
  emit(
    'selection',
    h.value.channel && !needsCheck.value
      ? {
          files: selected.value,
          title: posts.value.length === 1 ? posts.value[0]!.title : title.value,
          source: title.value,
          partial: incomplete.value,
          scanId: fixed.value ? undefined : scanId.value,
        }
      : null,
  )
})
let pending = Promise.resolve()
function save(active = false, resume = false) {
  if (!props.once || fixed.value || !h.value.channel || needsCheck.value) return Promise.resolve()
  const state = active ? 'ready' : 'paused'
  const cleanSource = h.value.source.split(/[?#]/)[0]
  const payload = {
    id: scanId.value,
    resume,
    kind: 'download',
    state,
    title: '下载 · ' + title.value,
    snapshot: {
      form: { ...props.form, source: cleanSource },
      read: { ...h.value, source: cleanSource },
      prepared: {
        positions: positions.value,
        selected: [...new Set([...pendingIds, ...selected.value.map((f) => f.id)])],
      },
    },
  }
  pending = pending
    .catch(() => {})
    .then(async () => {
      const reply = await api<{ paused?: boolean }>('saveScan', payload)
      if (reply.paused && active) stopping.value = true
    })
  return pending
}
function persist() {
  void save().catch((reason) => {
    error.value = message(reason)
  })
}
watch([selected, () => props.form.dir, () => props.form.dup], () => {
  if (!busy.value && !stopped) persist()
})
watch(
  () => h.value.selected,
  () => {
    if (h.value.channel && !fixed.value && !busy.value) {
      const keep = new Set(h.value.selected)
      positions.value = Object.fromEntries(Object.entries(positions.value).filter(([id]) => keep.has(id)))
      blocked.value = Object.fromEntries(Object.entries(blocked.value).filter(([id]) => keep.has(id)))
      if (pendingIds.size) {
        const hidden = posts.value.flatMap((p) =>
          blocked.value[p.id] ? filesFor(p, positions.value[p.id], props.form.main) : [],
        )
        pendingIds = new Set(hidden.map((f) => f.id).filter((id) => pendingIds.has(id)))
      }
      const kept = new Set(files.value.map((f) => f.id))
      selected.value = selected.value.filter((f) => kept.has(f.id))
      report.value = ''
    }
  },
)
function stop() {
  stopping.value = true
}
const owner = route.value
watch([busy, scanId, () => h.value.channel], () => {
  if (!props.once || fixed.value) return
  if (busy.value || h.value.channel)
    liveScan.value = { id: scanId.value, draft: owner, reading: busy.value, stop }
  else if (liveScan.value?.stop === stop) liveScan.value = undefined
})
onUnmounted(() => {
  if (liveScan.value?.stop === stop) liveScan.value = undefined
  stopped = true
  stop()
})
// Never offer a stored list for download before checking the current source.
// Work on copies so a stopped recheck leaves the previous checkpoint intact.
async function verifyProgress() {
  const original = h.value
  if (!original.channel) return
  stopping.value = false
  checking.value = true
  checked.value = 0
  report.value = ''
  const interrupted = () => stopping.value || stopped || original !== h.value
  const wantedFiles = new Set([...pendingIds, ...selected.value.map((f) => f.id)])
  const previous = positions.value
  const saved = original.posts.filter((p) => wanted.value.has(p.id))
  const fresh = new Map<string, Post>()
  const problems: Record<string, string> = {}
  const nextPositions: Record<string, PostProgress> = {}
  const unresolved = new Set<string>()
  const keep: Media[] = []
  const checkedPosts: string[] = []
  let removed = 0, added = 0, excluded = 0
  needsCheck.value = true
  try {
    const channel = await api<Channel>('resolve', { source: original.source })
    if (channel.id !== original.channel.id) throw new Error('来源现在指向其他频道，已阻止下载。请核对来源。')
    for (const old of saved) {
      if (interrupted()) break
      const prior = previous[old.id]
      const before = filesFor(old, prior, props.form.main)
      try {
        const p = await api<Post>('post', { chatId: channel.id, messageId: old.messageId })
        if (p.id !== old.id || p.chatId !== channel.id || !p.complete)
          throw new Error('主帖身份或相册范围尚未核实。')
        if (matchPost(p, props.form.filter, from.value, to.value)) {
          fresh.set(old.id, p)
          excluded++
          removed += before.length
          continue
        }
        if (prior) {
          const next = await recheckReplies(api, p, prior, props.form.comments, interrupted)
          const diff = reconcileFiles(before, filesFor(p, next, props.form.main), wantedFiles)
          keep.push(...diff.kept)
          added += diff.added
          removed += diff.removed
          nextPositions[p.id] = next
        }
        fresh.set(old.id, p)
      } catch (e) {
        problems[old.id] = message(e)
        if (prior) nextPositions[old.id] = prior
        for (const file of before) if (wantedFiles.has(file.id)) unresolved.add(file.id)
      } finally {
        checked.value++
      }
      checkedPosts.push(old.id)
    }
    if (interrupted()) {
      if (!stopped) report.value = '已停止核对，原有进度保留。'
      return
    }
    h.value = {
      ...original,
      channel,
      selected: checkedPosts,
      posts: original.posts.map((p) => fresh.get(p.id) ?? p),
    }
    positions.value = nextPositions
    pendingIds = unresolved
    blocked.value = problems
    selected.value = keep
    needsCheck.value = false
    const messages = ['已核对 ' + fresh.size + ' 帖，保留 ' + keep.length + ' 个已选文件。']
    if (added) messages.push('新增或变更 ' + added + ' 项，未自动勾选。')
    if (removed) messages.push('已失效或不再匹配 ' + removed + ' 项。')
    if (excluded) messages.push(excluded + ' 帖已超出当前筛选范围。')
    if (Object.keys(problems).length) messages.push('未核实的主帖不会加入下载，可重试核对。')
    report.value = messages.join('')
    await nextTick()
    await save()
  } finally {
    checking.value = false
  }
}
onMounted(() => {
  if (resumed) void run(verifyProgress)
})
function restart() {
  reset()
  read()
}
async function step(p: Post) {
  const state = positions.value[p.id] ?? freshProgress(props.form.comments)
  try {
    const next = await advanceReplies(api, p, state, props.form.comments)
    positions.value = { ...positions.value, [p.id]: next }
  } catch (e) {
    positions.value = { ...positions.value, [p.id]: { ...state, error: message(e) } }
  }
}
async function prepare(all = false) {
  stopping.value = false
  loadingFiles.value = true
  const first = !started.value
  try {
    await save(true, true)
    for (const p of remaining.value) {
      if (stopped || stopping.value) break
      do {
        await step(p)
        if (!fixed.value && props.form.comments.length) await save(true)
      } while (!stopping.value && all && !positions.value[p.id]?.done && !positions.value[p.id]?.error)
    }
    await nextTick()
    if (first) selected.value = [...files.value]
  } finally {
    loadingFiles.value = false
    await save()
  }
}
async function sampleRead() {
  sample.value = []
  const result: string[] = []
  for (const p of h.value.posts.slice(0, 5)) {
    if (stopping.value || stopped) break
    const why = matchPost(p, props.form.filter)
    if (why) {
      result.push(p.title + ' · ' + why)
      continue
    }
    const main = p.main.filter((m) => props.form.main.includes(m.kind)).length
    let comments = '未选评论'
    if (props.form.comments.length) {
      try {
        const page = await api<CommentPage>('comments', { post: p })
        comments = page.hasDiscussion
          ? '评论 ' +
            page.items.filter((f) => props.form.comments.includes(f.kind)).length +
            ' 项' +
            (page.done ? '' : '（仅首批）')
          : '无可用评论区'
      } catch (e) {
        comments = message(e)
      }
    }
    result.push(p.title + ' · 主帖附件 ' + main + ' 项 · ' + comments)
  }
  sample.value = result
}
function read(all = false) {
  void run(async () => {
    stopping.value = false
    error.value = ''
    if (fixed.value) {
      reset()
      const p = await api<Post>('post', { source: props.form.source })
      h.value = {
        source: props.form.source,
        posts: [p],
        selected: [p.id],
        channel: { id: p.chatId, title: p.channelTitle, managed: p.managed },
        done: true,
        cursor: null,
      }
      if (props.once) await prepare()
      else await sampleRead()
    } else {
      if (!props.once) reset()
      if (h.value.done) return
      if (h.value.channel && props.once) await save(true, true)
      if (stopped || stopping.value) return
      try {
        do {
          await historyStep(h.value, api)
          if (from.value && h.value.posts.some((p) => p.date && beijingDate(p.date) < from.value))
            h.value.done = true
          if (props.once) await save(true)
        } while (all && !stopping.value && !stopped && !h.value.done)
      } finally {
        if (props.once) await save()
      }
      if (!props.once) await sampleRead()
    }
  })
}
const loaded = computed(() => !!h.value.channel)
defineExpose({ read, stop, save, reset, busy, loaded, title })
</script>
<template>
  <div v-if="h.channel || busy || error" class="stack">
    <div class="spread">
      <h3>{{ title || '正在核对来源' }}</h3>
      <button v-if="busy" type="button" :disabled="stopping" @click="stop">
        {{ stopping ? '正在停止…' : '读完当前页后停止' }}
      </button>
    </div>
    <div v-if="checking" class="sub" role="status">
      正在核对原频道和文件，已检查 {{ checked }} / {{ h.selected.length }} 帖
    </div>
    <div v-else-if="busy" class="sub" role="status">
      {{ loadingFiles ? '正在准备文件…' : '正在读取主帖…' }} 已读 {{ h.posts.length }} 帖，发现
      {{ files.length }} 个文件
    </div>
    <p v-if="error" class="alert" role="alert">{{ error }}</p>
    <div class="stack" v-if="once && h.channel && !fixed && !busy && (needsCheck || report || started || error)">
      <p class="info" v-if="report" role="status">{{ report }}</p>
      <div class="actions">
        <button type="button" @click="run(verifyProgress)">
          {{ needsCheck || Object.keys(blocked).length ? '重试核对' : '核对已选主帖' }}
        </button>
        <button type="button" class="link" @click="restart">按原条件重新读取</button>
      </div>
      <details v-if="Object.keys(blocked).length" open>
        <summary>{{ Object.keys(blocked).length }} 帖暂未核实，已保留原选择</summary>
        <template v-for="p in h.posts" :key="p.id">
          <p class="break" v-if="blocked[p.id]">{{ p.title }} · {{ blocked[p.id] }}</p>
        </template>
      </details>
    </div>
    <template v-if="once && h.channel && !needsCheck">
      <template v-if="!fixed">
        <div class="actions" v-if="!h.done">
          <button type="button" :disabled="busy" @click="read()">读取下一页</button>
          <button type="button" :disabled="busy" @click="read(true)">继续扫描全部</button>
        </div>
        <small v-if="unknown">有 {{ unknown }} 条主帖发布时间未知，未自动纳入。</small>
        <PostSelection :posts="eligible" :done="h.done" v-model="h.selected" :disabled="busy" />
        <p class="sub">切换页面后可在「下载任务」查看进度。退出应用会停止读取，重新打开后可从已保存的位置继续。读取更多不会扩大已选范围。</p>
      </template>
      <p v-else class="break">{{ posts[0]?.title }}</p>
      <template v-if="posts.length && !busy && (!started || remaining.length)">
        <div class="actions">
          <button class="primary" type="button" @click="run(() => prepare(false))">
            {{ started && form.comments.length ? '继续读取评论' : '准备所选文件' }}
          </button>
          <button type="button" v-if="form.comments.length" @click="run(() => prepare(true))">
            读完所选主帖的评论
          </button>
        </div>
      </template>
      <template v-if="started">
        <p v-if="remaining.length" class="info">
          还有 {{ remaining.length }} 帖的文件未读完。可继续读取，也可以只下载已选文件。
        </p>
        <details v-if="failures.length">
          <summary>{{ failures.length }} 条主帖未读全</summary>
          <p v-for="p in failures" :key="p.id">{{ p.title }} · {{ positions[p.id]?.error || p.warning }}</p>
        </details>
        <p v-if="!files.length && !busy">已读取的范围中没有符合条件的文件。</p>
        <FileSelection :disabled="busy" :files="files" v-model="selected" />
      </template>
    </template>
    <template v-else-if="!once && h.channel && !busy">
      <p class="info">
        试匹配 {{ sample.length }} 帖，仅说明媒体和关键词筛选结果。未创建下载，不改变订阅起点。
      </p>
      <p v-for="(s, i) in sample" :key="i" class="break">{{ s }}</p>
    </template>
  </div>
</template>
