<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue'
import {
  status,
  connected,
  refresh,
  question,
  toastText,
  token,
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
async function poll() {
  clearTimeout(timer)
  if (!token || closing.value) return
  if (!document.hidden) await refresh()
  timer = setTimeout(poll, connected.value ? 4500 : 2000)
}
const stopped = ref(false)
function skip() {
  document.querySelector('main')?.focus()
}
async function exit() {
  if (
    closing.value ||
    !(await confirmAction(
      '退出资源台？',
      '退出后，后台下载和订阅检查会停止。当前有 ' +
        (status.value?.summary.pending ?? status.value?.summary.active ?? 0) +
        ' 个未完成批次，' + (status.value?.summary.subscriptions ?? 0) +
        ' 条已启用订阅。' +
        (status.value?.summary.pending ? '已保存的断点会保留，重新连接后可继续下载。' : '') +
        '要继续后台运行，只需关闭浏览器标签页。',
      '确认退出',
    ))
  )
    return
  closing.value = true
  clearTimeout(timer)
  try {
    await api('quit')
    for (let i = 0; i < 12; i++) {
      await new Promise((resolve) => setTimeout(resolve, 700))
      try {
        await api('status')
      } catch {
        stopped.value = true
        return
      }
    }
    toast('已请求退出，后台仍在收尾，请稍后核对。')
  } catch (err) {
    toast(message(err))
  } finally {
    if (!stopped.value) {
      closing.value = false
      void poll()
    }
  }
}
onMounted(() => {
  void poll()
  document.addEventListener('visibilitychange', poll)
})
onUnmounted(() => {
  clearTimeout(timer)
  document.removeEventListener('visibilitychange', poll)
})
</script>
<template>
  <a class="skip" href="#main" @click.prevent="skip">跳至内容</a>
  <main v-if="!token || !status || closing" class="standalone" id="main" tabindex="-1">
    <div class="box pad stack startup">
      <div class="row brand">
        <img src="./mark.svg" width="36" height="36" alt="" />Telegram 资源台
      </div>
      <p role="status" v-if="closing">
        {{ stopped ? '本机服务已停止响应，可以关闭此页面。' : '正在等待后台退出…' }}
      </p>
      <p v-else-if="!token">当前标签页没有本机访问凭证。请从本机重新打开「Telegram 资源台」。</p>
      <template v-else-if="loadingError">
        <div role="alert" class="alert">{{ loadingError }}</div>
        <button class="primary" @click="refresh"><Icon name="refresh" />重新连接本机服务</button>
      </template>
      <p role="status" v-else>正在检查本机服务…</p>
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
        <small>关闭页面后后台仍会运行</small><button class="ghost" @click="exit">退出应用</button>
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
