<script setup lang="ts">
import { computed, onUnmounted, ref, shallowRef, watch } from 'vue'
import {
  useWorkspaceApi,
  confirmAction,
  message,
  navigate,
  route,
  status,
  toast,
  useBusy,
  useCreation,
  usePoll,
} from './session'
import type { Channel, Detail, Kind, LibraryPost, LocalMedia, Scan, Task } from './models'
import { bytes, type DirectoryCheck, downloadEstimate, dupNames, mediaKinds, postLink, stamp, stateColor, unchangedSelection } from './logic'
import { checkedKeys } from './scan'
import Icon from './Icon.vue'
import Modal from './Modal.vue'
import Pager from './Pager.vue'
import Thumb from './Thumb.vue'
import ImportPosts from './ImportPosts.vue'

const api = useWorkspaceApi()
const tabs = { all: '全部', new: '有新增', missing: '有文件缺失' }
interface Results {
  items: LibraryPost[]
  total: number
  channels: Channel[]
}
const data = shallowRef<Results>()
const opened = shallowRef<Detail>(),
  scan = ref<Scan>(),
  importing = ref(false)
const { busy, error, run } = useBusy()
const { create, lookup, unresolved } = useCreation()
const filter = ref<keyof typeof tabs>('all'),
  q = ref(''),
  chatId = ref('')
const grid = ref(true),
  offset = ref(0),
  limit = 24
const selection = ref<string[]>([]), fileOffset = ref(0)
const zones = ['main', 'comment'] as const
const labels = { main: '主帖附件', comment: '评论区媒体' }
const types = ref<Record<(typeof zones)[number], Kind[]>>({ main: [], comment: [] })
const media = computed(() => opened.value?.media ?? [])
const visible = computed(() => media.value.filter((f) => {
  if (f.zone === 'bot') return false
  const kinds = types.value[f.zone]
  return !kinds.length || kinds.includes(f.kind)
}))
const selected = computed(() => new Set(selection.value))
const picked = computed(() => media.value.filter((f) => f.local === 'none' && selected.value.has(f.id)))
const eligible = computed(() => visible.value.filter((f) => f.local === 'none').map((f) => f.id))
const hidden = computed(() => picked.value.length - eligible.value.filter((id) => selected.value.has(id)).length)
const tags = ref<string[]>([])
const clearable = computed(() => q.value || chatId.value || filter.value !== 'all' || tags.value.length > 0)
function hasTag(tag: string) {
  return tags.value.some((t) => t.toLowerCase() === tag.toLowerCase())
}
function toggleTag(tag: string) {
  tags.value = hasTag(tag)
    ? tags.value.filter((t) => t.toLowerCase() !== tag.toLowerCase())
    : [...tags.value, tag]
}
const localNames = {
  saved: '已保存',
  queued: '下载队列中',
  missing: '文件缺失',
  none: '未下载',
  invalid: '校验异常',
  offline: '路径无法访问',
}
let version = 0,
  timer: ReturnType<typeof setTimeout>
async function load() {
  const n = ++version
  try {
    const result = await api<Results>('library', {
      q: q.value.trim(),
      tags: tags.value,
      chatId: chatId.value,
      filter: filter.value,
      limit,
      offset: offset.value,
    })
    if (n !== version) return
    if (offset.value && offset.value >= result.total) {
      offset.value = 0
      await load()
      return
    }
    data.value = result
    if (!opened.value) error.value = ''
  } catch (err) {
    if (n === version) error.value = message(err)
  }
}
watch(
  route,
  (next) => {
    if (next.page === 'library' && next.scan) {
      scan.value = next.scan
      importing.value = true
    }
  },
  { immediate: true },
)
watch([q, chatId, filter, tags], () => {
  ++version
  clearTimeout(timer)
  offset.value = 0
  timer = setTimeout(() => void load(), 220)
})
watch(types, () => {
  fileOffset.value = 0
}, { deep: true })
onUnmounted(() => clearTimeout(timer))
usePoll(
  'library',
  async () => {
    if (!busy.value && !opened.value && !importing.value) await load()
  },
  12000,
)
function clear() {
  tags.value = []
  filter.value = 'all'
  q.value = ''
  chatId.value = ''
}
function close() {
  if (unresolved.value) return
  opened.value = undefined
  selection.value = []
  types.value = { main: [], comment: [] }
  fileOffset.value = 0
  error.value = ''
}
function open(p: LibraryPost) {
  void run(async () => {
    const detail = await api<Detail>('libraryPost', { id: p.id })
    if (route.value.page === 'library') opened.value = detail
  })
}
async function update(reset = false) {
  if (!opened.value) return
  const refreshed = await api<Detail>('syncPost', { id: opened.value.id, reset })
  const remaining = unchangedSelection(selection.value, opened.value.media, refreshed.media)
  if (remaining.length !== selection.value.length) toast('部分文件或本地状态已变化，请重新选择。')
  opened.value = refreshed
  selection.value = remaining
  if (fileOffset.value >= visible.value.length) fileOffset.value = 0
  await load()
}
function act(op: 'forget' | 'seen' | 'locate' | 'verify', id: string) {
  void run(async () => {
    if (
      op === 'forget' &&
      !(await confirmAction(
        '移出资源库？',
        '只移出本地索引。已下载的文件、订阅和 Telegram 主帖均会保留。',
        '移出资源库',
      ))
    )
      return
    const result = await api<{ valid?: boolean }>(op, { id })
    if (op === 'forget') close()
    if ((op === 'seen' || op === 'verify') && opened.value)
      opened.value = await api<Detail>('libraryPost', { id: opened.value.id })
    if (op === 'verify') toast(result.valid ? '文件校验通过' : '此文件未通过校验，请核对本地位置。')
    await load()
  })
}
function jump(to: 'sub' | 'task', f?: LocalMedia) {
  const post = opened.value
  close()
  if (to === 'sub') navigate({ page: 'editor', post })
  else navigate({ page: 'task', id: f?.taskId })
}
function queue(files: LocalMedia[], repair = false, hiddenSelected = 0) {
  if (!files.length || !opened.value) return
  const p = opened.value,
    { dup, dir } = status.value!.prefs
  void run(async () => {
    const size = files.reduce((acc, f) => acc + f.size, 0)
    const d = await api<DirectoryCheck>('checkDir', { dir, dup, repair, media: files })
    const detail =
      files.length +
      ' 个文件，合计 ' +
      bytes(size) +
      '。保存到 ' +
      dir +
      '，可用 ' +
      bytes(d.freeBytes) +
      '。' +
      (repair ? '仅对所选文件忽略历史跳过，同名文件另存。' : dupNames[dup] + '。') +
      downloadEstimate(d) +
      (hiddenSelected ? '含筛选后隐藏的 ' + hiddenSelected + ' 项。' : '')
    if (!(await confirmAction(repair ? '补下载缺失或异常文件？' : '确认下载所选文件？', detail, '加入队列')))
      return
    await create<Task>(
      'create',
      { title: p.title, source: p.channelTitle, dir, dup, repair, media: files },
      (task) => {
        close()
        navigate({ page: 'task', id: task.id })
      },
    )
  })
}
</script>
<template>
  <section>
    <header>
      <div>
        <h1>资源库</h1>
        <p>已收录的主帖和评论。收录不会自动下载文件。</p>
      </div>
      <button v-if="data?.total || clearable" class="primary" @click="importing = true">
        <Icon name="plus" />收录频道或主帖
      </button>
    </header>
    <div class="toolbar" v-if="data?.total || clearable">
      <div class="tabs">
        <button
          v-for="(name, key) in tabs"
          :key="key"
          :class="{ on: filter === key }"
          :aria-pressed="filter === key"
          @click="filter = key"
        >
          {{ name }}
        </button>
      </div>
      <div class="actions">
        <label class="compact-select"
          ><select v-model="chatId" aria-label="按频道筛选">
            <option value="">全部频道</option>
            <option v-for="c in data?.channels" :key="c.id" :value="c.id">{{ c.title }}</option>
          </select></label
        >
        <label class="search"
          ><Icon name="search" /><input
            type="search"
            aria-label="搜索收录内容"
            placeholder="搜索主帖、标签或频道"
            v-model="q"
        /></label>
        <button class="ghost" v-if="clearable" @click="clear">清除筛选</button>
        <button class="ghost" @click="grid = !grid">{{ grid ? '列表' : '卡片' }}</button>
      </div>
    </div>
    <div v-if="tags.length" class="actions banner" aria-label="已选标签">
      <small>同时包含</small>
      <button v-for="tag in tags" :key="tag" class="break" :aria-label="'移除标签 ' + tag" @click="toggleTag(tag)">
        {{ tag }} <Icon name="x" />
      </button>
    </div>
    <p v-if="error && !opened" class="alert banner" role="alert">
      {{ error }}<button @click="run(load)">重试</button>
    </p>
    <div class="empty stack" v-if="!data?.items.length">
      <template v-if="data && !clearable">
        <span class="hero"><Icon name="library" /></span>
        <h2>收录常看的主帖</h2>
        <p>可以从自己管理的频道挑选主帖。只想下载时，直接粘贴链接即可。</p>
        <div class="actions center">
          <small>默认保存到 {{ status?.prefs.dir }}</small
          ><button class="link" @click="navigate({ page: 'settings' })">更改目录</button>
        </div>
        <div class="actions center">
          <button class="primary" @click="navigate({ page: 'editor', once: true })">粘贴链接下载</button
          ><button @click="importing = true">导入我的频道</button
          ><button @click="navigate({ page: 'editor' })">创建订阅</button>
        </div>
      </template>
      <template v-else-if="data"
        ><h3>当前条件没有匹配结果</h3>
        <button class="link" @click="clear">清除全部筛选</button></template
      >
      <p v-else role="status">{{ error ? '读取未完成' : '正在读取资源库…' }}</p>
    </div>
    <div v-else :class="grid ? 'library' : 'list'">
      <article v-for="p in data.items" :key="p.id" class="box pad stack">
        <div class="spread">
          <small class="ellipsis">{{ p.channelTitle }}</small
          ><span v-if="p.unseen" class="status active">新增 {{ p.unseen }}</span>
        </div>
        <div class="row">
          <Thumb
            v-if="p.main[0]"
            :media="p.main[0]"
            :key="p.main[0].id + p.main[0].uniqueId + p.main[0].remoteId"
          />
          <span v-else class="tile"><Icon name="file" /></span>
          <div class="grow">
            <h3 class="clamp">{{ p.title }}</h3>
            <small>{{ p.date ? stamp(p.date) : '发布时间未知' }}</small>
          </div>
        </div>
        <div v-if="p.tags?.length" class="actions">
          <button v-for="tag in p.tags.slice(0, 4)" :key="tag" class="link break" :aria-pressed="hasTag(tag)" @click="toggleTag(tag)">{{ tag }}</button>
          <details v-if="p.tags.length > 4">
            <summary>另有 {{ p.tags.length - 4 }} 个标签</summary>
            <div class="actions">
              <button v-for="tag in p.tags.slice(4)" :key="tag" class="link break" :aria-pressed="hasTag(tag)" @click="toggleTag(tag)">{{ tag }}</button>
            </div>
          </details>
        </div>
        <p>已收录 {{ p.files }} 项 · 本地已保存 {{ p.saved }} 项</p>
        <div class="spread">
          <button :disabled="busy" @click="open(p)">查看文件</button
          ><button class="link" @click="navigate({ page: 'editor', post: p })">跟踪此帖</button>
        </div>
      </article>
    </div>
    <Pager
      :offset="offset"
      :total="data?.total ?? 0"
      :limit="limit"
      @select="
        (n) => {
          offset = n
          void load()
        }
      "
    />
    <ImportPosts
      v-if="importing"
      :scan="scan"
      @close="
        importing = false;
        scan = undefined
      "
      @added="load"
    />
    <Modal v-if="opened" :title="opened.title" :busy="busy || unresolved" wide @close="close">
      <div class="spread">
        <p>{{ opened.channelTitle }} · {{ opened.date ? stamp(opened.date) : '发布时间未知' }}</p>
        <div class="actions">
          <button class="link" :disabled="busy || unresolved" @click="jump('sub')">跟踪此帖</button>
          <button v-if="opened.unseen" :disabled="busy || unresolved" @click="act('seen', opened.id)">
            标为已查看
          </button>
        </div>
      </div>
      <details v-if="opened.text">
        <summary>主帖正文</summary>
        <p class="multiline">{{ opened.text }}</p>
      </details>
      <div class="actions">
        <button :disabled="busy || unresolved" @click="run(() => update(opened!.done))">
          <Icon name="refresh" />{{
            busy ? '正在核对…' : opened.done ? '检查更新' : opened.cursor ? '继续读取评论' : '读取评论'
          }}
        </button>
        <small>已收录 {{ opened.media.length }} 项 · {{ opened.done ? '已读到末尾' : '评论尚未读全' }}</small>
      </div>
      <template v-for="zone in zones" :key="zone">
        <fieldset v-if="media.some((f) => f.zone === zone)" :disabled="busy || unresolved">
          <legend>{{ labels[zone] }}类型 · 可多选</legend>
          <div class="chips">
            <button class="link" :aria-pressed="!types[zone].length" @click="types[zone] = []">
              {{ types[zone].length ? '清除筛选' : '全部' }}
            </button>
            <label v-for="(name, kind) in mediaKinds" :key="kind">
              <input type="checkbox" v-model="types[zone]" :value="kind" />{{ name }}
            </label>
          </div>
        </fieldset>
      </template>
      <div class="actions">
        <button class="link" :disabled="busy || unresolved || !eligible.length" @click="selection = checkedKeys(selection, eligible, true)">
          选择当前未下载
        </button>
        <button class="link" v-if="selection.length" :disabled="busy || unresolved" @click="selection = []">取消选择</button>
      </div>
      <div class="info actions" v-if="hidden" role="status">
        已选文件中有 {{ hidden }} 项被筛选隐藏，下载时仍会包含。
        <button class="link" :disabled="busy || unresolved" @click="selection = eligible.filter((id) => selected.has(id))">取消隐藏项的勾选</button>
      </div>
      <p v-if="opened.warning" class="alert">{{ opened.warning }}</p>
      <p v-if="!visible.length">已收录的范围中没有匹配文件。</p>
      <template v-for="zone in zones" :key="zone">
        <h3 v-if="visible.slice(fileOffset, fileOffset + limit).some((f) => f.zone === zone)">
          {{ labels[zone] }}
        </h3>
        <div
          class="spread line"
          v-for="f in visible.slice(fileOffset, fileOffset + limit).filter((x) => x.zone === zone)"
          :key="f.id"
        >
          <div class="row grow">
            <input
              type="checkbox"
              v-if="f.local === 'none'"
              :disabled="busy || unresolved"
              :value="f.id"
              :aria-label="'选择 ' + f.name"
              v-model="selection"
            />
            <Thumb :media="f" :key="f.id + f.uniqueId + f.remoteId" />
            <div class="grow break">
              <span class="status active" v-if="f.unseen">新增</span> <strong>{{ f.name }}</strong>
              <div class="sub">
                {{ bytes(f.size) }} · <span :class="stateColor(f.local)">{{ localNames[f.local] }}</span>
              </div>
              <small>{{ f.path }}</small>
            </div>
          </div>
          <div class="actions" v-if="!unresolved">
            <template v-if="f.local === 'saved'"
              ><button :disabled="busy" @click="act('locate', f.id)">查看位置</button
              ><button :disabled="busy" class="link" @click="act('verify', f.id)">校验</button></template
            >
            <button v-else-if="f.local === 'queued'" :disabled="busy" @click="jump('task', f)">
              查看任务
            </button>
            <button v-else-if="f.local === 'offline'" :disabled="busy" @click="act('verify', f.id)">
              检查路径
            </button>
            <button v-else :disabled="busy" @click="queue([f], f.local !== 'none')">
              {{ f.local === 'none' ? '下载' : '补下载' }}
            </button>
          </div>
        </div>
      </template>
      <Pager :limit="limit" :offset="fileOffset" :total="visible.length" @select="fileOffset = $event" />
      <details>
        <summary>更多操作</summary>
        <div class="actions">
          <a v-if="postLink(opened)" :href="postLink(opened)" target="_blank" rel="noreferrer">打开原帖</a>
          <button :disabled="busy || unresolved" @click="run(() => update(true))">从头核对</button>
          <button class="danger" :disabled="busy || unresolved" @click="act('forget', opened.id)">
            移出资源库
          </button>
        </div>
      </details>
      <p v-if="error" role="alert" class="alert">{{ error }}</p>
      <template #actions>
        <button class="primary" v-if="unresolved" :disabled="busy" @click="run(lookup)">查询创建结果</button>
        <button class="primary" v-else :disabled="busy || !picked.length" @click="queue(picked, false, hidden)">
          下载所选 {{ picked.length }} 项
        </button>
      </template>
    </Modal>
  </section>
</template>
