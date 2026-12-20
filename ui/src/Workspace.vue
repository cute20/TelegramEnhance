<script setup lang="ts">
import { computed, nextTick, ref, watch, watchEffect } from 'vue'
import { liveScan } from './session'
import { status, route, loadingError, refresh, navigate, drafts, draftFor, blocked, useWorkspaceApi, useBusy, toast } from './session'
import { navNames } from './logic'
import { displaySetting, theme } from './appearance'
import type { Channel } from './models'
import Icon from './Icon.vue'
import Preferences from './Preferences.vue'
import Tasks from './Tasks.vue'
import Subscriptions from './Subscriptions.vue'
import Library from './Library.vue'
import Editor from './Editor.vue'
defineEmits<{ quit: [] }>()
const current = computed(() => status.value!)
const api = useWorkspaceApi()
const delivery = useBusy()
function checkPrevious() {
  const receipt = current.value.pendingWrite
  if (!receipt) return
  void delivery.run(async () => {
    const result = await api<{id?:string;rule?:boolean}>('acknowledge', { operationId: receipt.operationId })
    if (result.id) {
      await navigate({ page: result.rule ? 'sub' : 'task', id: result.id }, false)
      toast(result.rule ? '已找到上次保存的订阅。' : '已找到上次创建的批次，无需重复下载。')
    } else toast('当前没有对应记录，请先检查已有下载和订阅。')
    await refresh()
  })
}
const nav = ['library', 'task', 'sub'] as const
const active = computed(() =>
  route.value.page === 'editor' ? (route.value.once ? 'task' : 'sub') : route.value.page,
)
const visited = ref(new Set<string>())
const slots = Object.values(drafts)
const pending = computed(() =>
  slots.flatMap((slot) => (slot.value && slot.value !== route.value ? [slot.value] : [])),
)
const editors = ref<InstanceType<typeof Editor>[]>([])
const avatar = computed(() => Array.from(current.value.displayName || 'T')[0])
const sidebar = displaySetting('sidebar', ['open', 'rail'])
const rail = computed(() => sidebar.value === 'rail')
const sideLabel = computed(() => rail.value ? '展开侧栏' : '收起侧栏')
const themeLabel = computed(() => theme.value === 'light' ? '切换到深色模式' : '切换到浅色模式')
const channels = ref<Channel[]>([])
const libraryChannel = ref('')
function chooseChannel(id: string) {
  libraryChannel.value = libraryChannel.value === id ? '' : id
  window.scrollTo({ top: 0 })
}
function switchTheme() {
  theme.value = theme.value === 'light' ? 'dark' : 'light'
}
watchEffect(() => {
  blocked.value = editors.value.some((e) => e.cannotLeave)
})
watch(
  route,
  (next, previous) => {
    visited.value.add(next.page)
    if (previous?.page === 'editor') {
      const slot = draftFor(previous)
      const editor = editors.value.find((e) => e.once === !!previous.once)
      if (editor && liveScan.value?.draft !== previous) {
        editor.stop()
        if (!editor.dirty && slot.value === previous) slot.value = undefined
      }
    }
    if (next.page === 'editor') draftFor(next).value = next
  },
  { immediate: true },
)
function start() {
  navigate({ page: 'editor', once: true })
}
function showSettings() {
  navigate({ page: 'settings' })
  void nextTick(() => document.getElementById('connection')?.focus())
}
</script>
<template>
  <aside id="sidebar" aria-label="工作区" :class="{ rail }">
    <div class="wordmark">
      <img src="./mark.svg" width="36" height="36" alt="" />
      <span>Telegram 资源台</span>
      <button class="shell-icon" :aria-label="sideLabel" :title="sideLabel"
        @click="sidebar = rail ? 'open' : 'rail'"><Icon name="panel" /></button>
    </div>
    <nav aria-label="主导航">
      <button
        v-for="k in nav"
        :key="k"
        class="way"
        :aria-label="navNames[k]"
        :title="navNames[k]"
        :class="{ on: active === k }"
        :aria-current="active === k ? 'page' : undefined"
        @click="navigate({ page: k }, false)"
      >
        <Icon :name="k" /><span>{{ navNames[k] }}</span><em
          v-if="k === 'task' && current.summary.attention"
          :aria-label="current.summary.attention + ' 项待我处理'"
          >{{ current.summary.attention }}</em
        >
      </button>
    </nav>
    <button class="new-job" title="新建下载" aria-label="新建下载" @click="start">
      <Icon name="plus" /><span>新建下载</span>
    </button>
    <section class="shortcuts" v-if="active === 'library' && channels.length">
      <h2>收录频道 <span>{{ channels.length }}</span></h2>
      <div class="channel-list">
        <button v-for="(channel, index) in channels" :key="channel.id"
          :title="channel.title" :aria-label="'筛选频道 ' + channel.title"
          :aria-pressed="libraryChannel === channel.id" @click="chooseChannel(channel.id)">
          <span class="monogram" :class="'tone-' + index % 5" aria-hidden="true">{{ Array.from(channel.title)[0] }}</span>
          <span class="ellipsis">{{ channel.title }}</span>
          <Icon v-if="libraryChannel === channel.id" name="tick" />
        </button>
      </div>
    </section>
    <div class="system">
      <button class="way quit" aria-label="退出应用" title="退出应用" @click="$emit('quit')">
        <Icon name="power" /><span>退出应用</span>
      </button>
      <button class="way" :class="{ on: active === 'settings' }" aria-label="设置" title="设置"
        :aria-current="active === 'settings' ? 'page' : undefined" @click="showSettings">
        <Icon name="settings" /><span>设置</span>
      </button>
      <button class="shell-icon" :aria-label="themeLabel" :title="themeLabel" @click="switchTheme">
        <Icon :name="theme === 'light' ? 'moon' : 'sun'" />
      </button>
      <div class="profile row" :title="current.displayName ?? current.accountId ?? ''">
        <span class="avatar" aria-hidden="true">{{ avatar }}</span>
        <div class="grow">
          <strong class="ellipsis">{{ current.displayName || current.accountId }}</strong>
          <span class="connection" :class="{ online: current.online }">{{
            current.online ? '已连接' : '等待联网'
          }}</span>
        </div>
      </div>
    </div>
  </aside>
  <main id="main" tabindex="-1">
    <div class="alert banner" v-if="current.pendingWrite && !blocked">
      <div class="grow">上次{{ current.pendingWrite.action === 'create' ? '下载' : '订阅' }}的提交结果尚未核对，请先查询，避免重复提交。
        <p role="alert" v-if="delivery.error.value">{{ delivery.error.value }}</p>
      </div>
      <button :disabled="delivery.busy.value" @click="checkPrevious">核对上次提交</button>
    </div>
    <div class="mobile-head">
      <img src="./mark.svg" width="28" height="28" alt="" />
      <strong>Telegram 资源台</strong>
      <span class="connection" :class="{ online: current.online }">{{ current.online ? '已连接' : '等待联网' }}</span>
      <button class="shell-icon" :aria-label="themeLabel" :title="themeLabel" @click="switchTheme">
        <Icon :name="theme === 'light' ? 'moon' : 'sun'" />
      </button>
      <button class="shell-icon quit" aria-label="退出应用" title="退出应用" @click="$emit('quit')">
        <Icon name="power" />
      </button>
    </div>
    <div role="alert" class="alert banner" v-if="current.backgroundError">
      <span>后台运行异常 · {{ current.backgroundError }}</span>
    </div>
    <div role="alert" class="alert banner" v-if="loadingError">
      <div class="grow">{{ loadingError }} 当前显示的是上次读取的记录。</div>
      <button @click="refresh">重新连接</button>
    </div>
    <div class="alert banner" v-if="!current.online && active !== 'settings'">
      <div class="grow">Telegram 连接尚未就绪，文件和订阅进度保留。</div>
      <button @click="showSettings">检查连接</button>
    </div>
    <div class="info banner" v-for="draft in pending" :key="String(draft.once)">
      <div class="grow" v-if="liveScan?.reading && liveScan.draft === draft">正在读取频道，切换页面不会中断。</div>
      <div class="grow" v-else>{{ draft.once ? '下载' : '订阅' }}草稿尚未提交</div>
      <button @click="navigate(draft)">{{ liveScan?.reading && liveScan.draft === draft ? '查看进度' : '继续填写' }}</button>
    </div>
    <Library v-if="visited.has('library')" v-show="route.page === 'library'"
      v-model:channel="libraryChannel" @channels="channels = $event" />
    <Tasks v-if="visited.has('task')" v-show="route.page === 'task'" />
    <Subscriptions v-if="visited.has('sub')" v-show="route.page === 'sub'" />
    <Preferences v-if="route.page === 'settings'" :current="current" />
    <template v-for="(slot, index) in slots" :key="index">
      <KeepAlive v-if="slot.value" :max="1">
        <Editor
          v-if="slot.value === route"
          ref="editors"
          :initial="slot.value"
          :key="slot.value.edit?.id ?? slot.value.post?.id ?? slot.value.scan?.id ?? 'new'"
          @discard="slot.value = undefined"
        />
      </KeepAlive>
    </template>
  </main>
</template>
<style scoped src="./shell.css"></style>
