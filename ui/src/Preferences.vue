<script setup lang="ts">
import { ref } from 'vue'
import { useWorkspaceApi, refresh, useBusy, toast, confirmAction } from './session'
import { bytes, dupNames } from './logic'
import type { Status } from './models'
import Connection from './Connection.vue'
import Icon from './Icon.vue'
const api = useWorkspaceApi()
const props = defineProps<{ current: Status }>()
defineEmits<{ quit: [] }>()
const prefs = ref({ ...props.current.prefs })
const { run, busy, error } = useBusy()
const diagnostics = ref<{
  root: string
  version: string
  nativeLoaded: boolean
  cacheBytes: number
  freeBytes: number
}>()
const savedAt = ref('')
const checking = ref(false)
const seen = ref(0)
const checkResult = ref('')
async function verifyRecords() {
  checking.value = true
  checkResult.value = ''
  seen.value = 0
  const timer = setInterval(async () => {
    try {
      const p = await api<{records?:number}>('inspectionProgress')
      if (p.records != null) seen.value = p.records
    } catch { /* The main request reports any failure. */ }
  }, 850)
  try {
    const result = await api<{records:number; batches:number; files:number}>('inspectRecords')
    checkResult.value = '检查通过 · ' + new Date().toLocaleTimeString('zh-CN') + ' · ' +
      result.records + ' 条记录，' + result.batches + ' 个批次，' + result.files + ' 个文件条目。'
  } finally {
    clearInterval(timer)
    checking.value = false
  }
}
const directory = ref('')
async function check() {
  const result = await api<{ freeBytes: number; exists: boolean; nonEmpty: boolean }>('checkDir', {
    dir: prefs.value.dir.trim(),
  })
  directory.value = (result.exists ? '目录可用' : '首次保存时创建目录') + ' · 可用 ' + bytes(result.freeBytes)
  return result
}
function save() {
  void run(async () => {
    const result = await check()
    if (
      result.nonEmpty &&
      props.current.prefs.dir !== prefs.value.dir &&
      !(await confirmAction(
        '目录已有文件',
        '本次安装可能没有对应的下载记录。重名时将另存，不会覆盖原文件。',
        '使用这个目录',
      ))
    )
      return
    await api('savePrefs', { prefs: prefs.value })
    await refresh()
    toast('下载偏好已保存')
  })
}
async function inspect() {
  diagnostics.value = await api('diagnostics')
  savedAt.value = new Date().toLocaleTimeString('zh-CN')
}
function clear() {
  void run(async () => {
    if (
      !(await confirmAction(
        '清理缩略图缓存？',
        '只清理本应用缓存的预览图，不删除下载文件和任务。',
        '清理缓存',
      ))
    )
      return
    const r = await api<{ removed: number }>('clearCache')
    toast('已清理 ' + bytes(r.removed))
    await inspect()
  })
}
</script>
<template>
  <section>
    <header>
      <div>
        <h1>设置</h1>
        <p>管理下载、网络和本机空间。</p>
      </div>
    </header>
    <div class="layout editor">
      <form class="box pad stack" @submit.prevent="save">
        <h3 class="sectionTitle"><Icon name="folder" />下载偏好</h3>
        <fieldset class="stack" :disabled="busy">
          <label class="field"
            >默认保存目录<input required v-model.trim="prefs.dir" @input="directory = ''" maxlength="400"
          /></label>
          <div class="actions">
            <button
              type="button"
              @click="
                run(async () => {
                  await check()
                })
              "
            >
              检查位置</button
            ><small role="status">{{ directory }}</small>
          </div>
          <label class="field"
            >遇到重复文件<select v-model="prefs.dup">
              <option v-for="(v, k) in dupNames" :key="k" :value="k">{{ v }}</option>
            </select>
            <small>只影响新建的下载和订阅。资源库中可单独补下载缺失的文件。</small>
          </label>
          <div class="grid">
            <label class="field"
              >同时下载文件数<select v-model="prefs.parallel">
                <option v-for="n in 4" :key="n" :value="n">{{ n }}</option>
              </select></label
            >
            <label class="field"
              >预留空间（MB）<input
                type="number"
                min="0"
                max="1048576"
                required
                v-model.number="prefs.reserveMb"
            /></label>
          </div>
          <p class="sub">并发设置从下一次分配生效。空间不足的任务会等待可用空间恢复。</p>
          <label class="field"
            >缩略图缓存上限（MB）<input
              type="number"
              min="64"
              max="4096"
              required
              v-model.number="prefs.cacheMb"
          /></label>
          <div class="actions"><button class="primary" type="submit">保存下载偏好</button></div>
        </fieldset>
        <p v-if="error" role="alert" class="alert">{{ error }}</p>
      </form>
      <div class="stack">
        <Connection id="connection" tabindex="-1" :current="current" />
        <section class="box pad stack">
          <h3 class="sectionTitle"><Icon name="info" />本机服务 · {{ current.version }}</h3>
          <template v-if="diagnostics">
            <dl>
              <dt>数据位置</dt>
              <dd>{{ diagnostics.root }}</dd>
              <dt>可用磁盘空间</dt>
              <dd>{{ bytes(diagnostics.freeBytes) }}</dd>
              <dt>缩略图位置</dt>
              <dd>{{ diagnostics.root }}\thumbnails</dd>
              <dt>缩略图占用</dt>
              <dd>{{ bytes(diagnostics.cacheBytes) }}</dd>
              <dt>TDLib</dt>
              <dd>{{ diagnostics.nativeLoaded ? current.nativeVersion || '已加载' : '未加载' }}</dd>
            </dl>
            <small>上次检查 {{ savedAt }}</small>
          </template>
          <div class="actions">
            <button :disabled="busy" @click="run(inspect)">检查服务</button>
            <button :disabled="busy" @click="run(verifyRecords)">检查记录完整性</button>
            <button :disabled="busy" @click="clear">清理缩略图缓存</button>
          </div>
          <p v-if="checking" role="status">正在检查当前账号的记录，已读取 {{ seen }} 条…</p>
          <p v-else-if="checkResult" role="status">{{ checkResult }}</p>
          <p class="sub">只读检查当前账号的本地记录和下载队列。校验文件内容请前往资源库。</p>
          <p class="sub">关闭页面后后台会继续运行。退出应用会停止下载和订阅检查。</p>
          <button class="danger" @click="$emit('quit')">退出应用</button>
        </section>
      </div>
    </div>
  </section>
</template>
