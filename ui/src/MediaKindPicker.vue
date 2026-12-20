<script setup lang="ts">
import { computed } from 'vue'
import { allMediaKinds, hasAllKinds, mediaKinds } from './logic'
import type { Kind } from './models'

defineProps<{ legend: string }>()
const selected = defineModel<Kind[]>({ required: true })
const all = computed({
  get: () => hasAllKinds(selected.value),
  set: (checked: boolean) => {
    selected.value = checked ? [...allMediaKinds] : []
  },
})
</script>

<template>
  <fieldset>
    <legend>{{ legend }}</legend>
    <div class="chips">
      <label><input type="checkbox" v-model="all" />全部</label>
      <label v-for="(label, key) in mediaKinds" :key="key">
        <input type="checkbox" v-model="selected" :value="key" />{{ label }}
      </label>
    </div>
  </fieldset>
</template>
