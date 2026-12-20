<script setup lang="ts">
import { computed, ref, shallowRef, useId } from 'vue'
import { useWorkspaceApi, useBusy } from './session'
import type { Channel } from './models'
import Icon from './Icon.vue'
const api = useWorkspaceApi()
const props = defineProps<{ managedOnly?: boolean; readonly?: boolean }>()
const model = defineModel<string>({ required: true })
const { busy, error, run } = useBusy()
const channels = shallowRef<Channel[]>([])
const focus = ref(false),
  partial = ref(false)
const id = useId()
const hasLink = computed(() => model.value.includes('/'))
const visible = computed(() =>
  channels.value.filter((c) => {
    const q = hasLink.value ? '' : model.value.toLowerCase().trim().replace(/^@/, '')
    return (!props.managedOnly || c.managed) && (!q || [c.id, c.title, c.username].join(' ').toLowerCase().includes(q))
  }),
)
function load() {
  void run(async () => {
    const result = await api<{ items: Channel[]; partial: boolean }>('channels')
    channels.value = result.items
    partial.value = result.partial
    focus.value = true
  })
}
</script>
<template>
  <div>
    <label class="field" :for="id">搜索频道或粘贴链接</label>
    <div class="row input-row">
      <input
        :id="id"
        v-model="model"
        :readonly="readonly"
        :list="hasLink ? undefined : id + '-list'"
        autocomplete="off"
        :placeholder="managedOnly ? '频道链接、主帖链接、@用户名或频道 ID' : '输入频道名、@用户名或 ID'"
        maxlength="2048"
        @focus="focus = !hasLink"
        @input="focus = !($event.target as HTMLInputElement).value.includes('/')"
        @keydown.esc="focus = false"
      />
      <datalist :id="id + '-list'">
        <option v-for="c in visible" :key="c.id" :value="c.id">{{ c.title }}</option>
      </datalist>
      <button v-if="!readonly" type="button" :disabled="busy" @click="load">
        <Icon name="refresh" />{{ busy ? '正在读取' : channels.length ? '刷新频道' : '选择频道' }}
      </button>
    </div>
    <div class="channel-pick" v-if="focus && channels.length && !readonly">
      <button
        class="ghost"
        type="button"
        v-for="c in visible.slice(0, 8)"
        :key="c.id"
        @click="
          model = c.id;
          focus = false
        "
      >
        <span class="grow ellipsis">{{ c.title }}</span
        ><small>{{ c.id }}</small>
      </button>
      <small v-if="!visible.length">{{ managedOnly ? '列表里没有匹配的自管频道，也可以直接粘贴主帖链接。' : '未找到匹配频道，可直接填写链接或 ID。' }}</small>
      <small v-if="visible.length > 8 || partial">已显示部分频道，可输入名称查找。</small>
      <button type="button" class="link" @click="focus = false">收起</button>
    </div>
    <p v-if="error" class="bad" role="alert">{{ error }}</p>
  </div>
</template>
