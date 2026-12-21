<script setup lang="ts">
import { ref, useId } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { message, toast } from './session'
import Icon from './Icon.vue'

defineOptions({ inheritAttrs: false })
defineProps<{ label: string }>()
const path = defineModel<string>({ required: true })
const id = useId()
const input = ref<HTMLInputElement>()
const picking = ref(false)
defineExpose({ focus: () => input.value?.focus() })

async function choose() {
  if (picking.value) return
  picking.value = true
  try {
    const selected = await invoke<string | null>('pick_directory', { current: path.value })
    if (selected !== null) path.value = selected
  } catch (reason) {
    toast(message(reason))
  } finally {
    picking.value = false
  }
}
</script>

<template>
  <div class="field">
    <label :for="id">{{ label }}</label>
    <div class="row">
      <input :id="id" ref="input" v-model.trim="path" required maxlength="400" v-bind="$attrs" />
      <button type="button" :disabled="picking" aria-label="选择文件夹" title="选择文件夹" @click="choose">
        <Icon name="folder" />选择
      </button>
    </div>
  </div>
</template>

<style scoped>
button { flex: none; }
</style>
