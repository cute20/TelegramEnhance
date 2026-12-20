<script setup lang="ts">
import { computed, nextTick, onUnmounted, ref, shallowRef, watch } from 'vue'
import {
  useWorkspaceApi,
  back,
  confirmAction,
  navigate,
  route,
  status,
  toast,
  useBusy,
  useCreation,
} from './session'
import {
  bytes,
  conflictPrompt,
  content,
  type DirectoryCheck,
  type RuleConflicts,
  downloadEstimate,
  dupNames,
  isPostLink,
  mediaKinds,
  rangeLabel,
  scopeChanged,
  timeRange,
} from './logic'
import { initialForm, type Form, type Picked } from './form'
import type { Route, Rule, SourceKind, Subscription, Task } from './models'
import Icon from './Icon.vue'
import Modal from './Modal.vue'
import ChannelInput from './ChannelInput.vue'
import SourcePreview from './SourcePreview.vue'
import BotPreview from './BotPreview.vue'

const api = useWorkspaceApi()
const props = defineProps<{ initial: Route }>()
const emit = defineEmits<{ discard: [] }>()
const preferred = status.value!.prefs
const edit = props.initial.edit,
  once = !!props.initial.once
const form = ref<Form>(initialForm(props.initial, preferred.dir, preferred.dup))
const prior: Partial<Record<SourceKind, Form>> = {}
const { busy, run, error } = useBusy()
const { create, lookup, unresolved } = useCreation()
const preview = ref<InstanceType<typeof SourcePreview>>(),
  bot = ref<InstanceType<typeof BotPreview>>()
const picked = shallowRef<Picked | null>(null)
const reading = ref(false),
  scopeModal = ref(false),
  rescan = ref(false),
  dirty = ref(!!props.initial.scan)
const advanced = ref(!!(form.value.start || form.value.filter))
const currentKind = computed(() => form.value.kind)
const sourceTypes = { channel: '频道', post: '指定主帖', bot: '机器人' }
const fresh = computed(() => currentKind.value === 'post' && !once && form.value.range === 'new')
const botMode = computed(() => currentKind.value === 'bot')
const fixed = computed(() => currentKind.value === 'post')
const changed = computed(() => !!edit && scopeChanged(edit, form.value as Rule))
const directoryInfo = ref('')
watch(
  () => form.value.dir,
  () => (directoryInfo.value = ''),
)
const readButtons = ref<HTMLElement>(),
  summary = ref<HTMLElement>()
const botKinds = computed(() => form.value.comments.map((k) => mediaKinds[k]).join('、'))
const fileCount = computed(() => picked.value?.files.length ?? 0)
const total = computed(() => picked.value?.files.reduce((s, f) => s + f.size, 0) ?? 0)
const hasMedia = computed(() => !!(form.value.main.length || form.value.comments.length))
const cannotStart = computed(() => busy.value || unresolved.value || reading.value)
const range = computed(() => {
  const s = form.value
  if (botMode.value) return '机器人回复'
  if (!once) return rangeLabel(s as Rule)
  if (fixed.value) return '仅此主帖'
  return s.range === 'month'
    ? '最近 30 天'
    : s.range === 'all'
      ? '全部可读历史'
      : (s.from || '不限') + ' 至 ' + (s.to || '不限')
})
const note = computed(() => {
  if (once) return fixed.value ? '只读取这条主帖及所选评论。' : '按主帖发布日期筛选，含首尾日，使用北京时间。'
  if (fresh.value) return '只跟踪启用后的新评论，不下载已有附件或评论。'
  if (fixed.value) return '仅下载指定主帖的所选文件，并持续检查新增评论。'
  return form.value.range === 'new'
    ? '仅处理启用后发布的新帖及其评论，不回扫频道历史。'
    : '会补查范围内的旧帖并跟踪其新增评论，实际文件总量未知。'
})
watch(
  form,
  () => {
    dirty.value = true
    error.value = ''
  },
  { deep: true },
)
watch(fresh, (v) => {
  if (v) form.value.main = []
})
watch(
  () => form.value.source,
  (source) => {
    if (currentKind.value === 'channel' && !edit && isPostLink(source)) {
      switchSource('post', source)
      toast('已识别为主帖链接，范围限定为这一条主帖。')
    }
  },
)
function stop() {
  preview.value?.stop()
  bot.value?.stop()
  if (botMode.value && form.value.source.includes('?')) form.value.source = ''
}
defineExpose({ once, stop, dirty, cannotLeave: computed(() => busy.value || unresolved.value) })
function switchSource(kind: SourceKind, source?: string) {
  if (edit || kind === currentKind.value) return
  const prev = form.value
  prior[prev.kind] = { ...prev, source: source || prev.kind === 'bot' ? '' : prev.source }
  form.value = {
    ...(prior[kind] ?? {
      ...prev,
      kind,
      source: '',
      main: kind === 'bot' ? [] : prev.main,
      comments:
        kind === 'bot'
          ? ['video', 'photo', 'audio', 'document', 'other']
          : prev.comments.length
            ? prev.comments
            : ['video'],
      range: once && kind === 'channel' ? 'month' : 'new',
      filter: '',
    }),
    dir: prev.dir,
    dup: prev.dup,
    name: prev.name,
  }
  if (source) form.value.source = source
  picked.value = null
}
async function cancel() {
  if (unresolved.value) return
  if (
    dirty.value &&
    !(await confirmAction(
      '放弃这份草稿？',
      '未提交的更改将丢失。已保存的扫描进度可从下载任务继续。',
      '放弃更改',
    ))
  )
    return
  emit('discard')
  back(once ? 'task' : 'sub')
}
function validate(full = true) {
  const s = form.value
  if (!s.source.trim())
    throw new Error(botMode.value ? '请输入机器人用户名或原资源链接。' : '请填写来源，或从已有频道中选择。')
  if (fixed.value && !isPostLink(s.source))
    throw new Error('请填写完整主帖链接，如 https://t.me/频道名/消息编号。')
  if (!hasMedia.value) throw new Error('至少选择一种要下载的媒体。')
  if (once && s.kind === 'channel' && s.range === 'new') {
    if (!s.from && !s.to) throw new Error('请至少填写一个日期。')
    if (s.from && s.to && s.from > s.to) throw new Error('开始日期不能晚于结束日期。')
  }
  if (!full) return
  if (!s.dir.trim()) throw new Error('请填写本地保存目录。')
  if ((s.start || s.end) && (!s.start || !s.end || s.start === s.end))
    throw new Error('请填写不同的开始与结束时间，或同时留空。')
}
watch(reading, (v) => {
  if (!v && route.value === props.initial && !botMode.value)
    void nextTick(() => readButtons.value?.scrollIntoView({ block: 'start' }))
})
function test() {
  if (once && !fixed.value && preview.value?.loaded) {
    readButtons.value?.scrollIntoView({ block: 'start' })
    return
  }
  void run(async () => {
    validate(false)
    preview.value?.read()
    await nextTick()
    readButtons.value?.scrollIntoView({ block: 'nearest' })
  })
}
function focusError() {
  void nextTick(() => {
    summary.value?.focus()
    summary.value?.scrollIntoView({ block: 'nearest' })
  })
}
watch(error, (msg) => {
  if (msg) focusError()
})
async function dirStatus(selection?: Picked) {
  const d = await api<DirectoryCheck>('checkDir', {
    dir: form.value.dir,
    ...(selection ? { media: selection.files, dup: form.value.dup } : {}),
  })
  directoryInfo.value =
    (d.exists ? '' : '首次保存时将创建目录。') +
    '可用空间 ' +
    bytes(d.freeBytes) +
    '。' +
    (d.nonEmpty ? '目录中已有文件，未收录过的文件可能被再次下载，同名时会另存。' : '')
  return directoryInfo.value + downloadEstimate(d)
}
function finish(id: string) {
  dirty.value = false
  emit('discard')
  navigate({ page: once ? 'task' : 'sub', id }, false)
}
function queue() {
  void run(async () => {
    validate()
    const p = picked.value
    if (!p?.files.length) throw new Error('请先预览并选择要下载的文件。')
    bot.value?.stop()
    const info = await dirStatus(p)
    const warn = p.partial ? '有部分内容尚未读全，本次仅处理已勾选项。' : ''
    if (
      !(await confirmAction(
        '确认下载所选文件？',
        warn +
          fileCount.value +
          ' 项 · ' +
          bytes(total.value) +
          '。' +
          dupNames[form.value.dup] +
          '。保存到 ' +
          form.value.dir +
          '。' +
          info,
        '确认加入队列',
      ))
    )
      return
    await preview.value?.save()
    await create<Task>(
      'create',
      {
        title: p.title,
        source: p.source,
        dir: form.value.dir,
        dup: form.value.dup,
        media: p.files,
        entry: p.entry,
      },
      (t) => {
        if (p.scanId)
          void api('forgetScan', { id: p.scanId }).catch(() => toast('下载已创建，仍可核对原选帖记录。'))
        toast('已找到下载批次，共 ' + t.count + ' 项')
        finish(t.id)
      },
    )
  })
}
function save(enable: boolean, confirmed = false) {
  void run(async () => {
    validate()
    if (changed.value && !confirmed) {
      rescan.value = false
      scopeModal.value = true
      return
    }
    scopeModal.value = false
    const s = form.value
    const info = await dirStatus()
    if (
      !edit &&
      enable &&
      s.range === 'all' &&
      !(await confirmAction(
        '确定补查已有内容？',
        note.value + ' 保存到 ' + s.dir + '。' + info,
        '启用并补查',
      ))
    )
      return
    const rule: Rule = {
      id: s.id,
      revision: s.revision,
      name: s.name.trim(),
      source: s.source.trim(),
      kind: fixed.value ? 'post' : 'channel',
      range: s.range,
      main: s.main,
      comments: s.comments,
      filter: s.filter.trim(),
      dir: s.dir,
      dup: s.dup,
      start: s.start,
      end: s.end,
      enabled: edit ? edit.enabled : enable,
    }
    if (!edit || changed.value || edit.dir !== rule.dir || edit.dup !== rule.dup) {
      const conflicts = await api<RuleConflicts>('rules', { candidate: rule })
      const prompt = conflictPrompt(conflicts, rule.dup)
      if (prompt) {
        if (!(await confirmAction(prompt.title, prompt.body, prompt.accept))) return
        if (prompt.existing) return finish(prompt.existing)
      }
    }
    await create<Subscription>('saveRule', { rule, rescan: rescan.value }, (r) => {
      toast(edit ? '订阅已更新' : r.enabled ? '已启用新订阅' : '已保存，尚未启用')
      finish(r.id)
    })
  })
}
function guard(e: BeforeUnloadEvent) {
  if (dirty.value) {
    e.preventDefault()
    e.returnValue = true
  }
}
window.addEventListener('beforeunload', guard)
onUnmounted(() => window.removeEventListener('beforeunload', guard))
</script>
<template>
  <section>
    <button class="ghost back" :disabled="cannotStart" @click="cancel"><Icon name="back" />返回</button>
    <header>
      <div>
        <h1>{{ edit ? '编辑订阅' : once ? '新建下载' : '新建订阅' }}</h1>
        <p>{{ once ? '只下载这次选中的文件。' : '设置一次，后台会按范围检查后续内容。' }}</p>
      </div>
    </header>
    <form id="editForm" class="layout editor" autocomplete="off" @submit.prevent>
      <div class="box">
        <div class="pad stack">
          <div class="spread">
            <h3 class="sectionTitle"><Icon name="sub" />{{ once ? '下载来源' : '订阅来源' }}</h3>
            <small v-if="edit">来源已固定，更换来源请新建订阅</small>
            <div class="tabs" v-else>
              <template v-for="(label, key) in sourceTypes" :key="key">
                <button
                  type="button"
                  v-if="key !== 'bot' || once"
                  :disabled="cannotStart"
                  :aria-pressed="currentKind === key"
                  :class="{ on: currentKind === key }"
                  @click="switchSource(key)"
                >
                  {{ label }}
                </button>
              </template>
            </div>
          </div>
          <fieldset class="form-stack" :disabled="cannotStart">
            <ChannelInput v-if="currentKind === 'channel'" :readonly="!!edit" v-model="form.source" />
            <label v-else-if="fixed" class="field"
              >主帖链接<input
                :readonly="!!edit"
                v-model.trim="form.source"
                maxlength="2048"
                placeholder="https://t.me/频道名/消息编号"
            /></label>
            <label class="field" v-else
              >机器人用户名、私聊 ID 或原资源链接<input
                type="password"
                autocomplete="off"
                v-model.trim="form.source"
                maxlength="2048"
                placeholder="@机器人或原资源链接"
            /></label>
            <template v-if="!botMode">
              <label class="field" v-if="!once || !fixed"
                >{{ once ? '读取范围' : '从哪里开始' }}
                <select v-model="form.range">
                  <option value="new">
                    {{ once ? '指定日期' : fixed ? '仅跟踪新增评论' : '仅跟踪新帖' }}
                  </option>
                  <option v-if="!fixed" value="month">{{ once ? '最近 30 天' : '最近 30 天及新帖' }}</option>
                  <option value="all">
                    {{ once ? '全部可读历史' : fixed ? '含现有内容及新增评论' : '全部历史及新帖' }}
                  </option>
                </select>
              </label>
              <div class="grid" v-if="once && !fixed && form.range === 'new'">
                <label class="field">开始日期<input type="date" v-model="form.from" /></label>
                <label class="field">结束日期<input type="date" v-model="form.to" /></label>
              </div>
              <p class="sub">{{ note }}</p>
            </template>
          </fieldset>
        </div>
        <div class="pad stack">
          <h3 class="sectionTitle"><Icon name="filter" />下载内容</h3>
          <fieldset v-if="!fresh && !botMode" :disabled="cannotStart">
            <legend>主帖附件</legend>
            <div class="chips">
              <label v-for="(label, key) in mediaKinds" :key="key"
                ><input type="checkbox" v-model="form.main" :value="key" />{{ label }}</label
              >
            </div>
          </fieldset>
          <fieldset :disabled="cannotStart">
            <legend>{{ botMode ? '文件类型' : '评论区媒体' }}</legend>
            <div class="chips">
              <label v-for="(label, key) in mediaKinds" :key="key"
                ><input type="checkbox" v-model="form.comments" :value="key" />{{ label }}</label
              >
            </div>
          </fieldset>
          <small :class="{ bad: !hasMedia }">{{
            !hasMedia
              ? '请至少选一种媒体。'
              : fresh || botMode
                ? '只下载勾选的类型。'
                : '留空表示不下载该部分。主帖与评论至少选一项。'
          }}</small>
        </div>
        <fieldset class="pad stack form-stack" :disabled="busy || unresolved">
          <div class="grid">
            <label class="field">本地目录<input v-model.trim="form.dir" required maxlength="400" /></label>
            <label v-if="!once" class="field"
              >订阅名称（可选）<input v-model="form.name" maxlength="80" placeholder="留空自动命名"
            /></label>
          </div>
          <details :open="advanced">
            <summary>更多设置</summary>
            <div class="stack">
              <label v-if="currentKind === 'channel'" class="field"
                >主帖包含的标签或关键词<input
                  v-model="form.filter"
                  :disabled="reading"
                  maxlength="512"
                  placeholder="空格分隔，需全部满足"
                /><small>只匹配主帖文字。#旅行 精确匹配标签，旅行 匹配关键词。</small></label
              >
              <label class="field"
                >重复文件<select v-model="form.dup">
                  <option v-for="(v, k) in dupNames" :key="k" :value="k">{{ v }}</option>
                </select></label
              >
              <template v-if="!once">
                <div class="grid">
                  <label class="field">开始时间<input type="time" v-model="form.start" /></label
                  ><label class="field">结束时间<input type="time" v-model="form.end" /></label>
                </div>
                <small>北京时间，同时留空为全天。结束早于开始时跨午夜。</small>
              </template>
            </div>
          </details>
        </fieldset>
        <div class="pad stack" ref="readButtons">
          <BotPreview
            v-if="botMode"
            ref="bot"
            :source="form.source"
            :kinds="form.comments"
            :enabled="route === initial"
            @selection="picked = $event"
            @reading="reading = $event"
          />
          <SourcePreview
            v-else
            :key="currentKind"
            ref="preview"
            :form="form"
            :once="once"
            :scan="initial.scan"
            @selection="picked = $event"
            @reading="reading = $event"
          />
          <button
            type="button"
            v-if="once && fileCount"
            :disabled="cannotStart"
            class="primary mobile-only"
            @click="queue"
          >
            下载已选 {{ fileCount }} 项
          </button>
        </div>
      </div>
      <section class="box pad sticky stack">
        <h3>{{ once ? '本次下载' : '订阅预览' }}</h3>
        <dl>
          <dt>来源</dt>
          <dd>{{ botMode ? '机器人' : preview?.title || form.source || '待选择' }}</dd>
          <dt>范围</dt>
          <dd>{{ range }}</dd>
          <dt>下载内容</dt>
          <dd>{{ botMode ? botKinds : content(form) }}</dd>
          <template v-if="form.filter"
            ><dt>主帖包含</dt>
            <dd>{{ form.filter }}</dd></template
          >
          <dt>重复文件</dt>
          <dd>{{ dupNames[form.dup] }}</dd>
          <dt>保存到</dt>
          <dd>{{ form.dir || '待填写' }}</dd>
          <template v-if="!once"
            ><dt>时段</dt>
            <dd>{{ timeRange(form) }}</dd></template
          >
          <template v-if="once && fileCount"
            ><dt>已选</dt>
            <dd>{{ fileCount }} 项 · {{ bytes(total) }}</dd></template
          >
        </dl>
        <div>
          <button
            type="button"
            class="link"
            :disabled="cannotStart || !form.dir.trim()"
            @click="
              run(async () => {
                await dirStatus()
              })
            "
          >
            检查保存位置</button
          ><small class="block" role="status">{{ directoryInfo }}</small>
        </div>
        <div class="info" v-if="edit">
          {{
            changed
              ? '范围已变化。保存前可选择是否补查历史。'
              : '保留订阅状态和扫描位置。新目录与重复策略只用于后续批次。'
          }}
        </div>
        <div class="alert" v-if="error" role="alert" tabindex="-1" ref="summary">{{ error }}</div>
        <div class="actions">
          <button type="button" v-if="unresolved" class="primary" :disabled="busy" @click="run(lookup)">
            查询创建结果
          </button>
          <template v-else>
            <button
              type="button"
              v-if="!botMode"
              :class="once && !picked ? 'primary' : 'link'"
              :disabled="cannotStart"
              @click="test"
            >
              {{
                reading
                  ? '读取中…'
                  : !once
                    ? '试匹配'
                    : !preview?.loaded
                      ? '预览并选文件'
                      : fixed
                        ? '重新读取'
                        : '查看选帖'
              }}
            </button>
            <button
              type="button"
              v-if="once"
              class="primary"
              :disabled="cannotStart || !fileCount"
              @click="queue"
            >
              下载已选项
            </button>
            <template v-else
              ><button type="button" class="primary" :disabled="cannotStart" @click="save(true)">
                {{ edit ? '保存更改' : '保存并启用' }}</button
              ><button type="button" v-if="!edit" :disabled="cannotStart" @click="save(false)">
                保存为暂停
              </button></template
            >
          </template>
        </div>
        <small role="status" v-if="busy">请稍候，正在核对…</small>
      </section>
    </form>
    <Modal title="应用新的筛选范围" v-if="scopeModal" @close="scopeModal = false">
      <p>不改变已有批次和已保存文件。选择更新后的处理起点。</p>
      <label class="choice"><input type="radio" v-model="rescan" :value="false" />只影响之后的内容</label>
      <label class="choice" v-if="form.range !== 'new'"
        ><input type="radio" v-model="rescan" :value="true" />按新范围补查已有内容</label
      >
      <template #actions><button class="primary" @click="save(false, true)">确认更改</button></template>
    </Modal>
  </section>
</template>
