<script setup lang="ts">
import { computed, nextTick, onUnmounted, provide, ref, shallowRef, watch } from 'vue'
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
import { displaySetting } from './appearance'
import Icon from './Icon.vue'
import Modal from './Modal.vue'
import Pager from './Pager.vue'
import { cover, useGallery, visibleCovers } from './gallery'
import MediaPicture from './MediaPicture.vue'
import MediaViewer from './MediaViewer.vue'
import TelegramLink from './TelegramLink.vue'
import ImportPosts from './ImportPosts.vue'
import ImportDrafts from './ImportDrafts.vue'

const api = useWorkspaceApi()
const chatId = defineModel<string>('channel', { required: true })
const emit = defineEmits<{ channels: [channels: Channel[]] }>()
provide(visibleCovers, new Map())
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
const filter = ref<'all' | 'new'>('all'), q = ref('')
const searchBox = ref<HTMLInputElement>()
const advanced = ref(false)
const selectedChannel = computed(() => data.value?.channels.find(c => c.id === chatId.value))
const categories = ['', 'photo', 'video', 'audio', 'document', 'other'] as const
const selectedKind = ref<Kind | ''>('')
const order = ref('newest')
const galleryTop = ref<HTMLElement>()
const view = displaySetting('library-view', ['grid', 'tiles', 'list'])
const modes = { grid: '卡片', tiles: '大图', list: '列表' } as const
function coverLabel(post: LibraryPost) {
  const kind = cover(post)?.kind
  return post.files === 1 && kind ? mediaKinds[kind] : post.files + ' 项'
}
const offset = ref(0), limit = 24
const fileOffset = ref(0)
const { slide, current, moving, issue, closeViewer, showFile, showCover, canMove, move } =
  useGallery(readDetail, fetchPage, limit)
const zones = ['main', 'comment'] as const
const labels = { all: '全部', main: '主帖附件', comment: '评论区媒体' }
const area = ref<keyof typeof labels>('all')
const kindFilter = ref<Kind | ''>('')
const media = computed(() => opened.value?.media.filter((f) => f.zone !== 'bot') ?? [])
const kinds = computed(() => new Set(media.value.map((f) => f.kind)))
const bothZones = computed(() => zones.every((z) => media.value.some((f) => f.zone === z)))
const longCaption = computed(() => {
  const text = opened.value?.text ?? ''
  return text.length > 140 || text.split('\n').length > 3
})
const visible = computed(() => media.value.filter((f) =>
  (area.value === 'all' || area.value === f.zone) && (!kindFilter.value || kindFilter.value === f.kind),
))
const page = computed(() => visible.value.slice(fileOffset.value, fileOffset.value + limit))
const tags = ref<string[]>([])
const clearable = computed(() => q.value || chatId.value || selectedKind.value ||
  filter.value !== 'all' || tags.value.length > 0)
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
function fetchPage(start: number) {
  return api<Results>('library', {
    browseOnly: true, q: q.value.trim(), tags: tags.value, chatId: chatId.value,
    filter: filter.value, kind: selectedKind.value, sort: order.value, limit, offset: start,
  })
}
async function load() {
  const n = ++version
  try {
    const result = await fetchPage(offset.value)
    if (n !== version) return
    if (offset.value && offset.value >= result.total) {
      offset.value = 0
      await load()
      return
    }
    data.value = result
    emit('channels', result.channels)
    if (!opened.value) error.value = ''
  } catch (err) {
    if (n === version) error.value = message(err)
  }
}
function resumeImport(saved: Scan) {
  scan.value = saved
  importing.value = true
}
watch([q, chatId, filter, tags, selectedKind, order], () => {
  ++version
  clearTimeout(timer)
  offset.value = 0
  timer = setTimeout(() => void load(), 220)
})
watch([area, kindFilter], () => {
  fileOffset.value = 0
})
function focusSearch(event: KeyboardEvent) {
  if (event.key !== '/' || event.ctrlKey || event.metaKey || event.altKey || event.isComposing ||
      !searchBox.value || route.value.page !== 'library' || document.querySelector('dialog[open]') ||
      (event.target instanceof HTMLElement && (event.target.isContentEditable || event.target.matches('input, textarea, select')))) return
  event.preventDefault()
  searchBox.value.focus()
  searchBox.value.select()
}
document.addEventListener('keydown', focusSearch)
onUnmounted(() => {
  clearTimeout(timer)
  document.removeEventListener('keydown', focusSearch)
})
usePoll(
  'library',
  async () => {
    if (!busy.value && !slide.value && !opened.value && !importing.value) await load()
  },
  12000,
)
function clear() {
  tags.value = []
  selectedKind.value = ''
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
function open(p: LibraryPost, preview = false) {
  void run(async () => {
    const detail = await readDetail(p.id)
    if (route.value.page !== 'library' || importing.value) return
    const file = preview && cover(p)
    if (file && data.value && showCover(detail, file, {
      results: data.value, offset: offset.value, kind: selectedKind.value, query: q.value,
    })) return
    showDetails(detail)
    if (detail.sourceStatus !== p.sourceStatus) await load()
  })
}
function showDetails(detail: Detail) {
  closeViewer()
  opened.value = detail
  kindFilter.value = selectedKind.value && kinds.value.has(selectedKind.value) && kinds.value.size > 1
    ? selectedKind.value : ''
}
async function selectPage(n: number) {
  offset.value = n
  await load()
  await nextTick()
  galleryTop.value?.scrollIntoView({ block: 'start' })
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
  <section ref="galleryTop" class="collection">
    <header class="library-header">
      <div class="row heading">
        <h1>资源库</h1>
        <span v-if="data?.total || clearable" class="result-count" aria-live="polite">{{ data?.total ?? 0 }} 帖</span>
      </div>
      <label v-if="data?.total || clearable" class="query" role="search">
        <Icon name="search" />
        <input ref="searchBox" type="search" aria-label="搜索收录内容" aria-keyshortcuts="/"
          placeholder="搜索主帖、文件名、标签或频道" v-model="q" />
        <kbd v-if="!q" aria-hidden="true">/</kbd>
      </label>
      <div class="actions head-actions">
        <ImportDrafts v-if="!importing" @resume="resumeImport" />
        <button v-if="data?.total || clearable" class="primary" @click="importing = true">
          <Icon name="plus" />预览频道或主帖
        </button>
      </div>
    </header>
    <div class="library-tools" v-if="data?.total || clearable">
      <div class="tool-row">
        <div class="categories" role="group" aria-label="筛选媒体类型">
          <button v-for="key in categories" :key="key" :aria-pressed="selectedKind === key" @click="selectedKind = key">
            <Icon v-if="key" :name="key" />{{ key ? mediaKinds[key] : '全部' }}
          </button>
        </div>
        <label class="picker kind-picker">
          <select v-model="selectedKind" aria-label="按媒体类型筛选">
            <option value="">全部媒体</option>
            <option v-for="(name, key) in mediaKinds" :key="key" :value="key">{{ name }}</option>
          </select>
          <Icon name="chevron" />
        </label>
        <button class="filter-toggle" :aria-expanded="advanced" aria-controls="library-filters"
          @click="advanced = !advanced"><Icon name="filter" />筛选</button>
        <label class="picker ordering">
          <Icon name="sort" />
          <select v-model="order" aria-label="排序方式">
            <option value="newest">最新发布</option>
            <option value="oldest">最早发布</option>
            <option value="most">媒体最多</option>
          </select>
          <Icon name="chevron" />
        </label>
        <div class="views" role="group" aria-label="显示方式">
          <button v-for="(name,key) in modes" :key="key" :aria-label="name" :title="name"
            :aria-pressed="view === key" @click="view = key"><Icon :name="key" /></button>
        </div>
      </div>
      <div class="advanced" id="library-filters" v-show="advanced">
        <label class="channels">频道
          <select v-model="chatId" aria-label="按频道筛选">
            <option value="">全部频道</option>
            <option v-for="c in data?.channels" :key="c.id" :value="c.id">{{ c.title }}</option>
          </select>
        </label>
        <label class="choice unseen" title="按已收录的主帖附件和评论区媒体筛选，不会联网检查更新">
          <input type="checkbox" v-model="filter" true-value="new" false-value="all" />
          只看有新增媒体的帖子
        </label>
        <button class="link" @click="advanced = false">收起筛选</button>
      </div>
    </div>
    <div v-if="data?.deletedCount" class="actions banner">
      <button class="danger" :disabled="busy" @click="forgetDeleted">一键移除已删除主帖（{{ data.deletedCount }}）</button>
    </div>
    <div v-if="clearable" class="actions banner filters" aria-label="当前筛选">
      <button v-if="chatId && !advanced" @click="chatId = ''"><span class="ellipsis">{{ selectedChannel?.title || chatId }}</span><Icon name="x" /></button>
      <button v-if="filter === 'new' && !advanced" @click="filter = 'all'">有新增媒体 <Icon name="x" /></button>
      <small v-if="filter === 'new' && data?.total">在帖子详情点「检查更新」后，新发现的主帖附件和评论区媒体会计入新增。标为已查看后，该帖会从此列表隐藏。</small>
      <small v-if="tags.length">同时包含</small>
      <button v-for="tag in tags" :key="tag" class="break" :aria-label="'移除标签 ' + tag" @click="toggleTag(tag)">
        {{ tag }} <Icon name="x" />
      </button>
      <button class="link" @click="clear">清除筛选</button>
    </div>
    <p v-if="error && !opened" class="alert banner" role="alert">
      {{ error }}<button @click="run(load)">刷新列表</button>
    </p>
    <div class="empty stack" v-if="!data?.items.length">
      <template v-if="data && !clearable">
        <div class="empty-art" aria-hidden="true"><span><Icon name="video" /></span><span><Icon name="photo" /></span></div>
        <div>
          <h2>暂无收录的主帖</h2>
          <p>选择你管理的频道，或粘贴一条主帖链接，即可预览整个频道。</p>
        </div>
        <button class="primary collect" @click="importing = true"><Icon name="search" />预览频道或主帖</button>
      </template>
      <template v-else-if="data && filter === 'new'">
        <h3>当前范围内没有待查看的新增媒体</h3>
        <p>此筛选只查看已有记录。要查找新增附件或评论区媒体，请在帖子详情中读完评论，再点「检查更新」。</p>
        <button class="link" @click="filter = 'all'">取消新增媒体筛选</button>
      </template>
      <template v-else-if="data"
        ><h3>当前条件没有匹配结果</h3>
        <button class="link" @click="clear">清除全部筛选</button></template
      >
      <p v-else role="status">{{ error ? '读取未完成' : '正在读取资源库…' }}</p>
    </div>
    <div v-else class="library" :class="{ rows: view === 'list', enlarged: view === 'tiles' }">
      <article v-for="p in data.items" :key="p.id" class="post">
        <button class="cover" :aria-label="'预览 ' + p.title" :aria-busy="busy"
          :title="cover(p) ? '预览媒体' : '查看已收录内容'" @click="open(p, true)">
          <MediaPicture :media="cover(p)" :placeholder="p.sourceStatus === 'deleted' ? '已保留收录内容' : undefined" />
          <span v-if="p.sourceStatus === 'deleted'" class="flag removed">原帖已删除</span>
          <span v-else-if="p.sourceStatus === 'unavailable'" class="flag unavailable">暂时不可访问</span>
          <span v-else-if="p.unseen" class="flag">新增 {{ p.unseen }} 项媒体</span>
          <span v-if="p.files" class="media-count">
            <Icon :name="p.files > 1 ? 'layers' : cover(p)?.kind ?? 'file'" />
            {{ coverLabel(p) }}
          </span>
          <span v-if="cover(p)?.kind === 'video' && p.files > 1" class="video-mark"><Icon name="video" />视频</span>
        </button>
        <div class="post-info">
          <div class="caption">
            <div class="grow">
              <h3>
                <button class="post-title" aria-label="查看详情" :aria-description="p.title" :title="p.title + ' · 查看详情'" @click="open(p)">
                  <span class="ellipsis">{{ p.title }}</span>
                </button>
              </h3>
              <small class="byline">
                <span class="ellipsis">{{ p.channelTitle }}</span>
                <span>{{ p.date ? stamp(p.date) : '发布时间未知' }}</span>
              </small>
            </div>
            <TelegramLink :post="p" compact />
          </div>
          <div v-if="p.tags?.length" class="post-tags">
            <button v-for="tag in p.tags.slice(0, 3)" :key="tag" class="link break" :aria-pressed="hasTag(tag)" @click="toggleTag(tag)">{{ tag }}</button>
            <details v-if="p.tags.length > 3">
              <summary>另有 {{ p.tags.length - 3 }} 个标签</summary>
              <div class="actions">
                <button v-for="tag in p.tags.slice(3)" :key="tag" class="link break" :aria-pressed="hasTag(tag)" @click="toggleTag(tag)">{{ tag }}</button>
              </div>
            </details>
          </div>
        </div>
      </article>
    </div>
    <Pager
      :offset="offset"
      :total="data?.total ?? 0"
      :limit="limit"
      @select="selectPage"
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
    <Modal v-if="opened" class="library-detail" :title="opened.title" :busy="busy" wide header-close-only @close="close">
      <div class="spread post-actions">
        <div class="grow">
          <strong>{{ opened.channelTitle }}</strong>
          <p class="sub">
            {{ opened.date ? stamp(opened.date) : '发布时间未知' }} · {{ media.length }} 项媒体
            <template v-if="!deleted"> · {{ opened.done ? '评论已读完' : '还有评论未读取' }}</template>
          </p>
        </div>
        <div v-if="!deleted || opened.unseen" class="actions">
          <button v-if="opened.unseen" class="link" :disabled="busy" @click="act('seen', opened.id)">
            将本帖新增的 {{ opened.unseen }} 项标为已查看
          </button>
          <button v-if="!deleted" :disabled="busy" @click="run(update)">
            <Icon name="refresh" />{{ updateLabel }}
          </button>
          <TelegramLink :post="opened" />
        </div>
      </div>
      <p v-if="deleted" class="sub"><span class="status bad">原帖已删除</span> · 以下为之前收录的内容。</p>
      <p v-else-if="unavailable" class="sub"><span class="status warn">暂时不可访问</span> · 已保留收录记录，可稍后重新检查。</p>
      <details v-if="longCaption">
        <summary>主帖正文</summary>
        <p class="multiline post-body">{{ opened.text }}</p>
      </details>
      <p v-else-if="opened.text && opened.text !== opened.title" class="multiline post-body">{{ opened.text }}</p>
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
      <div v-if="page.length" class="media-grid">
          <div class="line media-row" v-for="f in page" :key="f.id">
            <button v-if="!deleted && !f.sourceDeleted" class="cover" :aria-label="'预览 ' + f.name"
              :disabled="busy" @click="showFile(opened, visible, f)">
              <MediaPicture :media="f" />
              <span v-if="f.unseen" class="flag">新增</span>
              <span class="media-count"><Icon :name="f.kind" />{{ mediaKinds[f.kind] }}</span>
            </button>
            <div class="caption">
              <div class="grow">
                <strong class="file-title ellipsis" :title="f.name">{{ f.name }}</strong>
                <div class="sub">{{ f.zone === 'comment' ? '评论区' : '主帖' }} · {{ bytes(f.size) }}<template v-if="!deleted && f.sourceDeleted"> · 原媒体已删除</template></div>
              </div>
              <TelegramLink :post="opened" :media="f" compact />
            </div>
          </div>
      </div>
      <Pager :limit="limit" :offset="fileOffset" :total="visible.length" @select="fileOffset = $event" />
      <details>
        <summary>更多操作</summary>
        <div class="actions">
          <button v-if="!deleted && !unavailable && opened.cursor && !opened.done" :disabled="busy" @click="run(() => update(true))">从头核对</button>
          <button class="danger" :disabled="busy" @click="act('forget', opened.id)">移出资源库</button>
        </div>
      </details>
    </Modal>
    <MediaViewer v-if="slide && current" :post="slide.post" :media="current" :index="slide.index"
      :count="slide.items.length" :from-cover="!!slide.batch" :previous="canMove(-1)" :next="canMove(1)"
      :moving="moving" :issue="issue" @move="move" @close="closeViewer" @details="showDetails(slide.post)" />
  </section>
</template>

<style scoped>
.collection {
  container: collection / inline-size;
  scroll-margin-top: 24px;
  --scrim: rgb(10 16 28 / 72%);
  --removed: #a42732;
  --unavailable: #884509;
}
.library-header {
  gap: 16px;
  flex-wrap: wrap;
  align-items: center;
  margin-bottom: 24px;
}
.heading { margin-right: auto; }
.result-count {
  background: color-mix(in srgb, var(--line) 60%, transparent);
  font-size: .8125rem;
  font-weight: 550;
  padding: 3px 10px;
  border-radius: 20px;
  color: var(--muted);
  white-space: nowrap;
}
.head-actions { gap: 16px; margin-left: auto; justify-content: end; }
.query, .picker {
  position: relative;
  display: flex;
  align-items: center;
  color: var(--muted);
}
.query { flex: 1 1 240px; max-width: min(48%, 660px); }
.query input[type=search] {
  padding: 0 44px;
  min-height: 46px;
  font-size: .90625rem;
  border-radius: 14px;
  border-color: var(--line);
  background: var(--surface);
  box-shadow: var(--shade);
}
.query input:focus { border-color: var(--blue); padding-right: 12px; }
.query svg, .query kbd, .picker svg { position: absolute; pointer-events: none; }
.query svg { left: 15px; width: 19px; height: 19px; }
.query:focus-within svg { color: var(--blue); }
.query:focus-within kbd { display: none; }
.query kbd {
  right: 12px;
  font: 13px/22px system-ui;
  text-align: center;
  border-radius: 6px;
  background: var(--canvas);
  border: 1px solid var(--line);
  width: 23px;
}
.library-tools { margin-bottom: 18px; }
.tool-row, .categories, .views, .advanced, .channels { display: flex; align-items: center; }
.tool-row { gap: 10px; flex-wrap: wrap; }
.categories { margin-right: auto; gap: 4px; flex-wrap: wrap; }
.categories button, .filter-toggle, .picker select, .views button {
  color: var(--muted);
  border: 0;
  min-height: 44px;
  background: transparent;
  font-size: .875rem;
  font-weight: 540;
  border-radius: 11px;
  padding: 0 13px;
  gap: 7px;
}
.categories button:first-child { padding-inline: 19px; }
.categories svg { width: 17px; height: 17px; }
.categories button:hover, .filter-toggle:hover, .picker select:hover { background: var(--surface); color: var(--ink); }
.categories button[aria-pressed=true] {
  color: var(--surface);
  background: var(--ink);
  box-shadow: var(--lift);
  font-weight: 600;
}
.picker select {
  color: var(--ink);
  padding: 0 29px 0 11px;
  appearance: none;
  width: auto;
}
.ordering select { padding-left: 35px; }
.picker svg:first-child { left: 10px; }
.picker svg:last-child { width: 14px; right: 9px; stroke-width: 2.2; }
.kind-picker { display: none; }
.filter-toggle { color: var(--ink); }
.filter-toggle[aria-expanded=true], .filters button:not(.link) {
  background: var(--tint);
  color: var(--blue);
}
.views {
  border-radius: 13px;
  background: color-mix(in srgb, var(--soft) 66%, var(--line));
  padding: 3px;
}
.views button { width: 44px; border-radius: 10px; padding: 0; }
.views button:hover { color: var(--ink); }
.views [aria-pressed=true] { background: var(--surface); box-shadow: var(--lift); color: var(--blue); }
.advanced {
  flex-wrap: wrap;
  gap: 10px 24px;
  margin-top: 14px;
  padding: 12px 18px;
  border: 1px solid var(--line);
  border-radius: var(--rad);
  background: var(--surface);
  box-shadow: var(--shade);
}
.channels { gap: 12px; white-space: nowrap; max-width: 100%; }
.channels select { width: 240px; min-width: 0; text-overflow: ellipsis; }
.advanced .link { margin-left: auto; }
.unseen { min-height: 44px; font-size: .875rem; }
.unseen:has(:checked) { color: var(--blue); }
.filters { margin-top: -8px; }
.filters button:not(.link) { max-width: 100%; border: 0; white-space: normal; }
.filters svg { width: 15px; }
.library, .media-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(min(100%, 266px), 1fr));
  gap: 22px 20px;
}
.library.enlarged { grid-template-columns: repeat(auto-fill, minmax(min(100%, 390px), 1fr)); }
.enlarged .cover { aspect-ratio: 4 / 3; }
.post {
  display: flex;
  flex-direction: column;
  background: var(--surface);
  border-radius: var(--rad);
  box-shadow: var(--shade), 0 0 0 1px color-mix(in srgb, var(--line) 70%, transparent);
  transition: box-shadow var(--quick);
}
.post:hover, .post:focus-within { box-shadow: var(--lift), 0 0 0 1px var(--control-line); }
.cover {
  position: relative;
  display: block;
  padding: 0;
  width: 100%;
  aspect-ratio: 3 / 2;
  border: 0;
  overflow: hidden;
  border-radius: var(--rad) var(--rad) 0 0;
  background: var(--soft);
  color: white;
  cursor: zoom-in;
}
.cover .picture { position: absolute; inset: 0; }
.cover::after {
  content: "";
  position: absolute;
  inset: 0;
  border-radius: inherit;
  box-shadow: inset 0 0 0 1px rgb(21 34 57 / 7%);
  pointer-events: none;
}
@media (prefers-reduced-motion: no-preference) and (hover:hover) {
  .cover :deep(img) { transition: transform .28s ease-out; }
  .cover:hover :deep(img) { transform: scale(1.035); }
}
.flag, .media-count, .video-mark {
  position: absolute;
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: 12px;
  font-weight: 600;
  line-height: 1.4;
  padding: 5px 9px;
  border-radius: 8px;
  background: var(--scrim);
  color: white;
  backdrop-filter: blur(9px);
}
.flag { top: 12px; left: 12px; background: var(--primary); }
.flag.removed { background: var(--removed); }
.flag.unavailable { background: var(--unavailable); }
.media-count { right: 12px; bottom: 12px; }
.video-mark { bottom: 12px; left: 12px; }
.cover svg { width: 15px; height: 15px; }
.post-info { padding: 8px 14px 14px 16px; }
.caption { display: flex; align-items: center; gap: 8px; }
.post-title {
  display: flex;
  width: 100%;
  min-height: 40px;
  justify-content: flex-start;
  padding: 0;
  font-size: 1rem;
  font-weight: 650;
  border: 0;
  background: none;
}
.post-title:hover { color: var(--blue); }
.caption :deep(.telegram-link) {
  color: var(--blue);
  background: var(--tint);
  border: 5px solid var(--surface);
}
.caption :deep(.telegram-link:hover) { color: var(--on-primary); background: var(--primary); }
.caption :deep(.telegram-link svg) { width: 18px; height: 18px; }
.byline {
  display: flex;
  align-items: center;
  gap: 7px;
  font-size: .8125rem;
}
.byline span:last-child { flex: none; }
.byline span:last-child::before { content: '·'; margin-right: 7px; }
.post-tags {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  margin-top: 10px;
  align-items: center;
  font-size: .8125rem;
}
.post-tags .link, .post-tags summary {
  white-space: normal;
  max-width: 100%;
  font-size: inherit;
  font-weight: 500;
  min-height: 26px;
  padding: 3px 9px;
  border-radius: 7px;
  color: var(--muted);
  background: var(--canvas);
  border: 0;
}
.post-tags .link:hover, .post-tags [aria-pressed=true] {
  background: var(--tint);
  color: var(--blue);
  text-decoration: none;
}
.post-tags [aria-pressed=true] { box-shadow: inset 0 0 0 1px var(--blue); }
.post-tags summary { display: list-item; }
.post-tags details[open] .actions { margin-top: 6px; }
.library.rows { grid-template-columns: 1fr; gap: 12px; }
.rows .post {
  display: grid;
  grid-template-columns: clamp(160px, 17%, 220px) minmax(0, 1fr);
  align-items: center;
  padding: 10px;
  border-radius: 14px;
}
.rows .cover { border-radius: 10px; }
.rows .post-info { padding: 4px 8px 4px 18px; }
.library-detail.wide { width: min(1080px, 94vw); }
.media-grid { gap: 20px 16px; align-items: start; }
.media-row.line { padding: 0; border: 0; margin: 0; }
.file-title { display: block; }
.media-row .caption { margin-top: 8px; }
.media-row .cover { border-radius: 12px; }
.library-detail :deep(.pad) { padding-block: 16px; gap: 14px; }
.library-detail :deep(button) { min-height: 44px; }
.library-detail :deep(header button) { min-width: 44px; }
.library-detail :deep(header) { padding-block: 10px; }
.library-detail :deep(.pad > details > summary) { line-height: 44px; }
.empty { justify-items: center; }
.empty h2 { color: var(--ink); margin-bottom: 6px; }
.empty p { max-width: 38em; }
.empty-art {
  position: relative;
  height: 92px;
  width: 144px;
  margin-bottom: 10px;
}
.empty-art span {
  position: absolute;
  display: grid;
  place-items: center;
  inset: 8px 40px 8px 0;
  background: var(--soft);
  color: var(--muted);
  border: 4px solid var(--surface);
  border-radius: 16px;
  box-shadow: var(--lift);
  transform: rotate(-11deg);
}
.empty-art span:last-child {
  inset: 14px 0 0 40px;
  background: var(--tint);
  color: var(--blue);
  transform: rotate(9deg);
}
.empty-art svg { width: 34px; height: 34px; }
.post-body { color: var(--ink); line-height: 1.7; }
.media-filters, .post-actions { flex-wrap: wrap; }
.post-actions { gap: 8px; }
.post-actions .grow { flex-basis: 240px; }
.post-actions .actions { gap: 16px; }
@container collection (max-width: 925px) {
  .categories button { padding-inline: 11px; }
  .categories svg { display: none; }
}
@container collection (max-width: 780px) {
  .categories { display: none; }
  .kind-picker { display: flex; margin-right: auto; }
  .picker select, .filter-toggle { background: var(--surface); box-shadow: 0 0 0 1px var(--line); }
  .library-header { gap: 12px; margin-bottom: 14px; }
  .query { order: 3; flex: 1 0 100%; max-width: none; }
  .library-tools { margin-bottom: 16px; }
  .head-actions { gap: 6px; }
}
@container collection (max-width: 575px) {
  .library-header .primary { padding-inline: 12px; }
  .tool-row { display: grid; grid-template-columns: minmax(0, 1fr) auto; gap: 8px; }
  .kind-picker { margin-right: 0; }
  .picker select { width: 100%; text-overflow: ellipsis; }
  .ordering { grid-area: 2 / 1; }
  .advanced { gap: 6px; padding: 12px; }
  .channels { width: 100%; }
  .channels select { flex: 1; }
  .library { gap: 18px; }
  .enlarged .cover { aspect-ratio: 1; }
  .rows .post { grid-template-columns: 33% minmax(0, 1fr); }
  .rows .post-info { padding: 0 0 0 10px; }
  .rows .cover { aspect-ratio: 1; }
  .rows .video-mark { display: none; }
  .rows .flag, .rows .media-count { padding: 3px 5px; font-size: 12px; }
  .rows .flag { top: 6px; left: 5px; max-width: calc(100% - 10px); white-space: normal; }
  .rows .media-count { bottom: 6px; right: 6px; }
  .rows .byline { display: block; }
  .rows .byline span { display: block; }
  .rows .byline span:last-child::before { content: none; }
  .rows .cover :deep(.placeholder span) { display: none; }
}
@container collection (max-width: 346px) {
  .result-count { display: none; }
  .ordering select { padding-left: 10px; }
  .ordering svg:first-child { display: none; }
  .query kbd { display: none; }
  .query input[type=search] { padding-right: 8px; }
}
@media (pointer: coarse) {
  .post-title, .post-tags .link, .post-tags summary { min-height: 44px; }
  .query kbd { display: none; }
}
</style>
