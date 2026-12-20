<script lang="ts">
const paths: Record<string, string> = {
  grid: 'M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z',
  list: 'M3 5h3v3H3zM3 16h3v3H3zM10 6.5h11m-11 11h11',
  layers: 'm12 3 10 5-10 5L2 8zM2 12l10 5 10-5M2 16l10 5 10-5',
  sort: 'M8 20V4L4 8m4-4 4 4m3 0h6m-6 5h4m-4 5h2',
  zoom: 'M10 6v8m-4-4h8m2 6 5 5M18 10a8 8 0 1 1-16 0 8 8 0 1 1 16 0',
  fit: 'M9 3v6H3m12-6v6h6M3 15h6v6m12-6h-6v6',
  left: 'm15 5-7 7 7 7',
  plane: 'M3 10 21 3l-5 18-5-7-8-4Zm8 4 6-7M11 14v5l3-3',
  library: 'M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z',
  task: 'M3 13v6a1 1 0 0 0 1 1h16a1 1 0 0 0 1-1v-6h-5l-2 3h-4l-2-3H3Zm9-10v8m-4-4 4 4 4-4',
  sub: 'M8 5a8 8 0 1 0 8 0M5 2a12 12 0 0 0-2 17M19 2a12 12 0 0 1 2 17M15 12a3 3 0 1 1-6 0 3 3 0 1 1 6 0',
  settings:
    'm10 3-1 3-3 1-2-1-2 4 2 2v2l-2 2 2 4 3-1 3 1 1 3h4l1-3 3-1 2 1 2-4-2-2v-2l2-2-2-4-3 1-3-1-1-3h-4ZM15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0',
  folder: 'M2 7V5q0-1 1-1h6l2 3h10q1 0 1 1v10q0 2-2 2H4q-2 0-2-2V7h9',
  plus: 'M5 12h14M12 5v14',
  pause: 'M7 5h3v14H7zM14 5h3v14h-3z',
  go: 'M6 4l13 8-13 8z',
  edit: 'M13 5 4 14l-1 5 5-1L20 6l-4-4-3 3 4 4M12 21h9',
  clock: 'M12 6v6l4 2M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0',
  refresh: 'M21 4v6h-6M3 20v-6h6M4 8a9 9 0 0 1 17 2M20 16a9 9 0 0 1-17-2',
  search: 'M21 21l-5-5M18 10a8 8 0 1 1-16 0 8 8 0 0 1 16 0',
  right: 'm9 5 7 7-7 7',
  back: 'm10 5-7 7 7 7m-7-7h18',
  x: 'm6 6 12 12M6 18 18 6',
  video: 'M4 4h16v16H4zM10 9l5 3-5 3z',
  audio: 'M9 17V5l11-2v12M9 9l11-2M9 18c0 3-6 4-6 1s6-4 6-1Zm11-2c0 3-6 4-6 1s6-4 6-1Z',
  photo: 'M3 3h18v18H3zM3 16l6-6 5 5 3-3 4 4M17 7a1.5 1.5 0 1 1-3 0 1.5 1.5 0 1 1 3 0',
  file: 'M5 2h9l5 5v15H5zM14 2v6h5M8 12h8M8 16h8',
  bot: 'M5 7h14q2 0 2 2v9q0 2-2 2H5q-2 0-2-2V9q0-2 2-2ZM12 3v4M8 12v2m8-2v2M10 17h4',
  info: 'M12 11v6m0-10v.1M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0',
  filter: 'M3 6h18M6 12h12M9 18h6',
  tick: 'm4 12 5 5L20 6',
  download: 'M12 3v12m-5-5 5 5 5-5M4 17v4h16v-4',
}
</script>
<script setup lang="ts">
defineProps<{ name: string }>()
</script>
<template>
  <svg
    aria-hidden="true"
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    stroke-width="1.8"
    stroke-linecap="round"
    stroke-linejoin="round"
  >
    <path :d="paths[name] ?? paths.file" />
  </svg>
</template>
