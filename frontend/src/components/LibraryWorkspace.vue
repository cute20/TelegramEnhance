<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from 'vue'
import { api, ApiError } from '../api'
import { coverageLabel, libraryTagTerms, type CatalogItem, type CatalogPage, type CatalogSort, type LibraryChannel, type PostDetail } from '../library'
import { postCardContent } from '../postCardContent'
import AppIcon from './AppIcon.vue'
import LibraryPostDetail from './LibraryPostDetail.vue'
import LibraryPostPreview from './LibraryPostPreview.vue'
import LibraryChannelImport from './LibraryChannelImport.vue'

const props = defineProps<{ authorized: boolean; available: boolean; accountId: string | null; historyPost?: { key: string; account: string } | null }>()
const emit = defineEmits<{ settings: []; accessError: [cause: ApiError]; openPost: [key: string, account: string]; closePost: [userBack: boolean] }>()
const mode = ref<'catalog' | 'import'>('catalog')
const addingPost = ref(false), postLink = ref('')
const channels = ref<LibraryChannel[]>([])
const selectedChannels = ref<string[]>([])
const tagsInput = ref(''), keywordsInput = ref(''), appliedTags = ref(''), appliedKeywords = ref('')
const sort = ref<CatalogSort>('published-desc')
const view = ref<'cards' | 'list'>('cards')
const allTagsVisible = ref(false)
const mobileFiltersOpen = ref(false)
const filtersApplied = computed(() => !!appliedTags.value || selectedChannels.value.length > 0 || sort.value !== 'published-desc')
const channelPicker = ref<HTMLDetailsElement | null>(null)
const catalog = ref<CatalogPage | null>(null)
const catalogCards = computed(() => catalog.value?.items.map(item => ({ item, content: postCardContent(item.post.title, item.post.text, item.tags) })) ?? [])
const selectedPostKey = ref('')
const readerPage = ref<HTMLElement | null>(null)
const catalogPage = ref<HTMLElement | null>(null)
const offset = ref(0), busy = ref(''), error = ref(''), catalogFailed = ref(false)
const canAccess = computed(() => props.authorized && props.available)
const controlsEnabled = computed(() => canAccess.value && !busy.value)
const hasSearch = computed(() => !!appliedTags.value || !!appliedKeywords.value)
const selectedTagTerms = computed(() => libraryTagTerms(appliedTags.value))
const searchPending = computed(() => tagsInput.value.trim() !== appliedTags.value || keywordsInput.value.trim() !== appliedKeywords.value)
const selectedChannelLabel = computed(() => selectedChannels.value.length === 1 ? channels.value.find(channel => channel.id === selectedChannels.value[0])?.title || '已选 1 个频道' : selectedChannels.value.length ? `已选 ${selectedChannels.value.length} 个频道` : '全部频道')
const matchedRange = computed(() => catalog.value?.items.length ? `${catalog.value.offset + 1}–${catalog.value.offset + catalog.value.items.length}` : '0')
const tagFacets = computed(() => {
  const facets = catalog.value?.facets?.tags ?? []
  const shown = allTagsVisible.value ? [...facets] : facets.slice(0, 12)
  for (const tag of selectedTagTerms.value) {
    if (!shown.some(facet => sameTag(facet.tag, tag))) shown.push(facets.find(facet => sameTag(facet.tag, tag)) ?? { tag, count: 0 })
  }
  return shown
})
let generation = 0, readerRevision = 0, disposed = false, catalogDirty = false, returnScroll = 0
let returnFocus: HTMLElement | null = null

function sameTag(left: string, right: string) { return left.replace(/^#+/u, '').normalize('NFKC').toLocaleLowerCase('en-US') === right.replace(/^#+/u, '').normalize('NFKC').toLocaleLowerCase('en-US') }
function tagSelected(tag: string) { return selectedTagTerms.value.some(selected => sameTag(selected, tag)) }
function current(requestGeneration: number) { return !disposed && generation === requestGeneration && canAccess.value && mode.value === 'catalog' }
async function execute(name: string, action: (requestGeneration: number) => Promise<void>) {
  if (!canAccess.value || busy.value || mode.value !== 'catalog') return
  const requestGeneration = ++generation
  busy.value = name; error.value = ''; catalogFailed.value = false
  try { await action(requestGeneration) }
  catch (cause) {
    if (!current(requestGeneration)) return
    catalogFailed.value = true
    error.value = cause instanceof Error ? cause.message : '本机资源索引读取失败，请重试。'
    if (cause instanceof ApiError && [401, 403].includes(cause.status)) emit('accessError', cause)
  } finally { if (generation === requestGeneration) busy.value = '' }
}
function catalogPath(targetOffset: number) {
  const query = new URLSearchParams({ tags: appliedTags.value, keywords: appliedKeywords.value, limit: '20', offset: String(targetOffset), sort: sort.value })
  selectedChannels.value.forEach(id => query.append('channelIds', id))
  return `/library/catalog?${query}`
}
async function loadCatalogData(targetOffset: number, requestGeneration: number) {
  const result = await api<CatalogPage>(catalogPath(targetOffset))
  if (current(requestGeneration)) { catalog.value = result; offset.value = result.offset }
}
function loadCatalog(targetOffset = 0) { return execute('catalog', requestGeneration => loadCatalogData(targetOffset, requestGeneration)) }
function refreshCatalog() {
  return execute('refresh', async requestGeneration => {
    const [availableChannels, result] = await Promise.all([api<LibraryChannel[]>('/library/channels'), api<CatalogPage>(catalogPath(offset.value))])
    if (!current(requestGeneration)) return
    channels.value = availableChannels
    const lastOffset = Math.max(0, Math.ceil(result.total / result.limit) - 1) * result.limit
    if (result.offset > lastOffset) await loadCatalogData(lastOffset, requestGeneration)
    else { catalog.value = result; offset.value = result.offset }
  })
}
function filterChanged() { closePost(); catalog.value = null; offset.value = 0; return loadCatalog(0) }
function toggleChannel(id: string) {
  if (!controlsEnabled.value) return
  selectedChannels.value = selectedChannels.value.includes(id) ? selectedChannels.value.filter(selected => selected !== id) : [...selectedChannels.value, id]
  void filterChanged()
}
function allChannels() { if (controlsEnabled.value) { selectedChannels.value = []; void filterChanged() } }
function search() {
  if (!controlsEnabled.value) return
  appliedTags.value = tagsInput.value.trim(); appliedKeywords.value = keywordsInput.value.trim()
  void filterChanged()
}
function toggleTag(tag: string) {
  if (!controlsEnabled.value) return
  const selected = tagSelected(tag) ? selectedTagTerms.value.filter(selected => !sameTag(selected, tag)) : [...selectedTagTerms.value, tag.replace(/^#+/u, '')]
  tagsInput.value = appliedTags.value = selected.join(' ')
  void filterChanged()
}
function clearTags() { if (controlsEnabled.value) { tagsInput.value = ''; appliedTags.value = ''; void filterChanged() } }
function clearSearch() {
  if (!controlsEnabled.value) return
  tagsInput.value = ''; keywordsInput.value = ''; appliedTags.value = ''; appliedKeywords.value = ''
  void filterChanged()
}
function changeSort(event: Event) {
  const value = (event.target as HTMLSelectElement).value
  if (!controlsEnabled.value || !['published-desc', 'title-asc', 'updated-desc'].includes(value) || value === sort.value) return
  sort.value = value as CatalogSort
  void filterChanged()
}
function openPost(key: string, event?: Event, fromHistory = false) {
  if (!(fromHistory ? canAccess.value : controlsEnabled.value) || selectedPostKey.value === key) return
  if (channelPicker.value) channelPicker.value.open = false
  returnFocus = event?.currentTarget && typeof HTMLElement !== 'undefined' && event.currentTarget instanceof HTMLElement ? event.currentTarget : typeof document !== 'undefined' ? document.activeElement as HTMLElement | null : null
  returnScroll = typeof window !== 'undefined' ? window.scrollY : 0
  selectedPostKey.value = key
  if (!fromHistory && props.accountId) emit('openPost', key, props.accountId)
  const revision = ++readerRevision
  void nextTick(() => {
    if (disposed || revision !== readerRevision || selectedPostKey.value !== key || mode.value !== 'catalog') return
    readerPage.value?.focus({ preventScroll: true })
    if (typeof window !== 'undefined') window.scrollTo({ top: 0, behavior: 'instant' })
  })
}
function closePost(userBack = false, fromHistory = false) {
  const wasOpen = !!selectedPostKey.value
  selectedPostKey.value = ''
  if (wasOpen && !fromHistory) emit('closePost', userBack)
  const target = returnFocus; returnFocus = null
  const revision = ++readerRevision
  void nextTick(() => {
    if (disposed || revision !== readerRevision || selectedPostKey.value || mode.value !== 'catalog') return
    if (target?.isConnected) target.focus({ preventScroll: true })
    else if (wasOpen) catalogPage.value?.focus({ preventScroll: true })
    if (wasOpen && typeof window !== 'undefined') window.scrollTo({ top: returnScroll, behavior: 'instant' })
  })
  if (wasOpen && catalogDirty && canAccess.value) { catalogDirty = false; void refreshCatalog() }
}
function showCatalogView(nextView: 'cards' | 'list') { view.value = nextView }
function showAddPost() { if (controlsEnabled.value) { addingPost.value = !addingPost.value; error.value = '' } }
function detailUpdated() { catalogDirty = true }
function postRemoved(key: string) {
  if (key !== selectedPostKey.value || !canAccess.value || mode.value !== 'catalog') return
  const page = catalog.value
  const removed = page?.items.find(item => item.post.key === key)
  if (page && removed) {
    const channel = channels.value.find(item => item.id === removed.post.channelId)
    const items = page.items.filter(item => item.post.key !== key)
    if (channel) {
      channels.value = channels.value.flatMap(item => item.id !== channel.id ? [item]
        : item.indexedPosts > 1 ? [{ ...item, indexedPosts: item.indexedPosts - 1 }] : [])
    }
    const total = page.total - 1
    catalog.value = { ...page, items, total, indexedPosts: page.indexedPosts - 1,
      indexedChannels: page.indexedChannels - (channel?.indexedPosts === 1 ? 1 : 0), hasMore: page.offset + items.length < total }
  }
  catalogDirty = false
  closePost()
  void refreshCatalog()
}
async function addPost() {
  const link = postLink.value.trim(), account = props.accountId
  if (!link || !controlsEnabled.value) return
  let addedKey = ''
  await execute('add-post', async requestGeneration => {
    const result = await api<PostDetail>('/library/probe', { method: 'POST', body: { link }, timeout: 60000 })
    if (!current(requestGeneration)) return
    if (!result?.post?.key || result.post.accountId !== account) throw new Error('主帖读取结果与当前账号不符，请刷新列表核对。')
    const [availableChannels, resultPage] = await Promise.all([api<LibraryChannel[]>('/library/channels'), api<CatalogPage>(catalogPath(offset.value))])
    if (!current(requestGeneration)) return
    channels.value = availableChannels; catalog.value = resultPage; offset.value = resultPage.offset
    addingPost.value = false; postLink.value = ''; addedKey = result.post.key
  })
  if (addedKey && account === props.accountId && canAccess.value && mode.value === 'catalog') openPost(addedKey)
}
function openImport() { if (canAccess.value) { closePost(); mode.value = 'import' } }
function coverIcon(item: CatalogItem) {
  const type = item.post.mainMedia[0]?.type ?? (['VIDEO', 'PHOTO', 'AUDIO', 'DOCUMENT', 'OTHER'] as const).find(type => (item.mediaTypeCounts?.[type] ?? 0) > 0)
  return type === 'PHOTO' ? 'photo' : type === 'VIDEO' ? 'video' : type === 'AUDIO' ? 'audio' : type === 'DOCUMENT' ? 'file' : 'library'
}
const mediaTypes = [{ type: 'VIDEO', label: '视频', icon: 'video' }, { type: 'PHOTO', label: '图片', icon: 'photo' }, { type: 'AUDIO', label: '音频', icon: 'audio' }, { type: 'DOCUMENT', label: '文档', icon: 'file' }, { type: 'OTHER', label: '其他', icon: 'file' }] as const
function cardMediaCounts(item: CatalogItem) { return mediaTypes.filter(type => (item.mediaTypeCounts?.[type.type] ?? 0) > 0).map(type => ({ ...type, count: item.mediaTypeCounts![type.type] })) }
function publishedTime(item: CatalogItem) { return item.publishedAt ?? item.post.publishedAt ?? null }
function dateLabel(timestamp: number | null | undefined) {
  if (typeof timestamp !== 'number' || !Number.isFinite(timestamp) || timestamp <= 0) return '发布时间未知'
  return new Date(timestamp).toLocaleDateString('zh-CN', { timeZone: 'Asia/Shanghai', year: 'numeric', month: '2-digit', day: '2-digit' })
}
function dateIso(timestamp: number | null | undefined) { return typeof timestamp === 'number' && Number.isFinite(timestamp) && timestamp > 0 ? new Date(timestamp).toISOString() : undefined }
function updatedLabel(timestamp: number) {
  if (!Number.isFinite(timestamp) || timestamp <= 0) return '未提供索引更新时间'
  return new Date(timestamp).toLocaleString('zh-CN', { timeZone: 'Asia/Shanghai', year: 'numeric', month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', hour12: false })
}

watch([() => props.authorized, () => props.available, () => props.accountId, mode], (values, previous) => {
  const accountChanged = !!previous && values[2] !== previous[2]
  generation++; busy.value = ''
  if (!props.authorized || accountChanged) {
    catalogDirty = false; channels.value = []; catalog.value = null; selectedChannels.value = []; closePost()
    tagsInput.value = ''; keywordsInput.value = ''; appliedTags.value = ''; appliedKeywords.value = ''; offset.value = 0; error.value = ''; catalogFailed.value = false; addingPost.value = false; postLink.value = ''; allTagsVisible.value = false; catalogDirty = false
    if (accountChanged) mode.value = 'catalog'
  }
  if (canAccess.value && mode.value === 'catalog') void refreshCatalog()
}, { immediate: true })
watch([() => props.historyPost, canAccess], ([post, accessible]) => {
  if (props.historyPost === undefined || !accessible) return
  if (post && post.account === props.accountId) {
    mode.value = 'catalog'
    openPost(post.key, undefined, true)
  } else if (selectedPostKey.value) {
    closePost(false, true)
  }
}, { flush: 'post', immediate: true })
onBeforeUnmount(() => { disposed = true; generation++; readerRevision++; returnFocus = null })
</script>

<template>
  <div class="library-workspace">
    <template v-if="mode === 'import'">
      <div class="library-mode-toolbar"><button class="btn" type="button" @click="mode = 'catalog'"><AppIcon name="library" />返回资源库</button></div>
      <LibraryChannelImport :authorized="authorized" :available="available" :account-id="accountId" @settings="emit('settings')" @access-error="cause => emit('accessError', cause)" />
    </template>
    <template v-else>
      <section v-show="!selectedPostKey" ref="catalogPage" class="library-catalog-page" :class="{ 'with-mobile-filters': mobileFiltersOpen }" aria-label="资源库目录" tabindex="-1">
      <div v-show="authorized" class="library-workspace-toolbar">
        <div v-if="catalog" class="library-scope-label"><strong>{{ catalog.indexedPosts }}</strong> 条主帖 <span>·</span> {{ catalog.indexedChannels }} 个频道</div>
        <div class="library-workspace-actions"><button class="btn" type="button" :disabled="!controlsEnabled" title="重新读取本机索引，不扫描 Telegram 新内容" @click="refreshCatalog"><AppIcon name="refresh" />刷新列表</button><button class="btn" type="button" :disabled="!canAccess" @click="openImport"><AppIcon name="library" />导入频道</button><button class="btn primary" type="button" :disabled="!canAccess" @click="showAddPost"><AppIcon name="plus" />添加主帖</button></div>
      </div>
      <form v-if="addingPost" class="library-add-post" @submit.prevent="addPost">
        <label for="library-post-link">粘贴主帖链接</label>
        <div><input id="library-post-link" v-model="postLink" class="input" type="url" placeholder="https://t.me/..." :disabled="!!busy || !canAccess" autocomplete="off" required /><button class="btn primary" type="submit" :disabled="!controlsEnabled || !postLink.trim()">{{ busy === 'add-post' ? '正在读取…' : '添加并阅读评论' }}</button><button class="btn" type="button" :disabled="!!busy" @click="addingPost = false">取消</button></div>
      </form>
      <div v-show="authorized" class="library-controls">
      <form class="library-search-panel" role="search" @submit.prevent="search">
        <div class="library-search-main"><label for="catalog-keywords"><AppIcon name="search" /><span class="visually-hidden">主帖关键词 · 全部包含</span><input id="catalog-keywords" v-model="keywordsInput" :disabled="!canAccess" placeholder="搜索主帖标题或正文" autocomplete="off" /></label><button class="btn primary" type="submit" :disabled="!controlsEnabled">搜索</button></div>
        <button type="button" class="btn library-mobile-filter" :class="{ 'filters-applied': filtersApplied }" :aria-expanded="mobileFiltersOpen" aria-controls="library-tag-search library-filter-options" @click="mobileFiltersOpen = !mobileFiltersOpen">{{ filtersApplied ? '已筛选' : '筛选' }}</button>
        <div id="library-tag-search" class="library-search-footer"><details class="library-advanced-search"><summary>按标签搜索</summary><label for="catalog-tags"><span>全部标签都需满足</span><input id="catalog-tags" v-model="tagsInput" class="input" :disabled="!canAccess" placeholder="例如：北京 旅行" autocomplete="off" /></label><p>多个标签用空格或逗号分隔。</p></details><button v-if="hasSearch || tagsInput || keywordsInput" class="library-text-button" type="button" :disabled="!controlsEnabled" @click="clearSearch">清空检索</button><span v-if="searchPending" class="library-search-pending" role="status">搜索条件未应用</span></div>
      </form>


      <div id="library-filter-options" class="library-filter-bar">
        <details ref="channelPicker" class="library-channel-picker"><summary><AppIcon name="library" /><span>{{ selectedChannelLabel }}</span><AppIcon name="chevron" /></summary>
          <div class="library-channels" aria-label="自己的频道筛选"><div class="library-panel-caption"><strong>筛选频道</strong><span>可多选</span></div><button type="button" :class="['library-channel', { selected: !selectedChannels.length }]" :disabled="!controlsEnabled" :aria-pressed="!selectedChannels.length" @click="allChannels"><AppIcon name="library" /><span>全部频道</span><small>{{ catalog?.indexedPosts ?? '—' }}</small><AppIcon v-if="!selectedChannels.length" name="check" /></button><button v-for="channel in channels" :key="channel.id" type="button" :class="['library-channel', { selected: selectedChannels.includes(channel.id) }]" :disabled="!controlsEnabled" :aria-pressed="selectedChannels.includes(channel.id)" @click="toggleChannel(channel.id)"><span class="library-channel-avatar">{{ (channel.title || '频').slice(0, 1) }}</span><span :title="channel.title">{{ channel.title || '未命名频道' }}</span><small>{{ channel.indexedPosts }}</small><AppIcon v-if="selectedChannels.includes(channel.id)" name="check" /></button><p v-if="!channels.length" class="library-filter-note">{{ canAccess ? busy ? '正在读取频道索引…' : '尚无已索引频道。添加主帖后会显示在这里。' : '连接 Telegram 后读取频道索引。' }}</p></div>
        </details>
        <div class="library-filter-summary"><span v-if="catalog && (hasSearch || selectedChannels.length)" aria-live="polite"><strong>{{ catalog.total }}</strong> 条结果</span><small v-if="busy && catalog" role="status">正在刷新…</small></div>
        <label class="library-sort"><span class="visually-hidden">主帖排序</span><select :value="sort" :disabled="!controlsEnabled" aria-label="主帖排序" @change="changeSort"><option value="published-desc">最新发布</option><option value="title-asc">标题 A–Z</option><option value="updated-desc">最近索引更新</option></select></label>
        <div class="segmented library-view-switch" role="group" aria-label="资源展示方式"><button type="button" :class="{ active: view === 'cards' }" :aria-pressed="view === 'cards'" aria-label="卡片视图" title="以卡片显示资源目录" @click="showCatalogView('cards')"><AppIcon name="library" /><span class="visually-hidden">卡片</span></button><button type="button" :class="{ active: view === 'list' }" :aria-pressed="view === 'list'" aria-label="目录视图" title="以列表显示资源目录" @click="showCatalogView('list')"><AppIcon name="list" /><span class="visually-hidden">列表</span></button></div>
      </div>
      </div>
      <div v-if="tagFacets.length" class="library-tag-facets" role="group" aria-label="按主帖标签筛选"><span><AppIcon name="tag" />标签</span><button type="button" class="library-tag-chip" :class="{ selected: !selectedTagTerms.length }" :aria-pressed="!selectedTagTerms.length" :disabled="!controlsEnabled" @click="clearTags">全部</button><button v-for="facet in tagFacets" :key="facet.tag" type="button" class="library-tag-chip" :class="{ selected: tagSelected(facet.tag) }" :aria-pressed="tagSelected(facet.tag)" :disabled="!controlsEnabled" @click="toggleTag(facet.tag)">#{{ facet.tag.replace(/^#+/u, '') }}<small>{{ facet.count }}</small></button><button v-if="(catalog?.facets?.tags.length ?? 0) > 12" class="library-text-button" type="button" @click="allTagsVisible = !allTagsVisible">{{ allTagsVisible ? '收起标签' : '更多标签' }}</button></div>

      <div v-if="!authorized" class="library-state" role="status"><span class="library-state-icon"><AppIcon name="lock" /></span><h2>连接后浏览自己的资源</h2><button class="btn primary" type="button" @click="emit('settings')">前往设置</button></div>
      <div v-else-if="!available" class="notice warning" role="alert"><AppIcon name="info" /><span>本机服务暂不可用。</span></div>
      <div v-if="error" class="notice danger library-error" role="alert"><AppIcon name="info" /><div><strong>资源库读取未完成</strong><p>{{ error }}</p><small v-if="catalogFailed && catalog">当前保留上次成功读取的索引结果。</small></div><button class="btn" type="button" :disabled="!controlsEnabled" @click="refreshCatalog">重试</button></div>


      <div class="library-catalog-content" :aria-busy="!!busy">
        <div v-if="busy && !catalog" class="library-loading" role="status"><span class="visually-hidden">正在读取本机主帖索引…</span><div class="library-skeleton-grid" aria-hidden="true"><div v-for="index in 6" :key="index" class="library-skeleton-card"><div /><span /><span /></div></div></div>
        <div v-else-if="catalogFailed && !catalog && canAccess" class="library-state" role="status"><span class="library-state-icon"><AppIcon name="info" /></span><h2>本次筛选未完成</h2><button class="btn primary" type="button" :disabled="!controlsEnabled" @click="refreshCatalog">重试读取当前条件</button></div>
        <div v-else-if="canAccess && (!catalog || !catalog.items.length)" class="library-state" role="status"><span class="library-state-icon"><AppIcon :name="hasSearch || selectedChannels.length ? 'search' : 'library'" /></span><h2>{{ hasSearch || selectedChannels.length ? '没有找到匹配的主帖' : '资源库为空' }}</h2><p>{{ hasSearch || selectedChannels.length ? '试试其他关键词、标签或频道。' : '导入频道或添加主帖链接。' }}</p><button v-if="!hasSearch && !selectedChannels.length" class="btn primary" type="button" @click="showAddPost"><AppIcon name="plus" />添加第一个主帖</button><button v-else-if="hasSearch" class="btn" type="button" @click="clearSearch">清空检索</button></div>
        <template v-else-if="catalog && catalog.items.length">
          <div :class="['library-posts', view]">
            <article v-for="{ item, content } in catalogCards" :key="item.post.key" class="library-post-card" :class="{ 'is-selected': selectedPostKey === item.post.key }"><button class="library-post-open" type="button" :disabled="!controlsEnabled" :aria-label="'查看主帖：' + content.title" :aria-expanded="selectedPostKey === item.post.key" @click="openPost(item.post.key, $event)"><div :class="['library-post-cover', coverIcon(item)]"><LibraryPostPreview :post-key="item.post.key" :cache-revision="JSON.stringify([item.updatedAt, item.post])" :account-id="accountId" :version="item.updatedAt" :authorized="authorized" :available="available" :icon="coverIcon(item)" lazy /><span class="library-cover-count">{{ item.post.mainMedia.length + item.indexedCommentMedia }} 个媒体</span></div><div class="library-card-body"><small class="library-card-channel"><span class="connection-dot" />{{ item.post.channelTitle || '未命名频道' }}</small><h2>{{ content.title }}</h2><p v-if="content.excerpt" class="library-card-excerpt">{{ content.excerpt }}</p><div v-if="content.tags.length" class="library-card-tags"><span v-for="tag in content.tags.slice(0, 3)" :key="tag">{{ tag }}</span><small v-if="content.tags.length > 3">+{{ content.tags.length - 3 }}</small></div><div class="library-card-media-count"><span v-for="type in cardMediaCounts(item)" :key="type.type"><AppIcon :name="type.icon" />{{ type.label }} {{ type.count }}</span><span v-if="!item.mediaTypeCounts">主帖 {{ item.post.mainMedia.length }} · 评论媒体 {{ item.indexedCommentMedia }}</span></div><div class="library-card-footer"><span :class="['library-coverage-text', item.post.coverage.toLowerCase()]">{{ coverageLabel(item.post.coverage) }}</span><time :datetime="dateIso(publishedTime(item))" :title="'发布：' + dateLabel(publishedTime(item)) + '；索引更新：' + updatedLabel(item.updatedAt)">{{ dateLabel(publishedTime(item)) }}</time></div></div></button></article>
          </div>
          <nav v-if="catalog.offset || catalog.hasMore" class="library-catalog-pagination" aria-label="资源库分页"><span>{{ matchedRange }} / {{ catalog.total }} 条</span><div><button class="btn" type="button" :disabled="!controlsEnabled || catalog.offset === 0" @click="loadCatalog(Math.max(0, catalog.offset - catalog.limit))">上一页</button><span>第 {{ Math.floor(catalog.offset / catalog.limit) + 1 }} 页</span><button class="btn" type="button" :disabled="!controlsEnabled || !catalog.hasMore" @click="loadCatalog(catalog.offset + catalog.limit)">下一页</button></div></nav>
        </template>
      </div>
      </section>
      <section v-if="selectedPostKey" ref="readerPage" class="library-reader-page" tabindex="-1" aria-label="主帖评论阅读">
        <LibraryPostDetail :post-key="selectedPostKey" :active="mode === 'catalog' && canAccess" :authorized="authorized" :available="available" :account-id="accountId" @close="closePost(true)" @update="detailUpdated" @removed="postRemoved" @access-error="cause => emit('accessError', cause)" />
      </section>
    </template>
  </div>
</template>

<style scoped>
.library-workspace { min-width: 0; }
.library-reader-page { min-width: 0; outline: 0; }
.library-workspace-toolbar, .library-workspace-actions, .library-mode-toolbar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: 8px 14px;
  margin-bottom: 14px;
}
.library-workspace-actions { margin: 0 0 0 auto; gap: 8px; }
.library-mode-toolbar { justify-content: flex-start; }
.library-scope-label { color: var(--muted); font-size: var(--text-sm); font-variant-numeric: tabular-nums; }
.library-scope-label strong { color: var(--ink); font-size: 17px; margin-right: 2px; }
.library-scope-label > span { margin: 0 4px; }
.library-add-post, .library-controls {
  padding: 14px 16px;
  margin: 0 0 14px;
  border: 1px solid var(--line);
  border-radius: var(--radius);
  background: var(--surface);
  box-shadow: var(--shadow);
}
.library-add-post > label { display: block; font-weight: 650; margin-bottom: 8px; }
.library-add-post > div, .library-search-main { display: flex; align-items: stretch; gap: 8px; }
.library-add-post input { flex: 1; }
.library-search-panel {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  align-items: center;
  gap: 8px 16px;
  margin-bottom: 12px;
}
.library-search-main > label {
  display: flex;
  align-items: center;
  gap: 8px;
  flex: 1;
  min-width: 0;
  border: 1px solid var(--line-strong);
  border-radius: var(--control-radius);
  padding-inline: 12px;
  color: var(--muted);
}
.library-search-main > label:focus-within { border-color: var(--accent); box-shadow: var(--focus-shadow); }
.library-search-main input { padding: 9px 0; min-height: 40px; width: 100%; border: 0; outline: none; background: transparent; color: var(--ink); }
.library-search-footer { display: flex; flex-wrap: wrap; gap: 10px; align-items: center; }
.library-mobile-filter { display: none; }
.library-search-footer:has(.library-advanced-search[open]) { grid-column: 1 / -1; }
.library-advanced-search > summary, .library-text-button { color: var(--accent); font-size: var(--text-sm); font-weight: 600; }
.library-advanced-search label { display: grid; gap: 5px; margin-top: 8px; color: var(--muted); font-size: var(--text-xs); }
.library-advanced-search p { font-size: var(--text-xs); color: var(--muted); margin-top: 4px; }
.library-text-button { border: 0; background: transparent; padding: 6px 0; }
.library-search-pending { color: var(--warning); font-size: var(--text-xs); }
.library-text-button:hover:enabled { text-decoration: underline; }
.library-filter-bar { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; padding-top: 12px; border-top: 1px solid var(--line); }
.library-filter-summary { flex: 1; min-width: 0; display: flex; align-items: baseline; gap: 8px; font-size: var(--text-sm); color: var(--muted); }
.library-filter-summary strong { color: var(--ink); }
.library-filter-summary:empty { display: none; }
.library-channel-picker { position: relative; flex: none; max-width: 100%; z-index: 2; }
.library-channel-picker > summary, .library-sort select {
  display: flex;
  align-items: center;
  gap: 8px;
  min-height: 38px;
  padding: 6px 10px;
  list-style: none;
  border: 1px solid var(--line-strong);
  border-radius: var(--control-radius);
  background: var(--surface);
  color: var(--ink);
  font-size: var(--text-sm);
  cursor: pointer;
}
.library-channel-picker > summary .icon { width: 15px; height: 15px; color: var(--muted); }
.library-channel-picker > summary > span { max-width: min(180px, 42vw); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.library-channel-picker > summary::-webkit-details-marker { display: none; }
.library-channel-picker[open] > summary { border-color: var(--accent); }
.library-channel-picker[open] > summary .icon:last-child { transform: rotate(90deg); }
.library-channels {
  position: absolute;
  top: calc(100% + 6px);
  left: 0;
  width: min(310px, calc(100vw - 58px));
  max-height: min(420px, 55dvh);
  overflow: auto;
  border: 1px solid var(--line);
  border-radius: var(--radius);
  background: var(--surface);
  padding: 8px;
  box-shadow: var(--dialog-shadow);
}
.library-panel-caption { display: flex; justify-content: space-between; gap: 8px; padding: 5px 8px 8px; font-size: var(--text-sm); color: var(--muted); }
.library-channel {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  min-height: 38px;
  padding: 6px 8px;
  border: 0;
  border-radius: var(--control-radius);
  background: transparent;
  text-align: left;
}
.library-channel small { margin-left: auto; color: var(--muted); }
.library-channel > span:not(.library-channel-avatar) { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.library-channel.selected, .library-channel:hover:enabled { background: var(--accent-wash); color: var(--accent-hover); }
.library-channel-avatar { display: grid; place-items: center; width: 24px; height: 24px; flex: none; border-radius: var(--control-radius); background: var(--surface-subtle); color: var(--accent); }
.library-filter-note { padding: 8px; font-size: var(--text-xs); color: var(--muted); }
.library-sort { margin-inline-start: auto; }
.library-sort select { display: block; max-width: 100%; }
.library-view-switch > button { display: grid; place-items: center; width: 33px; padding: 3px; }
.library-tag-facets { display: flex; align-items: center; flex-wrap: wrap; gap: 6px; margin-bottom: 16px; }
.library-tag-facets > span { display: flex; align-items: center; gap: 6px; color: var(--muted); font-size: var(--text-sm); margin-right: 2px; }
.library-tag-facets .icon { width: 15px; height: 15px; }
.library-tag-chip {
  max-width: 100%;
  min-height: 30px;
  border: 1px solid var(--line);
  border-radius: 20px;
  padding: 4px 10px;
  background: var(--surface);
  color: var(--muted);
  font-size: var(--text-xs);
  overflow-wrap: anywhere;
}
.library-tag-chip small { margin-left: 6px; font-size: var(--text-xs); }
.library-tag-chip.selected, .library-tag-chip:hover:enabled { border-color: var(--accent-line); background: var(--accent-wash); color: var(--accent-hover); }
/* Keep empty columns so filtering does not stretch the remaining cards. */
.library-posts.cards, .library-skeleton-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(min(272px, 100%), 1fr));
  gap: 16px;
}
.library-posts.cards .library-post-card, .library-skeleton-card {
  width: 100%;
  max-width: 360px;
}
.library-post-card, .library-skeleton-card {
  min-width: 0;
  overflow: hidden;
  border: 1px solid var(--line);
  border-radius: var(--radius);
  background: var(--surface);
  box-shadow: var(--shadow);
}
.library-post-card { transition: box-shadow var(--motion-fast), border-color var(--motion-fast); }
.library-post-card:hover, .library-post-card.is-selected { border-color: var(--accent-line); box-shadow: var(--panel-shadow); }
.library-post-open { display: flex; flex-direction: column; width: 100%; height: 100%; padding: 0; border: 0; background: transparent; text-align: left; }
.library-post-open:focus-visible { outline-offset: -3px; }
.library-post-cover { position: relative; width: 100%; aspect-ratio: 16/9; overflow: hidden; background: var(--surface-subtle); }
.library-post-cover.photo { background: var(--cover-image); }
.library-post-cover.audio { background: var(--cover-audio); }
.library-post-cover.file { background: var(--cover-file); }
.library-cover-count {
  position: absolute;
  right: 10px;
  bottom: 10px;
  z-index: 1;
  padding: 3px 7px;
  border-radius: var(--control-radius);
  background: var(--media-overlay);
  color: var(--on-accent);
  font-size: var(--text-xs);
}
.library-card-body { flex: 1; display: flex; flex-direction: column; min-width: 0; width: 100%; padding: 14px 16px; }
.library-card-channel { display: block; font-size: var(--text-xs); color: var(--muted); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.library-card-channel .connection-dot { width: 5px; height: 5px; margin: 0 4px 2px 0; background: var(--accent); }
.library-card-body h2, .library-card-excerpt { display: -webkit-box; -webkit-line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; overflow-wrap: anywhere; }
.library-card-body h2 { margin: 4px 0; font-size: 16px; font-weight: 700; line-height: 1.4; }
.library-card-excerpt { font-size: var(--text-sm); line-height: 1.6; color: var(--muted); }
.library-card-tags, .library-card-media-count { display: flex; align-items: center; flex-wrap: wrap; gap: 6px 10px; margin-top: 10px; font-size: var(--text-xs); color: var(--muted); }
.library-card-tags > span { max-width: 100%; overflow-wrap: anywhere; border-radius: var(--control-radius); padding: 2px 6px; background: var(--surface-subtle); }
.library-card-media-count > span { display: inline-flex; align-items: center; gap: 4px; }
.library-card-media-count .icon { width: 14px; height: 14px; }
.library-card-footer { display: flex; align-items: center; justify-content: space-between; flex-wrap: wrap; gap: 6px; color: var(--muted); padding-top: 10px; font-size: var(--text-xs); }
.library-card-footer time { margin-left: auto; font-variant-numeric: tabular-nums; }
.library-coverage-text { color: var(--warning); }
.library-coverage-text.complete { color: var(--success); }
.library-coverage-text.unavailable { color: var(--danger); }
.library-posts.list { display: grid; gap: 10px; }
.library-posts.list .library-post-open { flex-direction: row; gap: 12px; padding: 10px; }
.library-posts.list .library-post-cover { width: clamp(95px, 17vw, 180px); align-self: stretch; flex: none; border-radius: var(--control-radius); }
.library-posts.list .library-card-body { padding: 2px 4px; }
.library-posts.list .library-card-excerpt { -webkit-line-clamp: 1; }
.library-catalog-pagination, .library-catalog-pagination > div { display: flex; align-items: center; justify-content: space-between; flex-wrap: wrap; gap: 8px 14px; font-size: var(--text-sm); color: var(--muted); }
.library-catalog-pagination { margin-top: 16px; }
.library-state {
  display: grid;
  justify-items: center;
  text-align: center;
  gap: 12px;
  padding: var(--space-6) var(--space-4);
  border: 1px solid var(--line);
  border-radius: var(--radius);
  background: var(--surface);
}
.library-state-icon { display: grid; place-items: center; width: 34px; height: 34px; border-radius: var(--control-radius); color: var(--muted); background: var(--surface-subtle); }
.library-state-icon > .icon { width: var(--icon-base); height: var(--icon-base); }
.library-state h2 { font-size: 17px; line-height: 1.4; margin: 0; }
.library-state p { color: var(--muted); }
.library-error > div { flex: 1; min-width: 0; }
.library-skeleton-card { padding-bottom: 16px; }
.library-skeleton-card > div { aspect-ratio: 16/9; background: var(--surface-subtle); }
.library-skeleton-card > span { display: block; width: 72%; height: 11px; border-radius: var(--control-radius); margin: 14px 16px 0; background: var(--surface-subtle); }
.library-skeleton-card > span:last-child { width: 46%; }
@media (max-width: 640px) {
  .library-search-panel { grid-template-columns: minmax(0, 1fr) auto; align-items: start; gap: 8px; }
  .library-search-main .btn, .library-mobile-filter { min-height: 44px; }
  .library-mobile-filter { display: inline-flex; }
  .library-mobile-filter.filters-applied { background: var(--accent-wash); color: var(--accent); border-color: var(--accent-line); }
  .library-search-footer { grid-column: 1 / -1; }
  .library-catalog-page:not(.with-mobile-filters) :is(.library-search-footer, .library-filter-bar, .library-tag-facets) { display: none; }
  .library-catalog-page:not(.with-mobile-filters) .library-search-panel { margin-bottom: 0; }
  .library-scope-label { display: none; }
  .library-workspace-actions { margin-left: 0; }
  .library-filter-summary { order: 1; flex-basis: 100%; }
}
@media (max-width: 430px) {
  .library-add-post, .library-controls { padding: 11px; }
  .library-add-post > div { flex-wrap: wrap; }
  .library-add-post input { flex-basis: 100%; }
  .library-workspace-actions .btn { padding-inline: 8px; }
  .library-view-switch > button { width: 30px; }
}
</style>
