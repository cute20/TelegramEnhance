<script setup lang="ts">
import { onMounted, onBeforeUnmount, ref, useId } from 'vue'
import Icon from './Icon.vue'
defineProps<{ title: string; busy?: boolean; wide?: boolean; closeLabel?: string; headerCloseOnly?: boolean }>()
defineEmits<{ close: [] }>()
const dlg = ref<HTMLDialogElement>(),
  id = useId()
onMounted(() => dlg.value?.showModal())
onBeforeUnmount(() => dlg.value?.close())
</script>
<template>
  <dialog ref="dlg" :class="{ wide }" :aria-labelledby="id" @cancel.prevent="!busy && $emit('close')">
    <header>
      <h2 :id="id">{{ title }}</h2>
      <button type="button" class="ghost" :disabled="busy" aria-label="关闭" @click="$emit('close')">
        <Icon name="x" />
      </button>
    </header>
    <div class="pad stack"><slot /></div>
    <footer v-if="!headerCloseOnly || $slots.actions">
      <button type="button" :disabled="busy" @click="$emit('close')">
        {{ closeLabel ?? ($slots.actions ? '取消' : '关闭') }}
      </button>
      <slot name="actions" />
    </footer>
  </dialog>
</template>
