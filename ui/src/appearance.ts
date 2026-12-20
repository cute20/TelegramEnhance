import { shallowRef, watch } from 'vue'

// Only visual preferences belong here. Browsing history and account data stay out of storage.
export function displaySetting<const T extends string>(key: string, options: readonly T[]) {
  const name = 'resource-desk:' + key
  const state = shallowRef<T>(options[0]!)
  try {
    const saved = localStorage.getItem(name)
    state.value = options.find(value => value === saved) ?? state.value
  } catch { /* Private browsing can disable storage. */ }
  watch(state, value => {
    try { localStorage.setItem(name, value) } catch { /* Keep the in-memory preference. */ }
  })
  return state
}

export const theme = displaySetting('theme', ['light', 'dark'])
watch(theme, mode => { document.documentElement.dataset.theme = mode }, { immediate: true })
