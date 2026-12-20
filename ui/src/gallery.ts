import { computed, ref, shallowRef, type InjectionKey } from 'vue'
import type { Detail, Kind, LibraryPost, Media } from './models'
import { message } from './session'

// Mounted tiles lend their decoded previews to the viewer within one workspace.
export const visibleCovers: InjectionKey<Map<string, string>> = Symbol('visibleCovers')

export function cover(post: LibraryPost) {
  if (post.sourceStatus === 'deleted') return null
  return post.cover === undefined ? post.main.find((file) => !file.sourceDeleted) : post.cover
}

interface Results {
  items: LibraryPost[]
  total: number
}
interface Batch {
  results: Results
  offset: number
  kind: Kind | ''
  query: string
}
interface Slide {
  post: Detail
  items: Media[]
  index: number
  batch?: Batch
}

// A viewer opened on a cover can cross library pages without disturbing the
// user's scroll position. A viewer opened in details stays in that selection.
export function useGallery(
  read: (id: string) => Promise<Detail>,
  page: (offset: number) => Promise<Results>,
  limit: number,
) {
  const slide = shallowRef<Slide>()
  const moving = ref(false)
  const issue = ref('')
  const current = computed(() => slide.value?.items[slide.value.index])
  function closeViewer() {
    slide.value = undefined
    issue.value = ''
    moving.value = false
  }
  function showFile(post: Detail, files: Media[], file: Media, batch?: Batch) {
    const items = files.filter((m) => !m.sourceDeleted && m.zone !== 'bot')
    const index = items.findIndex((m) => m.id === file.id)
    if (index < 0 || post.sourceStatus === 'deleted') return false
    slide.value = { post, items, index, batch }
    issue.value = ''
    return true
  }
  function matches(post: Detail, batch: Batch) {
    const text = [post.title, post.text, post.channelTitle].join(' ').toLowerCase()
    const terms = batch.query.toLowerCase().split(/\s+/).filter((word) => !text.includes(word))
    return post.media.filter((m) => m.zone !== 'bot' && !m.sourceDeleted &&
      (!batch.kind || m.kind === batch.kind) && terms.every((term) => m.name.toLowerCase().includes(term)))
  }
  function showCover(post: Detail, file: Media, batch: Batch) {
    return showFile(post, matches(post, batch), file, batch)
  }
  function adjacent(batch: Batch, id: string, dir: number) {
    const posts = batch.results.items
    const index = posts.findIndex((p) => p.id === id)
    const remaining = dir > 0 ? posts.slice(index + 1) : posts.slice(0, index).reverse()
    return remaining.find(cover)
  }
  function hasPage({ results, offset }: Batch, dir: number) {
    return dir > 0 ? offset + limit < results.total : offset > 0
  }
  function canMove(dir: number) {
    const s = slide.value
    if (!s) return false
    return !!s.items[s.index + dir] ||
      !!(s.batch && (adjacent(s.batch, s.post.id, dir) || hasPage(s.batch, dir)))
  }
  async function move(dir: -1 | 1) {
    const s = slide.value
    if (!s || moving.value || !canMove(dir)) return
    issue.value = ''
    if (s.items[s.index + dir]) {
      slide.value = { ...s, index: s.index + dir }
      return
    }
    if (!s.batch) return
    let batch: Batch = s.batch
    moving.value = true
    try {
      let next = adjacent(batch, s.post.id, dir)
      while (!next && hasPage(batch, dir)) {
        const offset: number = batch.offset + dir * limit
        const results = await page(offset)
        if (slide.value !== s) return
        batch = { ...batch, offset, results }
        next = (dir > 0 ? results.items : [...results.items].reverse()).find(cover)
      }
      if (!next) {
        issue.value = '这个方向没有更多媒体了。'
        return
      }
      const post = await read(next.id)
      if (slide.value !== s) return
      const files = matches(post, batch)
      const target = dir > 0 ? files[0] : files.at(-1)
      if (!target || !showFile(post, files, target, batch)) issue.value = '主帖已变化，请返回资源库刷新。'
    } catch (e) {
      if (slide.value === s) issue.value = message(e)
    } finally {
      if (slide.value === s || slide.value?.batch === batch) moving.value = false
    }
  }
  return { slide, current, moving, issue, closeViewer, showFile, showCover, canMove, move }
}
