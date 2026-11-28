<script setup lang="ts">
import { onBeforeUnmount, ref, watch } from 'vue'
import { api, ApiError, type TransferPreferences } from '../api'
import AppIcon from './AppIcon.vue'

const props = withDefaults(defineProps<{ available: boolean; active?: boolean }>(), { active: true })
const emit = defineEmits<{ accessError: [cause: ApiError]; updated: [value: TransferPreferences] }>()
const saved = ref<TransferPreferences | null>(null)
const directory = ref(''), concurrency = ref(1)
const busy = ref(''), error = ref(''), notice = ref(''), uncertain = ref(false)
let generation = 0, disposed = false

function ready() {
  return props.available && props.active && !disposed
}
function valid(value: TransferPreferences) {
  return value && typeof value.defaultDownloadDirectory === 'string'
    && Number.isInteger(value.downloadConcurrency) && value.downloadConcurrency >= 1 && value.downloadConcurrency <= 4
}
function report(cause: unknown) {
  error.value = cause instanceof Error ? cause.message : '读取设置失败'
  if (cause instanceof ApiError && [401, 403].includes(cause.status)) emit('accessError', cause)
}
async function load() {
  if (!ready() || busy.value) return
  const draftDirectory = directory.value, draftConcurrency = concurrency.value
  const keepDraft = saved.value && (draftDirectory !== saved.value.defaultDownloadDirectory || draftConcurrency !== saved.value.downloadConcurrency)
  const ticket = ++generation
  busy.value = 'load'; error.value = ''; notice.value = ''
  try {
    const result = await api<TransferPreferences>('/settings/transfers')
    if (!ready() || ticket !== generation) return
    if (!valid(result)) throw new Error('传输偏好回执无法确认')
    saved.value = result
    if (!keepDraft && directory.value === draftDirectory && concurrency.value === draftConcurrency) {
      directory.value = result.defaultDownloadDirectory
      concurrency.value = result.downloadConcurrency
    }
    uncertain.value = false
    emit('updated', result)
  } catch (cause) {
    if (ready() && ticket === generation) report(cause)
  } finally {
    if (ticket === generation) busy.value = ''
  }
}
async function save() {
  if (!ready() || busy.value || uncertain.value || !saved.value) return
  const ticket = ++generation
  busy.value = 'save'; error.value = ''; notice.value = ''
  try {
    const result = await api<TransferPreferences>('/settings/transfers', {
      method: 'PUT',
      body: { defaultDownloadDirectory: directory.value.trim(), downloadConcurrency: concurrency.value },
    })
    if (!ready() || ticket !== generation) return
    if (!valid(result)) throw new Error('传输偏好保存回执无法确认')
    saved.value = result
    directory.value = result.defaultDownloadDirectory
    concurrency.value = result.downloadConcurrency
    emit('updated', result)
    notice.value = '已保存，下次下载生效。'
  } catch (cause) {
    if (!ready() || ticket !== generation) return
    report(cause)
    if (!(cause instanceof ApiError && cause.status === 400)) uncertain.value = true
  } finally {
    if (ticket === generation) busy.value = ''
  }
}
watch([() => props.available, () => props.active], () => {
  generation++
  if (busy.value === 'save') uncertain.value = true
  busy.value = ''
  if (ready()) void load()
}, { immediate: true })
onBeforeUnmount(() => { disposed = true; generation++ })
</script>

<template>
  <section id="transfer-preferences" class="settings-section local-preferences" aria-labelledby="transfer-preferences-heading">
    <div class="section-heading">
      <span class="section-icon"><AppIcon name="tasks" /></span>
      <h2 id="transfer-preferences-heading">下载偏好</h2>
    </div>
    <form @submit.prevent="save">
      <div class="field">
        <label for="default-download-directory">默认下载目录</label>
        <input id="default-download-directory" v-model="directory" class="input mono" :disabled="!available || !!busy || uncertain" placeholder="留空则每次创建时填写" autocomplete="off" />
      </div>
      <div class="field">
        <label for="download-concurrency">同时下载文件数</label>
        <select id="download-concurrency" v-model.number="concurrency" class="input" :disabled="!available || !!busy || uncertain">
          <option v-for="count in 4" :key="count" :value="count">{{ count }} 个</option>
        </select>
      </div>
      <p v-if="error" class="notice warning" role="alert">{{ error }}</p>
      <p v-if="notice" class="section-footnote" role="status">{{ notice }}</p>
      <div class="settings-actions">
        <button class="btn" type="submit" :disabled="!available || !!busy || uncertain || !saved || directory.trim() === saved.defaultDownloadDirectory && concurrency === saved.downloadConcurrency">{{ busy === 'save' ? '正在保存…' : '保存偏好' }}</button>
        <button class="btn quiet" type="button" :disabled="!available || !!busy" @click="load">{{ uncertain ? '重新读取以核对' : '刷新' }}</button>
      </div>
    </form>
  </section>
</template>
