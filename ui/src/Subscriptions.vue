<script setup lang="ts">
import { computed, nextTick, ref, shallowRef, watch } from 'vue'
import { useWorkspaceApi, confirmAction, navigate, route, toast, useBusy, usePoll } from './session'
import {
  bytes,
  checkSummary,
  conflictPrompt,
  content,
  type RuleConflicts,
  dupNames,
  rangeLabel,
  stamp,
  stateColor,
  subStates,
  taskProgress,
  taskStates,
  timeRange,
} from './logic'
import type { Subscription } from './models'
import Icon from './Icon.vue'
import Modal from './Modal.vue'
import Pager from './Pager.vue'
import RulePosts from './RulePosts.vue'

const api = useWorkspaceApi()
const { run, busy, error } = useBusy()
const query = ref(''),
  selected = ref(''),
  tab = ref('全部'),
  offset = ref(0),
  limit = 12
const rows = shallowRef<Subscription[]>(),
  detail = ref<HTMLElement>()
const reviews = ref<{ title: string; reason: string; nextAt: number; messageId: string; manual?: boolean }[]>()
const browsing = shallowRef<Subscription>()
const linkedId = ref('')
const missing = ref(false)
const archived = computed(() => tab.value === '已归档')
const matchesQuery = (s: Subscription) =>
  [s.name, s.channelTitle, s.dir, s.source]
    .join(' ')
    .toLowerCase()
    .includes(query.value.trim().toLowerCase())
const matchesTab = (s: Subscription) =>
  tab.value === '全部' || archived.value || s.enabled === (tab.value === '已启用')
const results = computed(() => (rows.value ?? []).filter(matchesQuery))
const tabs = computed(
  () =>
    [
      ['全部', results.value.length],
      ['已启用', results.value.filter((s) => s.enabled).length],
      ['已暂停', results.value.filter((s) => !s.enabled).length],
      ['已归档', null],
    ] as const,
)
const filtered = computed(() => results.value.filter(matchesTab))
const page = computed(() => filtered.value.slice(offset.value, offset.value + limit))
const active = computed(() =>
  linkedId.value ? undefined : page.value.find((s) => s.id === selected.value) ?? page.value[0],
)
watch([query, tab], () => { offset.value = 0 }, { flush: 'sync' })
watch(active, (s) => {
  const current = browsing.value
  if (current && (current.id !== s?.id || current.revision !== s.revision)) {
    browsing.value = undefined
    toast('订阅已变化，请重新打开帖子列表。')
  }
})
watch(
  () => route.value,
  ({ page, id, scroll }) => {
    reviews.value = undefined
    browsing.value = undefined
    // Back navigation restores the existing selection, even if the user has
    // switched to another subscription since following a task's original link.
    if (page === 'sub' && scroll === undefined) {
      linkedId.value = id ?? ''
      missing.value = false
      if (id) rows.value = undefined
    }
  },
  { immediate: true },
)
async function load(): Promise<void> {
  const target = linkedId.value
  const archive = archived.value
  const list = (archived: boolean) => api<{ items: Subscription[] }>('rules', { archived })
  let r = await list(archive)
  let other = false
  if (target && !r.items.some((s) => s.id === target)) {
    r = await list(!archive)
    other = true
  }
  if (route.value.page !== 'sub' || archive !== archived.value) return
  if (target !== linkedId.value) return load()
  if (target) {
    const item = r.items.find((s) => s.id === target)
    missing.value = !item
    if (!item) return
    if (other || !matchesTab(item) || !matchesQuery(item)) {
      tab.value = item.state === 'archived' ? '已归档' : '全部'
      query.value = ''
    }
    selected.value = item.id
    linkedId.value = ''
  }
  rows.value = r.items
  if (selected.value && !page.value.some((s) => s.id === selected.value)) {
    const index = filtered.value.findIndex((s) => s.id === selected.value)
    if (index >= 0) offset.value = Math.floor(index / limit) * limit
  }
  if (offset.value >= filtered.value.length) offset.value = 0
  if (active.value) selected.value = active.value.id
}
usePoll('sub', () => run(load), 7000)
function setTab(t: string) {
  const reload = !!linkedId.value || archived.value !== (t === '已归档')
  linkedId.value = ''
  missing.value = false
  tab.value = t
  selected.value = ''
  if (reload) {
    rows.value = undefined
    void run(load)
  }
}
async function choose(id: string) {
  selected.value = id
  if (window.innerWidth <= 735) {
    await nextTick()
    detail.value?.focus()
    detail.value?.scrollIntoView()
  }
}
async function change(s: Subscription, op: 'pause' | 'enable' | 'check' | 'archive' | 'restore') {
  const warnings = {
    pause: [
      '暂停这条订阅？',
      (s.heldCount ? '本订阅还有 ' + s.heldCount + ' 个未完成批次。' : '') +
        '暂停检查新内容和启动后续文件。已开始的文件继续收尾，手动任务不受影响。',
      '暂停订阅',
    ],
    enable: [
      '启用这条订阅？',
      s.name +
        ' · ' +
        rangeLabel(s) +
        ' · ' +
        content(s) +
        '。保存到 ' +
        s.dir +
        '。' +
        (s.range === 'all' ? '会检查已有内容，可能占用较多磁盘和流量。' : '') +
        '手动暂停的批次不会自动启动。',
      '启用订阅',
    ],
    archive: ['归档已暂停的订阅？', '保留已下载文件和批次。日后可从「已归档」恢复到暂停状态。', '归档订阅'],
    restore: ['恢复这条订阅？', '恢复后保持暂停，需手动启用。', '恢复订阅'],
  } as const
  await run(async () => {
    if (op !== 'check') {
      const [title, body, accept] = warnings[op]
      const conflict = op === 'restore'
        ? conflictPrompt(await api<RuleConflicts>('rules', { candidate: s }), s.dup, true)
        : undefined
      if (conflict) {
        if (!(await confirmAction(conflict.title, conflict.body, conflict.accept))) return
        if (conflict.existing) {
          await navigate({ page: 'sub', id: conflict.existing })
          await load()
          return
        }
      } else if (!(await confirmAction(title, body, accept))) return
    }
    const updated = await api<Subscription>('ruleAction', { id: s.id, revision: s.revision, op })
    if (op !== 'check') tab.value = op === 'archive' ? '已归档' : '全部'
    selected.value = updated.id
    await load()
    toast(
      op === 'check'
        ? '已请求检查，结果将显示在最近动态中'
        : op === 'archive'
          ? '已归档，原下载文件保留'
          : subStates[updated.state],
    )
  })
}
function review(id: string) {
  void run(async () => {
    const r = await api<{ items: NonNullable<typeof reviews.value> }>('reviews', { id })
    if (route.value.page === 'sub' && id === active.value?.id) reviews.value = r.items
  })
}
</script>
<template>
  <section>
    <header>
      <div>
        <h1>自动订阅</h1>
        <p>持续跟踪频道或指定主帖，有新内容时自动下载。</p>
      </div>
      <button class="primary" @click="navigate({ page: 'editor' })"><Icon name="plus" />新建订阅</button>
    </header>
    <div class="toolbar">
      <div class="tabs">
        <button
          v-for="[label, count] in tabs"
          :key="label"
          :disabled="busy && archived !== (label === '已归档')"
          :class="{ on: tab === label }"
          :aria-pressed="tab === label"
          @click="setTab(label)"
        >
          {{ label }}<span class="count" v-if="!archived && count !== null">{{ count }}</span>
        </button>
      </div>
      <label class="search"
        ><Icon name="search" /><input
          type="search"
          aria-label="搜索订阅或频道"
          placeholder="搜索订阅或频道"
          v-model="query"
      /></label>
    </div>
    <div v-if="error" class="alert banner" role="alert">
      {{ error }}<button @click="run(load)">重试</button>
    </div>
    <div v-if="missing" class="empty">
      <h3>当前账号找不到这条订阅</h3>
      <button class="link" @click="query = ''; setTab('全部')">查看全部订阅</button>
    </div>
    <div v-else-if="!rows" role="status" class="empty">{{ busy ? '正在读取订阅…' : '尚未读取' }}</div>
    <div v-else-if="!active" class="empty">
      <h3>
        {{ archived ? '没有已归档的订阅' : query || rows.length ? '未找到匹配的订阅' : '还没有自动订阅' }}
      </h3>
      <button
        v-if="query || rows.length"
        class="link"
        @click="
          query = '';
          setTab('全部')
        "
      >
        清除筛选
      </button>
      <p v-else-if="!archived">添加一个频道或主帖，选择要下载的媒体。默认只跟踪新增内容。</p>
    </div>
    <div v-else class="layout">
      <div>
        <div class="list">
          <button
            v-for="s in page"
            :key="s.id"
            class="entry"
            :class="{ on: s.id === active.id }"
            :aria-pressed="s.id === active.id"
            @click="choose(s.id)"
          >
            <span class="row">
              <span class="tile" :class="{ teal: s.main.length, violet: s.kind === 'post' }"
                ><Icon :name="s.comments[0] || s.main[0] || 'sub'"
              /></span>
              <span class="grow"
                ><strong class="ellipsis" :title="s.name">{{ s.name }}</strong>
                <span class="sub ellipsis"
                  >{{ s.channelTitle === s.name ? '' : s.channelTitle + ' · ' }}{{ content(s) }}</span
                >
              </span>
              <span class="status" :class="stateColor(s.state)">{{ subStates[s.state] }}</span>
            </span>
            <span class="path"
              ><Icon name="folder" /><span class="ellipsis" :title="s.dir">{{ s.dir }}</span></span
            >
          </button>
        </div>
        <Pager
          :offset="offset"
          :total="filtered.length"
          :limit="limit"
          @select="
            (v) => {
              selected = ''
              offset = v
            }
          "
        />
      </div>
      <section class="box pad" id="detail" ref="detail" tabindex="-1">
        <div class="spread">
          <div class="grow">
            <h2>{{ active.name }}</h2>
            <div class="sub break">
              {{ active.kind === 'post' ? '指定主帖' : '频道' }} · {{ active.channelTitle }}
            </div>
          </div>
          <div class="actions">
            <button v-if="archived" :disabled="busy" @click="change(active, 'restore')">恢复订阅</button>
            <template v-else>
              <button @click="navigate({ page: 'editor', edit: active })"><Icon name="edit" />编辑</button>
              <button
                :disabled="busy"
                :class="{ primary: !active.enabled }"
                @click="change(active, active.enabled ? 'pause' : 'enable')"
              >
                <Icon :name="active.enabled ? 'pause' : 'go'" />{{ active.enabled ? '暂停' : '启用' }}订阅
              </button>
            </template>
          </div>
        </div>
        <div class="metrics">
          <div>
            <small>累计保存</small><strong>{{ active.saved }} <small>个</small></strong>
          </div>
          <div>
            <small>跳过重复</small><strong>{{ active.skipped }} <small>个</small></strong>
          </div>
          <div>
            <small>已保存大小</small><strong>{{ bytes(active.bytes) }}</strong>
          </div>
        </div>
        <div v-if="active.issue" class="alert">
          <span class="grow break">{{ active.issue }}</span>
          <button v-if="active.blockedCount" :disabled="busy" class="link" @click="review(active.id)">核对主帖</button>
        </div>
        <div class="info" v-if="active.review">
          <Icon name="refresh" />
          <div class="grow">
            <strong>{{ active.review }} 条主帖待自动复查</strong
            >{{ active.enabled ? '暂时无法读全，系统会在执行时段复查。' : '订阅恢复后继续。' }}
          </div>
          <button class="link" :disabled="busy" @click="review(active.id)">查看原因</button>
        </div>
        <div class="spread spaced">
          <h3>订阅内容</h3>
          <div class="actions">
            <span class="status" :class="stateColor(active.state)">{{ subStates[active.state] }}</span>
            <button class="link" @click="selected = active.id; browsing = active">
              浏览匹配帖子<Icon name="right" />
            </button>
          </div>
        </div>
        <dl class="spaced">
          <dt>下载范围</dt>
          <dd>{{ content(active) }}</dd>
          <dt>起始范围</dt>
          <dd>{{ rangeLabel(active) }}</dd>
          <template v-if="active.filter"
            ><dt>主帖包含</dt>
            <dd>{{ active.filter }}</dd></template
          >
          <dt>执行时段</dt>
          <dd>{{ timeRange(active) }}</dd>
          <dt>保存目录</dt>
          <dd>{{ active.dir }}</dd>
          <dt>重复文件</dt>
          <dd>{{ dupNames[active.dup] }}</dd>
        </dl>
        <hr />
        <div class="spread">
          <h3>最近动态</h3>
          <button class="link" @click="navigate({ page: 'task', ruleId: active.id, ruleName: active.name })">
            查看下载记录<Icon name="right" />
          </button>
        </div>
        <div class="trace">
          <template v-if="active.checkPending && active.enabled">
            <span>手动检查</span><span role="status">已请求，等待读取结果…</span>
          </template>
          <template v-else-if="active.lastCheck">
            <time>{{ stamp(active.lastCheck.at) }}</time>
            <span class="break" role="status">手动检查 · {{ checkSummary(active.lastCheck) }}</span>
          </template>
          <template v-if="active.lastAt"
            ><time>{{ stamp(active.lastAt) }}</time
            ><span>累计检查 {{ active.checked }} 条主帖</span></template
          >
          <template v-if="active.latest"
            ><time>{{ stamp(active.latest.updated) }}</time
            ><span
              >{{ active.latest.title }} · {{ taskStates[active.latest.state] }} ·
              {{ taskProgress(active.latest) }}</span
            ></template
          >
        </div>
        <div class="spread spaced">
          <span class="sub">{{
            !active.enabled
              ? '已停止检查新内容'
              : active.rateLimited
                ? 'Telegram 限流，最早 ' + stamp(active.nextAt) + ' 复查 · 北京时间'
              : active.checkPending
                ? '正在等待检查结果'
              : active.busy || active.state === 'scanning'
                ? '正在检查…'
                : active.nextAt
                  ? '下次检查 ' + stamp(active.nextAt) + ' · 北京时间'
                  : '等待下一次检查'
          }}</span>
          <button
            class="link"
            v-if="active.enabled && !active.rateLimited && !active.checkPending && !active.busy && !['scheduled', 'scanning'].includes(active.state)"
            :disabled="busy"
            @click="change(active, 'check')"
          >
            立即检查
          </button>
          <button
            class="link"
            v-else-if="!active.enabled && !archived"
            :disabled="busy"
            @click="change(active, 'archive')"
          >
            归档订阅
          </button>
        </div>
      </section>
    </div>
    <RulePosts v-if="browsing" :rule="browsing" @close="browsing = undefined" />
    <Modal v-if="reviews" title="主帖复查" @close="reviews = undefined">
      <p>请先检查需要核对的来源权限。其他主帖继续处理，暂时未读全的会自动复查。时间均为北京时间。</p>
      <p v-if="!reviews.length">暂无未处理的主帖。</p>
      <div v-for="(row, i) in reviews" :key="i" class="break">
        <strong>{{ row.title || '主帖 ' + row.messageId }}</strong>
        <span class="status" :class="{ warn: row.manual }">{{ row.manual ? '需要核对' : '自动复查' }}</span>
        <p>{{ row.reason || '原因尚未确认' }} · {{ active?.enabled ? '最早 ' + stamp(row.nextAt) + ' 复查' : '订阅已暂停' }}</p>
      </div>
    </Modal>
  </section>
</template>
