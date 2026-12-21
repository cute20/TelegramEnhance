<script setup lang="ts">
import { onMounted, onUnmounted } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import {
  status,
  connected,
  refresh,
  question,
  toastText,
  closing,
  loadingError,
  api,
  confirmAction,
  toast,
  message,
} from './session'
import Workspace from './Workspace.vue'
import Connection from './Connection.vue'
import Icon from './Icon.vue'
import Modal from './Modal.vue'
let timer: ReturnType<typeof setTimeout>
let quitListener: Promise<UnlistenFn> | undefined
async function poll() {
  clearTimeout(timer)
  if (closing.value) return
  if (!status.value || !document.hidden) await refresh()
  if (!closing.value) timer = setTimeout(poll, connected.value ? 4500 : 2000)
}
function skip() {
  document.querySelector('main')?.focus()
}
async function exit() {
  if (closing.value) return
  const summary = status.value?.summary
  const lines = ['退出后，后台下载和订阅检查会停止。']
  if (summary && connected.value) {
    const pending = summary.pending ?? summary.active
    lines.push(`当前有 ${pending} 个未完成批次，${summary.subscriptions ?? 0} 条已启用订阅。`)
    if (pending) lines.push('已保存的断点会保留，重新连接后可继续下载。')
  }
  if (status.value?.trayAvailable)
    lines.push('如需继续下载，请取消退出并关闭窗口，资源台会在托盘中运行。')
  if (!(await confirmAction('退出资源台？', lines.join('\n'), '确认退出'))) return
  closing.value = true
  clearTimeout(timer)
  try {
    await api('quit')
  } catch (err) {
    closing.value = false
    toast(message(err))
    void poll()
  }
}
onMounted(() => {
  quitListener = listen('desk-request-quit', () => void exit())
  void quitListener.catch(() => toast('无法接收窗口退出请求，请使用「退出应用」。'))
  void poll()
  document.addEventListener('visibilitychange', poll)
})
onUnmounted(() => {
  void quitListener?.then((unlisten) => unlisten()).catch(() => {})
  clearTimeout(timer)
  document.removeEventListener('visibilitychange', poll)
})
</script>
<template>
  <a class="skip" href="#main" @click.prevent="skip">跳至内容</a>
  <main v-if="!status || closing" class="standalone" id="main" tabindex="-1">
    <div class="box pad stack startup">
      <div class="row brand">
        <img src="./mark.svg" width="36" height="36" alt="" />Telegram 资源台
      </div>
      <p role="status" v-if="closing">正在保存进度并退出应用…</p>
      <template v-else-if="loadingError">
        <div role="alert" class="alert">{{ loadingError }}</div>
        <button class="primary" @click="refresh"><Icon name="refresh" />重试</button>
        <button class="ghost" @click="exit">退出应用</button>
      </template>
      <p role="status" v-else>正在启动资源台…</p>
    </div>
  </main>
  <Workspace v-else-if="connected" :key="status.accountId + ':' + status.generation" @quit="exit" />
  <main v-else class="standalone" id="main" tabindex="-1">
    <div class="setup">
      <header>
        <div class="brand row">
          <img src="./mark.svg" width="36" height="36" alt="" />Telegram 资源台
        </div>
        <small>本机运行 · {{ status.version }}</small>
      </header>
      <p class="alert" role="alert" v-if="loadingError">{{ loadingError }}</p>
      <Connection :current="status" />
      <footer class="spread">
        <small>{{ status.trayAvailable ? '关闭窗口后，资源台仍在托盘中运行。' : '关闭窗口时会询问是否退出应用。' }}</small>
        <button class="ghost" @click="exit">退出应用</button>
      </footer>
    </div>
  </main>
  <Modal v-if="question" :title="question.title" @close="question?.done(false)">
    <p class="multiline">{{ question.body }}</p>
    <template #actions
      ><button class="primary" @click="question?.done(true)">{{ question.accept }}</button></template
    >
  </Modal>
  <div id="notice" role="status">{{ toastText }}</div>
</template>
