<script setup lang="ts">
import { computed, onUnmounted, ref, shallowRef, watch } from 'vue'
import {
  useWorkspaceApi,
  confirmAction,
  message,
  route,
  toast,
  useBusy,
  usePoll,
} from './session'
import type { Channel, Detail, Kind, LibraryPost, Scan } from './models'
import { bytes, mediaKinds, stamp } from './logic'
import Icon from './Icon.vue'
import Modal from './Modal.vue'
import Pager from './Pager.vue'
import Thumb from './Thumb.vue'
import TelegramLink from './TelegramLink.vue'
import ImportPosts from './ImportPosts.vue'

const api = useWorkspaceApi()
const tabs = { all: '全部', new: '有新增' }
interface Results {
  items: LibraryPost[]
  total: number
  channels: Channel[]
  deletedCount: number
  deletedToken: string
}
const data = shallowRef<Results>()
const opened = shallowRef<Detail>(),
  scan = ref<Scan>(),
  importing = ref(false)
const { busy, error, run } = useBusy()
const deleted = computed(() => opened.value?.sourceStatus === 'deleted')
const unavailable = computed(() => opened.value?.sourceStatus === 'unavailable')
const updateLabel = computed(() => {
  if (busy.value) return '正在读取…'
  if (unavailable.value) return '重新检查'
  if (opened.value?.done) return '检查更新'
  return opened.value?.cursor ? '继续读取评论' : '读取评论'
})
const filter = ref<keyof typeof tabs>('all'),
  q = ref(''),
  chatId = ref('')
const grid = ref(true),
  offset = ref(0),
  limit = 24
const fileOffset = ref(0)
const zones = ['main', 'comment'] as const
const labels = { all: '全部', main: '主帖附件', comment: '评论区媒体' }
const area = ref<keyof typeof labels>('all')
const kindFilter = ref<Kind | ''>('')
const media = computed(() => opened.value?.media.filter((f) => f.zone !== 'bot') ?? [])
const kinds = computed(() => new Set(media.value.map((f) => f.kind)))
const bothZones = computed(() => zones.every((z) => media.value.some((f) => f.zone === z)))
const visible = computed(() => media.value.filter((f) =>
  (area.value === 'all' || area.value === f.zone) && (!kindFilter.value || kindFilter.value === f.kind),
))
const page = computed(() => visible.value.slice(fileOffset.value, fileOffset.value + limit))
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
let version = 0,
  timer: ReturnType<typeof setTimeout>
async function load() {
  const n = ++version
  try {
    const result = await api<Results>('library', {
      browseOnly: true,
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
watch([area, kindFilter], () => {
  fileOffset.value = 0
})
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
  opened.value = undefined
  area.value = 'all'
  kindFilter.value = ''
  fileOffset.value = 0
  error.value = ''
}
function readDetail(id: string) {
  return api<Detail>('libraryPost', { id, browseOnly: true })
}
function open(p: LibraryPost) {
  void run(async () => {
    const detail = await readDetail(p.id)
    if (route.value.page === 'library') opened.value = detail
    if (detail.sourceStatus !== p.sourceStatus) await load()
  })
}
async function update(reset = unavailable.value || !!opened.value?.done) {
  const post = opened.value
  if (!post || deleted.value) return
  try {
    opened.value = await api<Detail>('syncPost', { id: post.id, reset, browseOnly: true })
  } catch (err) {
    // Only the server can distinguish an unavailable post from a failed comment read.
    opened.value = await readDetail(post.id).catch(() => post)
    if (!deleted.value) throw err
  } finally {
    await load()
  }
  if (!bothZones.value) area.value = 'all'
  if (kindFilter.value && !kinds.value.has(kindFilter.value)) kindFilter.value = ''
  if (fileOffset.value >= visible.value.length) fileOffset.value = 0
}
function forgetDeleted() {
  void run(async () => {
    if (!data.value?.deletedCount) return
    const { deletedCount, deletedToken } = data.value
    const confirmed = await confirmAction(
      `移除 ${deletedCount} 条已删除主帖？`,
      '范围包括本账号全部频道，不受当前筛选和分页限制。仅移除 Telegram 已确认删除的主帖收录记录，保留暂时不可访问的主帖和所有本地文件。',
      '确认移除',
    )
    if (!confirmed) return
    try {
      const { removed } = await api<{ removed: number }>('forgetDeleted', { deletedToken })
      toast(`已移除 ${removed} 条主帖记录。`)
    } finally {
      await load()
    }
  })
}
function act(op: 'forget' | 'seen', id: string) {
  void run(async () => {
    if (
      op === 'forget' &&
      !(await confirmAction(
        '移出资源库？',
        '仅移除此帖的收录记录，不影响 Telegram 和本地文件。',
        '移出资源库',
      ))
    )
      return
    await api(op, { id })
    if (op === 'forget') close()
    else opened.value = await readDetail(id)
    await load()
  })
}
</script>
<template>
  <section>
    <header>
      <h1>资源库</h1>
      <div v-if="data?.total || clearable" class="actions">
        <button v-if="data?.deletedCount" class="danger" :disabled="busy" @click="forgetDeleted">
          一键移除已删除主帖（{{ data.deletedCount }}）
        </button>
        <button class="primary" @click="importing = true">
          <Icon name="search" />预览频道或主帖
        </button>
      </div>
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
      {{ error }}<button @click="run(load)">刷新列表</button>
    </p>
    <div class="empty stack" v-if="!data?.items.length">
      <template v-if="data && !clearable">
        <span class="hero"><Icon name="library" /></span>
        <div>
          <h2>暂无收录的主帖</h2>
          <p>选择你管理的频道，或粘贴一条主帖链接，即可预览整个频道。</p>
        </div>
        <button class="primary collect" @click="importing = true"><Icon name="search" />预览频道或主帖</button>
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
          <small class="ellipsis">{{ p.channelTitle }}</small>
          <span v-if="p.sourceStatus === 'deleted'" class="status bad">原帖已删除</span>
          <span v-else-if="p.sourceStatus === 'unavailable'" class="status warn">暂时不可访问</span>
          <span v-else-if="p.unseen" class="status active">新增 {{ p.unseen }}</span>
        </div>
        <div class="row">
          <Thumb
            v-if="p.sourceStatus !== 'deleted' && p.main[0] && !p.main[0].sourceDeleted"
            :media="p.main[0]"
            :key="p.main[0].id + p.main[0].uniqueId + p.main[0].remoteId"
          />
          <span v-else class="tile"><Icon name="file" /></span>
          <div class="grow">
            <h3 class="clamp">{{ p.title }}</h3>
            <small>{{ p.date ? stamp(p.date) : '发布时间未知' }} · {{ p.files ? p.files + ' 项媒体' : '暂无媒体' }}</small>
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
        <div class="spread post-actions">
          <TelegramLink :post="p" />
          <button :disabled="busy" @click="open(p)">查看详情</button>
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
    <Modal v-if="opened" :title="opened.title" :busy="busy" wide @close="close">
      <div class="spread post-actions">
        <p class="sub">{{ opened.channelTitle }} · {{ opened.date ? stamp(opened.date) : '发布时间未知' }}</p>
        <TelegramLink :post="opened" />
      </div>
      <p v-if="deleted" class="sub"><span class="status bad">原帖已删除</span> · 以下为之前收录的内容。</p>
      <p v-else-if="unavailable" class="sub"><span class="status warn">暂时不可访问</span> · 已保留收录记录，可稍后重新检查。</p>
      <p v-if="opened.text" class="multiline post-body">{{ opened.text }}</p>
      <div class="spread">
        <div v-if="!deleted || opened.unseen" class="actions">
          <button v-if="!deleted" :disabled="busy" @click="run(update)">
            <Icon name="refresh" />{{ updateLabel }}
          </button>
          <button v-if="opened.unseen" class="link" :disabled="busy" @click="act('seen', opened.id)">
            标为已查看
          </button>
        </div>
        <small>
          {{ media.length }} 项媒体<template v-if="!deleted"> · {{ opened.done ? '评论已读完' : '还有评论未读取' }}</template>
        </small>
      </div>
      <p v-if="!deleted && opened.warning" class="alert">{{ opened.warning }}</p>
      <p v-if="error" role="alert" class="alert">{{ error }}</p>
      <div v-if="bothZones || kinds.size > 1" class="spread media-filters">
        <div v-if="bothZones" class="tabs" role="group" aria-label="按内容位置筛选">
          <button v-for="(name, key) in labels" :key="key" :class="{ on: area === key }"
            :aria-pressed="area === key" @click="area = key">{{ name }}</button>
        </div>
        <label v-if="kinds.size > 1" class="compact-select">
          <select v-model="kindFilter" aria-label="按媒体类型筛选">
            <option value="">全部类型</option>
            <option v-for="kind in kinds" :key="kind" :value="kind">{{ mediaKinds[kind] }}</option>
          </select>
        </label>
      </div>
      <p v-if="media.length && !visible.length" class="sub">没有符合筛选条件的媒体。</p>
      <template v-for="zone in zones" :key="zone">
        <h3 v-if="page.some((f) => f.zone === zone)">{{ labels[zone] }}</h3>
        <div class="row line media-row" v-for="f in page.filter((x) => x.zone === zone)" :key="f.id">
          <span v-if="deleted || f.sourceDeleted" class="tile"><Icon :name="f.kind" /></span>
          <Thumb v-else :media="f" :key="f.id + f.uniqueId + f.remoteId" />
          <div class="grow break">
            <span v-if="f.unseen" class="status active">新增</span> <strong>{{ f.name }}</strong>
            <div class="sub">{{ mediaKinds[f.kind] }} · {{ bytes(f.size) }}<template v-if="!deleted && f.sourceDeleted"> · 原媒体已删除</template></div>
          </div>
          <TelegramLink :post="opened" :media="f" />
        </div>
      </template>
      <Pager :limit="limit" :offset="fileOffset" :total="visible.length" @select="fileOffset = $event" />
      <details>
        <summary>更多操作</summary>
        <div class="actions">
          <button v-if="!deleted && !unavailable && opened.cursor && !opened.done" :disabled="busy" @click="run(() => update(true))">从头核对</button>
          <button class="danger" :disabled="busy" @click="act('forget', opened.id)">移出资源库</button>
        </div>
      </details>
    </Modal>
  </section>
</template>

<style scoped>
.empty h2 {
  color: var(--ink);
  margin-bottom: 6px;
}
.collect {
  justify-self: center;
}
.post-body {
  color: var(--ink);
  line-height: 1.7;
}
.media-filters {
  flex-wrap: wrap;
}
.post-actions {
  gap: 8px;
  flex-wrap: wrap;
}
.post-actions button {
  margin-left: auto;
}
.media-row {
  flex-wrap: wrap;
  row-gap: 2px;
}
.media-row .grow {
  flex-basis: 140px;
}
</style>
