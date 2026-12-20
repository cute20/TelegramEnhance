<script setup lang="ts">
import { computed } from 'vue'
import type { LibraryPost, Media, Post } from './models'
import { telegramLinks } from './logic'
import { status } from './session'
import Icon from './Icon.vue'

const props = defineProps<{ post: Post | LibraryPost; media?: Media }>()
const links = computed(() => telegramLinks(props.post, props.media))
const label = computed(() => {
  if (!props.media) return '在 Telegram 查看原帖「' + props.post.title + '」'
  const area = props.media.zone === 'comment' ? '评论' : '主帖附件'
  return '在 Telegram 查看' + area + '「' + props.media.name + '」'
})

// Keep the ordinary https link for copying, opening a new tab and systems
// without a registered handler. Only a plain click requests the native app.
function openDesktop(event: MouseEvent) {
  if (!status.value?.hasTelegramHandler || !links.value || event.button !== 0 ||
      event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return
  window.location.assign(links.value.desktop)
  event.preventDefault()
}
</script>

<template>
  <a
    v-if="links"
    class="telegram-link"
    :href="links.web"
    :aria-label="label"
    :title="label + (status?.hasTelegramHandler ? ' · 按住 Ctrl 点击可打开 t.me 链接' : '')"
    target="_blank"
    rel="noopener noreferrer"
    @click="openDesktop"
  ><Icon name="plane" />在 Telegram 查看</a>
</template>

<style scoped>
.telegram-link {
  display: inline-flex;
  align-items: center;
  justify-self: start;
  gap: 6px;
  flex: none;
  min-height: 36px;
  color: var(--blue);
  font-weight: 550;
  text-decoration: none;
  white-space: nowrap;
  border-radius: 4px;
}
.telegram-link:hover {
  text-decoration: underline;
  text-underline-offset: 3px;
}
.telegram-link svg {
  width: 16px;
  height: 16px;
}
</style>
