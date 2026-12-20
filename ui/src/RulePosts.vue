<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef } from 'vue'
import { message, useBusy, useWorkspaceApi } from './session'
import { beijingDate, bytes, content, matchPost, mediaKinds, stamp, unique } from './logic'
import type { CommentPage, HistoryPage, Media, Post, Subscription } from './models'
import Icon from './Icon.vue'
import Modal from './Modal.vue'

type PreviewRule = Subscription & { postId?: string; postKey?: string; since?: number; futureOnly?: boolean }
interface Replies {
  files: Media[]
  cursor: string | null
  done: boolean
  absent?: boolean
  error?: string
}

const props = defineProps<{ rule: PreviewRule }>()
defineEmits<{ close: [] }>()
// Snapshot the saved rule for this dialog. Its reads never reuse or advance the monitor's cursors.
const rule = props.rule
const fixed = rule.kind === 'post'
const from = !fixed && rule.range === 'month'
  ? beijingDate(rule.since || Date.now() / 1000 - 29 * 86400)
  : ''
const api = useWorkspaceApi()
const request = new AbortController()
const { run, busy, error } = useBusy()
const pages = shallowRef<Post[][]>([])
const index = ref(0)
const cursor = ref<string | null>(null)
const done = ref(false)
const heading = ref<HTMLElement>()
const expanded = ref('')
const loading = ref('')
const replies = ref<Record<string, Replies>>({})
const current = computed(() => pages.value[index.value] ?? [])
const results = computed(() => current.value
  .filter((p) => fixed || !matchPost(p, rule.filter, from))
  .map((post) => ({ post, main: post.main.filter((m) => rule.main.includes(m.kind)) }))
  .filter((row) => fixed || row.main.length || rule.comments.length || !row.post.complete))
const pending = computed(() =>
  current.value.filter((p) => !p.complete || (from && !p.date)).length,
)

function showPage(i: number) {
  expanded.value = ''
  index.value = i
  error.value = ''
  void nextTick(() => heading.value?.focus())
}
function nextPage() {
  if (index.value + 1 < pages.value.length) return showPage(index.value + 1)
  if (done.value) return
  void run(async () => {
    const chatId = rule.chatId
    if (!chatId) throw new Error('缺少原频道信息，请重新核对订阅。')
    if (fixed) {
      if (!rule.postId) throw new Error('无法确认原主帖，已停止读取。')
      const p = await api<Post>('post', { chatId, messageId: rule.postId }, request.signal)
      if (p.chatId !== chatId || p.messageId !== rule.postId || (rule.postKey && rule.postKey !== p.id))
        throw new Error('主帖或相册归属已变化，已停止读取。')
      pages.value = [[p]]
      done.value = true
      return
    }
    const r = await api<HistoryPage>('history', { chatId, cursor: cursor.value }, request.signal)
    if (r.channel.id !== chatId || r.items.some((p) => p.chatId !== chatId))
      throw new Error('频道身份已变化，已停止读取。')
    if (!r.done && (!r.cursor || r.cursor === cursor.value)) throw new Error('主帖未读全，请重试。')
    done.value = r.done || !!(from && r.items.some((p) => p.date > 0 && beijingDate(p.date) < from))
    cursor.value = r.cursor
    if (r.done && !r.items.length && pages.value.length) return
    pages.value = [...pages.value, r.items]
    if (pages.value.length > 1) showPage(pages.value.length - 1)
  })
}
async function readReplies(post: Post) {
  if (loading.value || !rule.comments.length) return
  const previous = replies.value[post.id] ?? { files: [], cursor: null, done: false }
  if (previous.done) return
  loading.value = post.id
  try {
    const r = await api<CommentPage>('comments', { post, cursor: previous.cursor }, request.signal)
    if ((!r.done && (!r.cursor || previous.cursor === r.cursor)) || (previous.cursor && !r.hasDiscussion))
      throw new Error('无法确认评论范围。')
    replies.value[post.id] = {
      files: unique([...previous.files, ...r.items.filter((f) => rule.comments.includes(f.kind))]),
      cursor: r.cursor,
      done: r.done,
      absent: !r.hasDiscussion,
    }
  } catch (err) {
    replies.value[post.id] = { ...previous, error: message(err) }
  } finally {
    loading.value = ''
  }
}
function toggle(post: Post) {
  expanded.value = expanded.value === post.id ? '' : post.id
  if (expanded.value && !replies.value[post.id]) void readReplies(post)
}
const thread = computed(() => replies.value[expanded.value])
onMounted(nextPage)
onBeforeUnmount(() => request.abort())
</script>

<template>
  <Modal title="浏览匹配帖子" wide @close="$emit('close')">
    <div class="break">
      <h3>{{ rule.name }}</h3>
      <p>{{ rule.channelTitle }} · {{ content(rule) }}</p>
      <small v-if="rule.filter">主帖包含 {{ rule.filter }}</small>
    </div>
    <div class="info">
      <Icon name="info" />
      <div class="grow">
        只读预览，不会创建下载或改变订阅进度。
        <span v-if="rule.range === 'new' || rule.futureOnly">历史内容仅用于核对筛选条件，实际跟踪以订阅起点为准。</span>
        <span v-if="from">按北京时间从 {{ from }} 起查看{{ rule.since ? '。' : '，启用时再确定起点。' }}</span>
      </div>
    </div>
    <div v-if="pages.length">
      <div class="spread" ref="heading" tabindex="-1" role="status">
        <strong>{{ fixed ? '指定主帖' : '第 ' + (index + 1) + ' 页 · 已读 ' + current.length + ' 帖' }}</strong>
        <small v-if="rule.comments.length">展开主帖后按需读取评论</small>
      </div>
      <p v-if="pending" class="alert">本页有 {{ pending }} 帖尚未读全或发布时间未知，结果可能不完整。</p>
      <p v-if="!results.length" class="spaced">本页暂无符合条件的主帖。</p>
      <article v-for="{ post, main } in results" :key="post.id" class="line">
        <div class="spread">
          <div class="grow break">
            <strong>{{ post.title }}</strong>
            <small class="block">{{ post.date ? stamp(post.date) : '发布时间未知' }} · 匹配附件 {{ main.length }} 项</small>
            <small v-if="!post.complete">{{ post.warning || '主帖未读全' }}</small>
          </div>
          <button :aria-expanded="expanded === post.id" :disabled="!!loading && loading !== post.id"
            @click="toggle(post)">{{ expanded === post.id ? '收起文件' : '查看匹配文件' }}</button>
        </div>
        <div class="stack tight spaced" v-if="expanded === post.id" aria-live="polite">
          <div v-for="f in [...main, ...(thread?.files ?? [])]" :key="f.id" class="row">
            <Icon :name="f.kind" />
            <span class="grow break">{{ f.name }}
              <small class="block">{{ f.zone === 'main' ? '主帖' : '评论' }} · {{ mediaKinds[f.kind] }} · {{ bytes(f.size) }}</small>
            </span>
          </div>
          <p v-if="loading === post.id" role="status">正在读取评论…</p>
          <template v-else-if="thread">
            <p v-if="thread.error" class="alert break" role="alert">评论未读全，已保留读取结果。{{ thread.error }}</p>
            <p v-else-if="thread.absent">此帖暂无可读评论区。</p>
            <small v-else>匹配评论文件 {{ thread.files.length }} 项 · {{ thread.done ? '已读到末尾' : '还有评论未读' }}</small>
            <div v-if="!thread.done">
              <button @click="readReplies(post)">{{ thread.error ? '重试读取评论' : '读取更多评论' }}</button>
            </div>
          </template>
          <p v-else-if="!main.length">暂无匹配的主帖附件。</p>
        </div>
      </article>
    </div>
    <div class="alert break" v-if="error" role="alert">{{ error }}</div>
    <div class="actions">
      <button v-if="index > 0" :disabled="busy || !!loading" @click="showPage(index - 1)">上一页</button>
      <span v-if="busy" role="status">正在读取主帖…</span>
      <button v-else-if="error || !done || index + 1 < pages.length" :disabled="!!loading" @click="nextPage">
        {{ error ? '重试读取主帖' : '下一页' }}
      </button>
      <small v-else-if="!fixed" role="status">已读到范围末尾</small>
    </div>
  </Modal>
</template>
