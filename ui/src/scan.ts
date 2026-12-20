import type { Channel, CommentPage, HistoryPage, Kind, Media, Post } from './models'
import type { useWorkspaceApi } from './session'
import { unique } from './logic.ts'

type Api = ReturnType<typeof useWorkspaceApi>

export interface HistoryRead {
  channel?: Channel
  source: string
  cursor: string | null
  done: boolean
  posts: Post[]
  selected: string[]
}
export function freshHistory(source = ''): HistoryRead {
  return { source, cursor: null, done: false, posts: [], selected: [] }
}
export async function historyStep(h: HistoryRead, api: Api, known?: Set<string>) {
  const channel = h.channel || (await api<Channel>('resolve', { source: h.source.trim() }))
  const page = await api<HistoryPage>('history', { chatId: channel.id, cursor: h.cursor })
  if (page.channel.id !== channel.id || page.items.some((p) => p.chatId !== channel.id))
    throw new Error('频道身份已改变，已保留原来的选帖进度。')
  if (!page.done && (!page.cursor || page.cursor === h.cursor))
    throw new Error('这页尚未读全，已保留上次位置。')
  const ids = known ?? new Set(h.posts.map((p) => p.id))
  // Overlapping pages can repeat the last post of an album. Replacing an
  // already selected post here would change the files behind its checkboxes.
  const added = page.items.filter((post) => {
    if (ids.has(post.id)) return false
    ids.add(post.id)
    return true
  })
  h.posts.push(...added)
  h.cursor = page.cursor
  h.done = page.done
  h.channel = page.channel
}
export function checkedKeys(previous: string[], loaded: string[], select: boolean) {
  const keys = new Set(previous)
  loaded.forEach((k) => (select ? keys.add(k) : keys.delete(k)))
  return [...keys]
}

export interface PostProgress {
  cursor: string | null
  done: boolean
  pages: number
  comments: Media[]
  error?: string
  thread?: string
  tail?: string
}
export interface PreparedScan {
  positions: Record<string, PostProgress>
  selected: string[]
}

export function freshProgress(kinds: Kind[]): PostProgress {
  return { cursor: null, done: !kinds.length, pages: 0, comments: [] }
}

type Replies = CommentPage & { threadChatId?: string; threadId?: string; tailMessageId?: string }

// A page only advances the cursor after its identity and boundaries are confirmed.
export async function advanceReplies(api: Api, post: Post, state: PostProgress, kinds: Kind[]) {
  if (state.done || !kinds.length) return state
  const page = await api<Replies>('comments', { post, cursor: state.cursor })
  if (!page.done && (!page.cursor || state.cursor === page.cursor))
    throw new Error('评论读取位置未能确认。')
  if (state.tail && page.tailMessageId && BigInt(page.tailMessageId) >= BigInt(state.tail))
    throw new Error('评论读取范围没有继续向前，已保留上一次进度。')
  const thread = page.hasDiscussion ? [page.threadChatId, page.threadId].join(':') : ''
  if (state.thread && state.thread !== thread) throw new Error('讨论串已改变，原有评论未被替换。')
  return {
    cursor: page.cursor,
    done: page.done,
    thread,
    tail: page.tailMessageId ?? state.tail,
    pages: state.pages + 1,
    comments: unique([...state.comments, ...page.items.filter((f) => kinds.includes(f.kind))]),
  }
}

// Replay just the previously inspected range. Newer replies can shift a page
// boundary, so stop at the original tail rather than losing an older selection.
export async function recheckReplies(
  api: Api,
  post: Post,
  previous: PostProgress,
  kinds: Kind[],
  stopped: () => boolean,
) {
  let fresh = freshProgress(kinds)
  if (!previous.pages || fresh.done) return { ...fresh, error: previous.error }
  fresh.thread = previous.thread
  do {
    if (stopped()) throw new Error('核对已停止。')
    fresh = await advanceReplies(api, post, fresh, kinds)
    if (fresh.done) break
    if (previous.done) continue
    if (previous.tail && fresh.tail) {
      if (BigInt(fresh.tail) <= BigInt(previous.tail)) break
    } else if (fresh.pages >= previous.pages) break
  } while (true)
  return fresh
}

export function filesFor(post: Post, state: PostProgress | undefined, kinds: Kind[]) {
  return state ? [...post.main.filter((m) => kinds.includes(m.kind)), ...state.comments] : []
}

export function reconcileFiles(before: Media[], after: Media[], selected: Set<string>) {
  const old = new Map(before.map((m) => [m.id, m]))
  const retained = new Set<string>()
  const kept: Media[] = []
  for (const next of after) {
    const prev = old.get(next.id)
    if (
      prev?.uniqueId &&
      prev.uniqueId === next.uniqueId &&
      prev.chatId === next.chatId &&
      prev.messageId === next.messageId &&
      prev.kind === next.kind &&
      prev.zone === next.zone &&
      prev.size === next.size
    ) {
      retained.add(next.id)
      if (selected.has(next.id)) kept.push(next)
    }
  }
  return { kept, added: after.length - retained.size, removed: old.size - retained.size }
}
