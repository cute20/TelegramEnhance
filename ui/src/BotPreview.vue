<script setup lang="ts">
import { onUnmounted, ref, shallowRef, computed, watch } from 'vue'
import type { BotPage, Media, Kind } from './models'
import type { Picked } from './form'
import { unique } from './logic'
import { useWorkspaceApi, confirmAction, message, Unconfirmed } from './session'
import FileSelection from './FileSelection.vue'
const api = useWorkspaceApi()
const props = defineProps<{ source: string; kinds: Kind[]; enabled: boolean }>()
const emit = defineEmits<{ selection: [value: Picked | null]; reading: [value: boolean] }>()
type CheckedPage = BotPage & { controlMessageId?: string; replacedMessageId?: string }
const output = shallowRef<CheckedPage>()
const entry = ref(''),
  auto = ref(false),
  stopped = ref(false),
  busy = ref(false),
  error = ref(''),
  unknown = ref(false)
const pages = ref(0),
  wait = ref(0),
  files = shallowRef<Media[]>([]),
  marked = shallowRef<Media[]>([])
const checkingMessage = ref('')
const changeNotice = ref('')
const matching = computed(() => files.value.filter((f) =>
  f.messageId !== checkingMessage.value && props.kinds.includes(f.kind),
))
let timer: ReturnType<typeof setTimeout> | undefined
let epoch = 0
const hasEntry = computed(() => props.source.includes('?start='))
function stop() {
  stopped.value = true
  auto.value = false
}
function clear() {
  epoch++
  clearTimeout(timer)
  output.value = undefined
  waiting(0)
  files.value = []
  marked.value = []
  checkingMessage.value = ''
  changeNotice.value = ''
  pages.value = 0
  error.value = ''
  unknown.value = false
  entry.value = ''
  busy.value = false
}
function waiting(sec: number) {
  clearTimeout(timer)
  wait.value = sec
  if (sec > 0) timer = setTimeout(() => waiting(sec - 1), 1000)
  else if (
    auto.value &&
    !stopped.value &&
    output.value &&
    (output.value.hasNext || output.value.waiting) &&
    !unknown.value
  ) {
    timer = setTimeout(() => {
      if (auto.value && !stopped.value) void read(output.value?.waiting ? 'check' : 'next')
    }, 250)
  }
}
watch(() => props.source, clear)
watch(
  () => props.enabled,
  (x) => {
    if (!x) {
      stop()
      entry.value = ''
    }
  },
)
watch([marked, entry, output], () => {
  const page = output.value
  emit(
    'selection',
    !page
      ? null
      : {
          files: marked.value,
          title: page.title,
          source: page.title,
          entry: hasEntry.value ? props.source : entry.value.trim() || undefined,
          partial: page.hasNext || page.waiting || !!page.warning || !!checkingMessage.value,
        },
  )
})
watch(busy, (x) => emit('reading', x))
async function read(step: 'read' | 'check' | 'next' = 'read') {
  if (busy.value || !props.source.trim()) return
  const seq = epoch
  if (
    step === 'read' &&
    auto.value &&
    !(await confirmAction(
      '允许自动翻页？',
      '系统会向原机器人点击下一页，逐页采集。你可以随时停止，不会自动下载。',
      '允许自动翻页',
    ))
  )
    return
  if (epoch !== seq) return
  if (step === 'read') {
    stopped.value = false
    unknown.value = false
  }
  busy.value = true
  error.value = ''
  try {
    if (step === 'next' && output.value?.controlMessageId) {
      // A bot can replace the file behind the button itself. Until its
      // response is confirmed, never submit that message's old selection.
      checkingMessage.value = output.value.controlMessageId
      marked.value = marked.value.filter((f) => f.messageId !== checkingMessage.value)
    }
    const res = await api<CheckedPage>('bot', { source: props.source.trim(), token: output.value?.token, step })
    if (seq !== epoch) return
    if (output.value && step !== 'read' && res.botId !== output.value.botId)
      throw new Error('机器人身份发生变化，已停止翻页。请核对原机器人。')
    output.value = res
    unknown.value = false
    if (res.timedOut) stop()
    if (!res.waiting) {
      checkingMessage.value = ''
      if (step === 'read') {
        files.value = []
        marked.value = []
        pages.value = 0
        changeNotice.value = ''
      }
      const incoming = new Map(res.items.map((f) => [f.id, f]))
      const replaced = new Set<string>()
      if (res.replacedMessageId) replaced.add(res.replacedMessageId)
      for (const old of files.value) {
        const next = incoming.get(old.id)
        if (next && (old.uniqueId !== next.uniqueId || old.size !== next.size || old.kind !== next.kind))
          replaced.add(old.messageId)
      }
      if (replaced.size) {
        stop()
        files.value = files.value.filter((f) => !replaced.has(f.messageId))
        marked.value = marked.value.filter((f) => !replaced.has(f.messageId))
        changeNotice.value = '机器人已修改原消息，旧文件无法再从原消息确认，已移除并停止自动翻页。请核对当前文件后手动勾选。'
      }
      const merged = unique([...files.value, ...res.items])
      if (merged.length !== files.value.length || replaced.size) pages.value++
      files.value = merged
    }
    waiting(res.waitSeconds || 0)
  } catch (err) {
    if (seq !== epoch) return
    if (step === 'next' && err instanceof Unconfirmed) unknown.value = true
    error.value = message(err)
    stop()
  } finally {
    if (seq === epoch) busy.value = false
  }
}
onUnmounted(() => {
  stop()
  clearTimeout(timer)
  epoch++
})
defineExpose({ stop, read })
</script>
<template>
  <div class="stack">
    <p class="info">请先在 Telegram 中打开资源。这里仅读取当前回复，不会发送资源口令。</p>
    <label v-if="!hasEntry" class="field"
      >原资源入口（选填）<input
        type="password"
        autocomplete="off"
        maxlength="4096"
        v-model="entry"
        placeholder="含 start 参数的链接或完整资源口令"
      /><small>与任务一起加密保存，只用于失效后的原文件恢复。</small></label
    >
    <p v-else>已识别原资源入口，创建任务时会加密保存。</p>
    <label class="choice" v-if="!output"
      ><input type="checkbox" v-model="auto" :disabled="busy" />从当前页自动翻页，直到末页</label
    >
    <p v-if="error" class="alert" role="alert">{{ error }}</p>
    <div v-if="output" class="stack">
      <h3>{{ output.title }} · 已读取 {{ pages }} 页，发现 {{ files.length }} 项</h3>
      <p class="alert" v-if="output.warning">{{ output.warning }}</p>
      <p class="alert" v-if="changeNotice" role="status">{{ changeNotice }}</p>
      <p class="info" v-if="checkingMessage" role="status">
        包含翻页按钮的原消息可能会被替换。核对前，原消息的文件已暂时移出选择。
      </p>
      <p v-if="wait > 0 && (output.waiting || output.hasNext)" role="status">
        {{ wait }} 秒后可{{ output.waiting ? '核对结果' : '翻页' }}
      </p>
      <p class="alert" v-if="output.timedOut">本次等待已超时，自动翻页已停止。请核对这次请求的结果。</p>
      <p v-if="!output.waiting && !output.hasNext">未发现下一页按钮。</p>
      <div class="actions">
        <button v-if="auto && (output.waiting || output.hasNext)" type="button" @click="stop">
          停止翻页并保留已读
        </button>
        <button
          v-else-if="output.waiting || unknown"
          type="button"
          :disabled="busy || wait > 0"
          @click="read('check')"
        >
          核对本次结果
        </button>
        <button v-else-if="output.hasNext" type="button" :disabled="busy || wait > 0" @click="read('next')">
          {{ output.nextLabel || '读取下一页' }}
        </button>
        <button v-if="(error && !unknown) || output.timedOut" type="button" :disabled="busy" @click="read()">重新读取当前页</button>
      </div>
      <FileSelection :files="matching" v-model="marked" />
    </div>
    <button class="primary" type="button" v-else :disabled="busy || !source.trim()" @click="read()">
      {{ busy ? '读取中…' : '读取当前页' }}
    </button>
  </div>
</template>
