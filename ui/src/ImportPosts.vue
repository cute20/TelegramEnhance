<script setup lang="ts">
import { computed, onUnmounted, ref, watch } from 'vue'
import { useWorkspaceApi, confirmAction, navigate, toast, useBusy } from './session'
import { freshHistory, historyStep, type HistoryRead } from './scan'
import { isPostLink } from './logic'
import type { Post, Scan } from './models'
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
const single = computed(() => isPostLink(read.value.source))
const scanId = ref(props.scan?.id || crypto.randomUUID())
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
watch(
  () => read.value.source,
  (v) => {
    failures.value = []
    unconfirmed.value = []
    error.value = ''
    if (!read.value.channel) return
    read.value = freshHistory(v)
    imported.value = []
    scanId.value = crypto.randomUUID()
  },
)
async function save(active = false, resume = false) {
  if (!read.value.channel || !managed.value) return
  if (!active && read.value.done && imported.value.length === read.value.posts.length) {
    await api('forgetScan', { id: scanId.value })
    return
  }
  const source = read.value.source.split(/[?#]/)[0]
  const reply = await api<{ paused: boolean }>('saveScan', {
    id: scanId.value,
    title: '导入 · ' + read.value.channel.title,
    kind: 'import',
    state: active ? 'ready' : 'paused',
    resume,
    snapshot: {
      read: { ...read.value, source }, imported: imported.value,
      unconfirmed: unconfirmed.value, failures: failures.value,
    },
  })
  if (active && reply.paused) stopping.value = true
}
function scan(all: boolean) {
  void run(async () => {
    stopping.value = false
    reading.value = true
    try {
      if (read.value.channel) await save(true, true)
      if (stopping.value) return
      if (single.value) {
        const post = await api<Post>('post', { source: read.value.source.trim() })
        read.value.channel = { title: post.channelTitle, id: post.chatId, managed: post.managed }
        read.value.posts = [post]
        read.value.done = true
        if (post.managed) read.value.selected = [post.id]
        return
      }
      do {
        await historyStep(read.value, api)
        if (!managed.value) break
        await save(true)
      } while (all && !read.value.done && !stopping.value)
    } finally {
      reading.value = false
      await save()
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
      await api('forgetScan', { id: scanId.value })
      emit('close')
    })
  }
}
function external(once: boolean) {
  const post = single.value ? read.value.posts[0] : undefined
  emit('close')
  navigate({ page: 'editor', once, post, source: read.value.source })
}
onUnmounted(() => {
  stopping.value = true
})
</script>
<template>
  <Modal title="收录频道与主帖" :busy="busy" wide @close="close">
    <p>
      收录自己管理的频道或单条主帖，只保存索引，不下载原文件。选择当前已读取的主帖后，新发现的内容不会被自动勾选。
    </p>
    <fieldset :disabled="busy || unconfirmed.length > 0">
      <ChannelInput managed-only v-model="read.source" />
    </fieldset>
    <p class="alert" role="alert" v-if="error">{{ error }}</p>
    <div v-if="managed === false" class="stack">
      <p class="info">此频道不在当前账号的管理范围，可直接下载或订阅。</p>
      <div class="actions">
        <button @click="external(true)">下载一次</button><button @click="external(false)">自动订阅</button>
      </div>
    </div>
    <template v-else>
      <div v-if="!read.done && !unconfirmed.length" class="actions">
        <button v-if="reading" :disabled="stopping" @click="stopping = true">读完本页后停止</button>
        <template v-else>
          <button :disabled="busy || !read.source.trim()" @click="scan(false)">
            {{ read.channel ? '读取下一页' : single ? '读取主帖' : '读取第一页' }}
          </button>
          <button v-if="read.channel" :disabled="busy" @click="scan(true)">继续读取全部</button>
        </template>
      </div>
      <template v-if="read.channel">
        <h3>
          {{ read.channel.title }} · 已发现 {{ read.posts.length }} 帖 · 本次收录 {{ imported.length }} 帖
        </h3>
        <small role="status">已选待处理 {{ remainingCount }} 帖 · 未确认 {{ unconfirmed.length }} 帖 · 失败 {{ failures.length }} 帖</small>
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
          :disabled="busy || unconfirmed.length > 0"
          :posts="read.posts"
          :done="read.done"
          v-model="read.selected"
          :blocked="imported"
        />
        <small>离开时保留读取位置和选择，可在下载任务的「正在准备」中继续。</small>
        <button class="ghost" :disabled="busy" @click="abandon">丢弃本次选帖进度</button>
      </template>
    </template>
    <template #actions>
      <button v-if="adding" :disabled="stopping" @click="stopping = true">
        {{ stopping ? '正在停止…' : '完成当前批次后停止' }}
      </button>
      <button class="primary" v-else-if="unconfirmed.length" :disabled="busy" @click="reconcile">核对收录结果</button>
      <button class="primary" v-else-if="managed" :disabled="busy || !read.selected.length" @click="add">
        收录所选 {{ read.selected.length }} 帖
      </button>
    </template>
  </Modal>
</template>
