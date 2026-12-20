<script setup lang="ts">
import { computed, onUnmounted, ref } from 'vue'
import { useWorkspaceApi, confirmAction, toast, useBusy } from './session'
import { freshHistory, historyStep, type HistoryRead } from './scan'
import { librarySource } from './logic'
import type { Channel, Post, Scan } from './models'
import Modal from './Modal.vue'
import ChannelInput from './ChannelInput.vue'
import PostSelection from './PostSelection.vue'
const api = useWorkspaceApi()
const props = defineProps<{ scan?: Scan }>()
const emit = defineEmits<{ close: []; added: [] }>()
const { busy, error, run } = useBusy()
interface Failure { id: string; reason: string }
interface ImportSnapshot {
  read: HistoryRead
  imported: string[]
  unconfirmed?: string[]
  failures?: Failure[]
}
const initial = props.scan?.snapshot as ImportSnapshot | undefined
const read = ref<HistoryRead>(initial?.read ?? freshHistory())
const imported = ref<string[]>(initial?.imported ?? [])
const source = ref(read.value.source)
const target = computed(() => librarySource(source.value))
const single = computed(() => !!read.value.channel && !!librarySource(read.value.source).post)
const scanId = ref(props.scan?.id || crypto.randomUUID())
const persisted = ref(!!props.scan)
const managed = computed(() => read.value.channel?.managed)
const stopping = ref(false),
  adding = ref(false)
const failures = ref<Failure[]>(initial?.failures ?? [])
const unconfirmed = ref<string[]>(initial?.unconfirmed ?? [])
const remainingCount = computed(() =>
  read.value.selected.filter((id) => !unconfirmed.value.includes(id) && !failures.value.some((f) => f.id === id)).length,
)
const title = (id: string) => read.value.posts.find((p) => p.id === id)?.title ?? '主帖'
const reading = ref(false)
function changeSource(value: string) {
  if (busy.value || unconfirmed.value.length || value === source.value) return
  source.value = value
  error.value = ''
  if (!read.value.channel) return
  failures.value = []
  read.value = freshHistory()
  imported.value = []
  scanId.value = crypto.randomUUID()
  persisted.value = false
}
async function save(active = false, resume = false) {
  if (!read.value.channel || !managed.value) return
  // Browsing a channel alone must not create a task or a saved selection.
  if (!persisted.value && !read.value.selected.length && !unconfirmed.value.length) return
  if (!active && read.value.done && imported.value.length === read.value.posts.length) {
    if (persisted.value) await api('forgetScan', { id: scanId.value })
    persisted.value = false
    return
  }
  // Never persist an invite token. Continue from the verified channel ID.
  const savedSource = single.value ? read.value.source.split(/[?#]/)[0] : read.value.channel.id
  const reply = await api<{ paused: boolean }>('saveScan', {
    id: scanId.value,
    title: '导入 · ' + read.value.channel.title,
    kind: 'import',
    state: active ? 'ready' : 'paused',
    resume,
    snapshot: {
      read: { ...read.value, source: savedSource }, imported: imported.value,
      unconfirmed: unconfirmed.value, failures: failures.value,
    },
  })
  persisted.value = true
  if (active && reply.paused) stopping.value = true
}
function previewPost() {
  void run(async () => {
    const link = target.value.post
    if (!link) return
    const post = await api<Post>('post', { source: link })
    read.value = {
      source: link, channel: { title: post.channelTitle, id: post.chatId, managed: post.managed },
      posts: [post], selected: post.managed ? [post.id] : [], done: true, cursor: null,
    }
  })
}
function previewChannel(all = true) {
  void run(async () => {
    stopping.value = false
    reading.value = true
    try {
      if (!read.value.channel || single.value) {
        const channel = await api<Channel>('resolve', { source: target.value.channel, libraryPreview: true })
        if (single.value && read.value.channel?.id !== channel.id)
          throw new Error('频道身份已改变，请重新选择频道。')
        if (single.value) {
          scanId.value = crypto.randomUUID()
          persisted.value = false
          imported.value = []
          failures.value = []
        }
        read.value = { ...freshHistory(channel.id), channel }
        if (target.value.invite) source.value = channel.id
      }
      const known = new Set(read.value.posts.map((p) => p.id))
      const cursors = new Set<string | null>()
      while (managed.value && !read.value.done && !stopping.value) {
        if (cursors.has(read.value.cursor)) throw new Error('频道读取位置重复，请稍后重试。')
        cursors.add(read.value.cursor)
        await historyStep(read.value, api, known)
        if (!all) break
      }
    } finally {
      reading.value = false
    }
  })
}
function accept(ids: string[]) {
  const success = new Set(ids)
  imported.value = [...new Set([...imported.value, ...success])]
  read.value.selected = read.value.selected.filter((x) => !success.has(x))
  unconfirmed.value = []
}
function reconcile() {
  void run(async () => {
    const ids = unconfirmed.value
    if (!ids.length) return
    const result = await api<{ imported: string[] }>('library', { checkImported: ids })
    if (!Array.isArray(result.imported) || !result.imported.every((id) => ids.includes(id)))
      throw new Error('未能核实已收录的主帖，请稍后再次核对。')
    const accepted = new Set(result.imported)
    accept([...accepted])
    await save()
    emit('added')
    const missing = ids.length - accepted.size
    toast('已核实收录 ' + accepted.size + ' 帖' + (missing ? '，另有 ' + missing + ' 帖未收录，已保留勾选。' : '。'))
    if (!read.value.selected.length && !failures.value.length) emit('close')
  })
}
function add() {
  void run(async () => {
    if (unconfirmed.value.length) return
    const wanted = new Set(read.value.selected)
    const remaining = read.value.posts.filter((p) => wanted.has(p.id))
    if (!remaining.length) return
    let count = 0,
      already = 0
    adding.value = true
    stopping.value = false
    let resume = true
    try {
      while (remaining.length && !stopping.value) {
        const posts = remaining.splice(0, 3)
        // Save the exact group before making a request. A reload or lost
        // response must go through read-only reconciliation before any retry.
        unconfirmed.value = posts.map((p) => p.id)
        failures.value = failures.value.filter((f) => !unconfirmed.value.includes(f.id))
        await save(true, resume)
        resume = false
        if (stopping.value) {
          unconfirmed.value = []
          break
        }
        const ack = await api<{ added: number; failed: Failure[] }>('import', {
          posts,
        })
        if (!Number.isInteger(ack.added) || ack.added < 0 || !Array.isArray(ack.failed) ||
          ack.added + ack.failed.length > posts.length ||
          !ack.failed.every((f) => unconfirmed.value.includes(f.id)) ||
          new Set(ack.failed.map((f) => f.id)).size !== ack.failed.length)
          throw new Error('收录结果不完整，请核对本次结果。')
        const failed = new Set(ack.failed.map((f) => f.id))
        count += ack.added
        already += posts.length - ack.added - failed.size
        failures.value.push(...ack.failed)
        accept(unconfirmed.value.filter((id) => !failed.has(id)))
        await save(true)
        emit('added')
      }
    } finally {
      adding.value = false
      await save()
    }
    toast('已收录 ' + count + ' 条主帖' + (already ? '，已有 ' + already + ' 条' : ''))
    if (stopping.value || failures.value.length) return
    emit('close')
  })
}
function close() {
  void run(async () => {
    await save()
    emit('close')
  })
}
async function abandon() {
  if (await confirmAction('丢弃这次选帖进度？', '已收录的主帖不会移除。', '丢弃进度')) {
    await run(async () => {
      if (persisted.value) await api('forgetScan', { id: scanId.value })
      emit('close')
    })
  }
}
onUnmounted(() => {
  stopping.value = true
})
</script>
<template>
  <Modal title="预览频道或主帖" close-label="关闭" :busy="busy" wide @close="close">
    <p>选择你管理的频道，或粘贴频道内任意一条主帖链接。预览不会自动收录。</p>
    <fieldset :disabled="busy || unconfirmed.length > 0">
      <ChannelInput managed-only :model-value="source" @update:model-value="changeSource" />
    </fieldset>
    <small v-if="target.invite">只识别当前账号已加入并管理的频道，不会自动加入，也不保存邀请链接。</small>
    <p class="alert" role="alert" v-if="error">{{ error }}</p>
    <div v-if="managed === false" class="stack">
      <p class="info">当前账号没有此频道的管理权限，请换一个频道或主帖。</p>
    </div>
    <template v-else>
      <div v-if="!unconfirmed.length && !reading && (!read.channel || single)" class="actions">
        <button class="primary" :disabled="busy || !source.trim()" @click="previewChannel()">预览整个频道</button>
        <button v-if="target.post && !read.channel" :disabled="busy" @click="previewPost">只看这条主帖</button>
      </div>
      <p v-if="reading && !read.channel" role="status">正在识别频道…</p>
      <template v-if="read.channel">
        <div class="spread summary">
          <div class="grow">
            <h3>{{ read.channel.title }}</h3>
            <small role="status">{{ single ? '单条主帖' : reading ? '正在读取整个频道' : read.done ? '频道已读完' : '频道尚未读完' }} · {{ read.posts.length }} 帖</small>
          </div>
          <div class="actions" v-if="!read.done && !reading && !unconfirmed.length">
            <button :disabled="busy" @click="previewChannel(false)">读取下一页</button>
            <button :disabled="busy" @click="previewChannel()">继续读取全部</button>
          </div>
        </div>
        <small v-if="adding || unconfirmed.length || failures.length" role="status">已选待处理 {{ remainingCount }} 帖 · 未确认 {{ unconfirmed.length }} 帖 · 失败 {{ failures.length }} 帖</small>
        <div class="info stack" v-if="unconfirmed.length && !adding">
          <strong>收录结果尚未确认</strong>
          <p>先从本机核对以下主帖。已收录的会取消勾选，其余保留，核对不会重新提交。</p>
          <span v-for="id in unconfirmed" :key="id" class="break">{{ title(id) }}</span>
        </div>
        <details v-if="failures.length" open>
          <summary>{{ failures.length }} 条主帖未能收录，已保留选择，可重试</summary>
          <p class="break" v-for="f in failures" :key="f.id">{{ title(f.id) }} · {{ f.reason }}</p>
        </details>
        <PostSelection
          v-if="read.posts.length"
          :key="scanId"
          preview
          :disabled="(busy && !reading) || unconfirmed.length > 0"
          :posts="read.posts"
          :done="read.done"
          v-model="read.selected"
          :blocked="imported"
        />
        <p v-else-if="read.done">此频道暂无可查看的主帖。</p>
        <div v-if="!reading && (read.selected.length || persisted)" class="spread summary">
          <small>关闭后可在「正在准备」中继续选帖。</small>
          <button class="link" :disabled="busy" @click="abandon">丢弃本次选帖进度</button>
        </div>
      </template>
    </template>
    <template #actions>
      <button v-if="reading" :disabled="stopping" @click="stopping = true">
        {{ stopping ? '正在暂停…' : '暂停读取' }}
      </button>
      <button v-else-if="adding" :disabled="stopping" @click="stopping = true">
        {{ stopping ? '正在停止…' : '完成当前批次后停止' }}
      </button>
      <button class="primary" v-else-if="unconfirmed.length" :disabled="busy" @click="reconcile">核对收录结果</button>
      <button class="primary" v-else-if="managed && read.selected.length" :disabled="busy" @click="add">
        收录所选 {{ read.selected.length }} 帖
      </button>
    </template>
  </Modal>
</template>

<style scoped>
.summary {
  flex-wrap: wrap;
}
.summary .grow {
  min-width: min(180px, 100%);
}
</style>
