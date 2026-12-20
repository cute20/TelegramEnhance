import type { Kind, Duplicate, Task, Post, Subscription, Rule, Media, LibraryPost } from './models.ts'

export const mediaKinds: Record<Kind, string> = {
  video: '视频',
  photo: '图片',
  audio: '音频',
  document: '文档',
  other: '其他',
}
export const allMediaKinds = Object.keys(mediaKinds) as readonly Kind[]
export function hasAllKinds(kinds: Kind[]) {
  return allMediaKinds.every((kind) => kinds.includes(kind))
}
export function mediaLabel(kinds: Kind[]) {
  if (!kinds.length) return '尚未选择'
  return hasAllKinds(kinds) ? '全部媒体' : kinds.map((kind) => mediaKinds[kind]).join('、')
}
export const dupNames: Record<Duplicate, string> = { skip: '跳过已下载的文件', keep: '重复文件另存' }
export const taskStates: Record<Task['state'], string> = {
  queued: '排队中',
  running: '下载中',
  verifying: '校验中',
  retry: '等待自动重试',
  space: '等待磁盘空间',
  paused: '已暂停',
  attention: '待我处理',
  completed: '已完成',
  pausing: '正在暂停',
}
export const subStates: Record<Subscription['state'], string> = {
  paused: '已暂停',
  watching: '监听中',
  downloading: '下载中',
  scheduled: '等待时段',
  scanning: '检查中',
  attention: '待我处理',
  archived: '已归档',
}
export const navNames = { library: '资源库', task: '下载任务', sub: '自动订阅', settings: '设置' }
export const ranges = { new: '仅跟踪新帖', month: '最近 30 天及新帖', all: '全部历史及新帖' }
export function rangeLabel(s: Pick<Rule, 'range' | 'kind'>) {
  return s.kind === 'post' ? (s.range === 'new' ? '仅跟踪新增评论' : '含现有内容及新增评论') : ranges[s.range]
}
export function content(s: Pick<Rule, 'main' | 'comments'>) {
  return (
    [s.main.length ? '主帖' + mediaLabel(s.main) : '', s.comments.length ? '评论' + mediaLabel(s.comments) : '']
      .filter(Boolean)
      .join(' + ') || '尚未选择'
  )
}
export function timeRange(s: Pick<Rule, 'start' | 'end'>) {
  if (!s.start && !s.end) return '全天'
  if (!s.start || !s.end || s.start === s.end) return '请检查时段'
  return s.start + ' 至 ' + (s.end < s.start ? '次日 ' : '') + s.end + ' · 北京时间'
}
export function stateColor(s: string) {
  if (['watching', 'completed', 'saved'].includes(s)) return 'good'
  if (['running', 'downloading', 'scanning', 'verifying'].includes(s)) return 'active'
  if (['attention', 'space', 'missing', 'invalid'].includes(s)) return 'warn'
  return ''
}
export function bytes(value: number) {
  if (!Number.isFinite(value) || value < 0) return '未知'
  const n = Math.max(0, Math.min(4, Math.floor(Math.log2(value || 1) / 10)))
  return (
    (value / 1024 ** n).toLocaleString('zh-CN', { maximumFractionDigits: 1 }) +
    ' ' +
    ['B', 'KB', 'MB', 'GB', 'TB'][n]
  )
}
export function stamp(epoch: number) {
  if (!epoch) return '暂无'
  return new Date(epoch * 1000).toLocaleString('zh-CN', {
    timeZone: 'Asia/Shanghai',
    hour12: false,
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
  })
}
export interface DirectoryCheck {
  exists: boolean
  nonEmpty: boolean
  freeBytes: number
  estimate?: {
    queued: number
    known: number
    within: number
    count: number
    bytes: number
    targetShort: number
    cacheShort: number
  }
}
export function downloadEstimate(d: DirectoryCheck) {
  const e = d.estimate
  if (!e) return ''
  const notes = [
    e.queued && e.queued + ' 项已在其他批次中',
    e.known && e.known + ' 项有下载记录，将跳过',
    e.within && e.within + ' 项在本次选择中重复',
    '预计新下载 ' + e.count + ' 项，' + bytes(e.bytes),
    e.targetShort && '保存盘预计还差 ' + bytes(e.targetShort),
    e.cacheShort && '缓存盘预计还差 ' + bytes(e.cacheShort),
    (e.targetShort || e.cacheShort) && '空间不足时任务会等待，不会覆盖已有文件',
  ]
  return '\n' + notes.filter(Boolean).join('。') + '。'
}
export function beijingDate(epoch: number) {
  return epoch > 0 ? new Date((epoch + 28800) * 1000).toISOString().slice(0, 10) : ''
}
// Same Unicode word boundaries as the Rust library's hashtag extractor.
const hashtag = /(?:^|[^\p{Alphabetic}\p{M}\p{Nd}\p{Pc}\p{Join_Control}#])(#[\p{Alphabetic}\p{M}\p{Nd}\p{Pc}\p{Join_Control}]+)/gu
function terms(filter: string) {
  return [...new Set(filter.trim().toLowerCase().split(/\s+/).filter(Boolean))].sort()
}
export function matchPost(post: Pick<Post, 'date' | 'text'>, filter: string, from = '', to = '') {
  const day = beijingDate(post.date)
  if ((from || to) && !day) return '发布时间未知'
  if ((from && day < from) || (to && day > to)) return '日期不匹配'
  const text = post.text.toLowerCase()
  const tags = filter.includes('#') ? new Set([...text.matchAll(hashtag)].map((m) => m[1])) : undefined
  if (!terms(filter).every((term) => term.startsWith('#') ? tags?.has(term) : text.includes(term)))
    return '主帖文字不匹配'
  return ''
}
export function unique<T extends Pick<Media, 'id'>>(files: T[]) {
  return Array.from(new Map(files.map((f) => [f.id, f])).values())
}
export const isPostLink = (v: string) =>
  /^https:\/\/t\.me\/(?:c\/)?[a-z0-9_]+\/\d+(?:[?#].*)?$/i.test(v.trim())

// A post link identifies both a channel and one post. Keep that choice
// local to the library so a download never silently expands to a channel.
export function librarySource(input: string): { channel: string; post?: string; invite?: boolean } {
  const source = input.trim().replace(/^(?:www\.)?(t\.me|telegram\.me)\//i, 'https://$1/')
  const match = /^https:\/\/(?:t\.me|telegram\.me)\/([^?#]+)(?:[?#].*)?$/i.exec(source)
  if (!match) return { channel: source }
  const path = match[1].replace(/\/$/, '')
  if (/^(?:\+|joinchat\/)[a-z0-9_-]+$/i.test(path))
    return { channel: 'https://t.me/' + path, invite: true }
  const privateLink = /^c\/([1-9]\d{0,11})(?:\/([1-9]\d*))?$/i.exec(path)
  if (privateLink) {
    const [, chat, message] = privateLink
    const channel = String(-1000000000000n - BigInt(chat))
    return message ? { channel, post: 'https://t.me/c/' + chat + '/' + message } : { channel }
  }
  const publicLink = /^(?:s\/)?([a-z0-9_]{3,64})(?:\/([1-9]\d*))?$/i.exec(path)
  if (publicLink && !/^(joinchat|addlist|share|proxy|iv|addstickers|addemoji)$/i.test(publicLink[1])) {
    const [, name, message] = publicLink
    const channel = '@' + name
    return message ? { channel, post: 'https://t.me/' + name + '/' + message } : { channel }
  }
  return { channel: source }
}
function serverMessageId(raw: string) {
  if (!/^[1-9]\d{0,15}$/.test(raw)) return
  const id = BigInt(raw)
  // Never round a local or pending TDLib message down to a different post.
  if (id % 1048576n !== 0n) return
  return String(id >> 20n)
}

type LinkPost = Pick<Post, 'chatId' | 'messageId'> & Partial<Pick<LibraryPost, 'sourceStatus'>>
type LinkMedia = Pick<Media, 'chatId' | 'messageId' | 'zone' | 'sourceDeleted'>

export function telegramLinks(post: LinkPost, media?: LinkMedia) {
  if (post.sourceStatus === 'deleted' || media?.sourceDeleted || media?.zone === 'bot') return
  // Invert librarySource's channel offset. Also accept short -100… IDs.
  const channel = /^-1\d{12}$/.test(post.chatId)
    ? -1000000000000n - BigInt(post.chatId)
    : /^-100\d{1,9}$/.test(post.chatId) ? BigInt(post.chatId.slice(4)) : 0n
  if (channel <= 0n) return
  let message = serverMessageId(post.messageId)
  if (!message) return
  let option = ''
  if (media) {
    const item = serverMessageId(media.messageId)
    if (!item) return
    if (media.zone === 'comment') {
      // The comment belongs to the discussion group. Its link starts at the channel post.
      option = 'comment=' + item
    } else {
      if (media.chatId !== post.chatId) return
      message = item
      option = 'single'
    }
  }
  return {
    web: `https://t.me/c/${channel}/${message}` + (option ? '?' + option : ''),
    desktop: `tg://privatepost?channel=${channel}&post=${message}` + (option ? '&' + option : ''),
  }
}
export function postLink(post: LinkPost) {
  return telegramLinks(post)?.web ?? ''
}
export function taskProgress(t: Pick<Task, 'state' | 'saved' | 'skipped' | 'count'>) {
  if (t.state === 'completed' || t.skipped) {
    const left = t.count - t.saved - t.skipped
    return (
      '已保存 ' + t.saved + (t.skipped ? ' · 跳过 ' + t.skipped : '') + (left > 0 ? ' · 剩余 ' + left : '')
    )
  }
  return '已保存 ' + t.saved + ' / ' + t.count
}
export function scopeChanged(prev: Rule, next: Rule) {
  return (
    prev.range !== next.range ||
    terms(prev.filter).join(' ') !== terms(next.filter).join(' ') ||
    ['main', 'comments'].some((key) => {
      const field = key as 'main' | 'comments'
      return [...prev[field]].sort().join() !== [...next[field]].sort().join()
    })
  )
}
type ConflictItem = Pick<Rule, 'id' | 'name' | 'dup'>
export interface RuleConflicts {
  exact?: ConflictItem | null
  overlaps?: ConflictItem[]
}
export function conflictPrompt(result: RuleConflicts, dup: Duplicate, restore = false) {
  const { exact, overlaps } = result
  if (exact) return {
    existing: exact.id,
    title: '已有相同订阅',
    body: '「' + exact.name + '」使用相同来源、筛选条件和保存策略。' +
      (restore ? '原订阅仍保留在归档中。' : '打开已有订阅会放弃当前草稿。'),
    accept: '查看已有订阅',
  }
  if (!overlaps?.length) return
  const names = overlaps.slice(0, 3).map((s) => '「' + s.name + '」').join('、')
  const suffix = overlaps.length > 3 ? '等 ' + overlaps.length + ' 条订阅' : ''
  return {
    existing: '',
    title: '订阅范围可能重叠',
    body: '与' + names + suffix + '可能选中相同文件。已排队的文件不会重复入队。' +
      (dup === 'keep' || overlaps.some((item) => item.dup === 'keep')
        ? '有订阅选择了重复文件另存，可能保存多份。'
        : '已确认下载的文件会跳过。') +
      (restore ? '恢复后仍为暂停状态。' : ''),
    accept: restore ? '恢复为暂停' : '继续保存',
  }
}
export function checkSummary(report: NonNullable<Subscription['lastCheck']>) {
  if (report.scope === 'error') return '未能完成检查。' + report.issue
  const scope = report.scope === 'post'
    ? '复查 1 条主帖' + (report.comments != null ? '，读取 ' + report.comments + ' 条评论' : '')
    : (report.scope === 'head' ? '频道最新一页' : '频道续页') + '，新检查 ' + report.posts + ' 条主帖'
  return scope + '，发现 ' + report.newFiles + ' 项新匹配文件。' +
    (report.issue ? '未读全。' + report.issue : report.more ? '其余分页稍后继续检查。' : '')
}
