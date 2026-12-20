<script setup lang="ts">
import { ref, shallowRef } from 'vue'
import { confirmAction, message, route, toast, useBusy, usePoll, useWorkspaceApi } from './session'
import { stamp } from './logic'
import type { Scan } from './models'
import Modal from './Modal.vue'

const emit = defineEmits<{ resume: [scan: Scan] }>()
const api = useWorkspaceApi()
const { busy, error, run } = useBusy()
const drafts = shallowRef<Scan[]>([])
const opened = ref(false)
const loadError = ref('')

async function refresh() {
  try {
    const { items } = await api<{ items: Scan[] }>('scans', { summary: true, kind: 'import' })
    drafts.value = items.filter(s => s.kind === 'import')
    loadError.value = ''
  } catch (err) {
    loadError.value = message(err)
  }
}
usePoll('library', async () => {
  if (!opened.value && !busy.value) await refresh()
}, 12000)

function resume(draft: Scan) {
  void run(async () => {
    const { items } = await api<{ items: Scan[] }>('scans', { id: draft.id })
    const saved = items.find(s => s.kind === 'import' && s.id === draft.id)
    if (!saved?.snapshot) throw new Error('这份草稿已变化，请重新打开收录草稿。')
    if (route.value.page === 'library') emit('resume', saved)
  })
}
function discard(draft: Scan) {
  void run(async () => {
    if (!await confirmAction('丢弃这份收录草稿？', '仅清除本次勾选和读取进度。已收录的主帖和 Telegram 原帖都会保留。', '丢弃草稿')) return
    await api('forgetScan', { id: draft.id })
    drafts.value = drafts.value.filter(s => s.id !== draft.id)
    if (!drafts.value.length) opened.value = false
    toast('已丢弃收录草稿。')
  })
}
</script>
<template>
  <button v-if="drafts.length || loadError" class="link" @click="opened = true">
    收录草稿<template v-if="drafts.length">（{{ drafts.length }}）</template>
  </button>
  <Modal v-if="opened" title="收录草稿" :busy="busy" header-close-only @close="opened = false; error = ''">
    <p>勾选的帖子会保存在这里。点「继续选帖」可完成收录或核对上次的收录结果。</p>
    <div v-if="loadError" class="alert" role="alert">
      {{ loadError }}<button :disabled="busy" @click="run(refresh)">重新读取</button>
    </div>
    <p v-else-if="!drafts.length">暂无收录草稿。</p>
    <p v-if="error" class="alert" role="alert">{{ error }}</p>
    <div v-for="draft in drafts" :key="draft.id" class="spread line draft">
      <div class="grow break">
        <strong>{{ draft.title.replace(/^导入 · /, '') }}</strong>
        <p v-if="draft.progress?.postTitle">{{ draft.progress.postTitle }}</p>
        <small class="block">
          <template v-if="draft.progress">已选 {{ draft.progress.selected }} 帖 · </template>
          {{ stamp(draft.updated) }} 保存
        </small>
        <small v-if="draft.progress?.unconfirmed" class="status warn">有 {{ draft.progress.unconfirmed }} 帖待核对收录结果</small>
      </div>
      <div class="actions">
        <button :disabled="busy" @click="resume(draft)">继续选帖</button>
        <button :disabled="busy" class="ghost" @click="discard(draft)">丢弃草稿</button>
      </div>
    </div>
  </Modal>
</template>

<style scoped>
.draft { flex-wrap: wrap; }
.draft .grow { flex-basis: 190px; }
</style>
