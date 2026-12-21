export interface ProxySettings {
  type: 'DIRECT' | 'SYSTEM' | 'SOCKS5' | 'HTTP'
  host: string
  port: number
  username: string
  hasPassword: boolean
}
export type Duplicate = 'skip' | 'keep'
export interface Preferences {
  dir: string
  dup: Duplicate
  parallel: number
  reserveMb: number
  cacheMb: number
}
export interface Status {
  platform: string
  hasTelegramHandler?: boolean
  trayAvailable: boolean
  pendingWrite?: { action: 'create' | 'saveRule'; operationId: string } | null
  backgroundError?: string | null
  nativeLoaded: boolean
  nativeVersion?: string
  accountId?: string | null
  generation: number
  authorized: boolean
  online: boolean
  stage:
    | 'DISCONNECTED'
    | 'STARTING'
    | 'WAIT_PHONE'
    | 'WAIT_CODE'
    | 'WAIT_PASSWORD'
    | 'WAIT_EMAIL'
    | 'WAIT_EMAIL_CODE'
    | 'WAIT_REGISTRATION'
    | 'WAIT_OTHER_DEVICE'
    | 'READY'
    | 'CLOSING'
    | 'ERROR'
  connectionState: string
  displayName?: string | null
  apiId?: number | null
  hasApiHash: boolean
  proxy: ProxySettings
  effectiveProxy: string | null
  error?: string | null
  hint?: string | null
  canResend: boolean
  resendIn?: number | null
  prefs: Preferences
  summary: { active: number; attention: number; subscriptions?: number; pending?: number }
  version: string
}
export interface Channel {
  id: string
  title: string
  managed: boolean
  username?: string | null
}
export type Kind = 'video' | 'photo' | 'audio' | 'document' | 'other'
export interface Media {
  id: string
  chatId: string
  messageId: string
  fileId: number
  remoteId: string
  uniqueId: string
  size: number
  name: string
  kind: Kind
  date: number
  thumbnail: boolean
  zone: 'main' | 'comment' | 'bot'
  sourceDeleted?: boolean
}
export interface Post {
  id: string
  chatId: string
  messageId: string
  channelTitle: string
  title: string
  text: string
  date: number
  main: Media[]
  managed: boolean
  complete: boolean
  warning?: string
}
export interface HistoryPage {
  items: Post[]
  cursor: string | null
  done: boolean
  channel: Channel
}
export interface CommentPage {
  items: Media[]
  cursor: string | null
  done: boolean
  hasDiscussion: boolean
}
export interface BotPage {
  waitSeconds: number
  items: Media[]
  botId: string
  title: string
  token: string
  hasNext: boolean
  nextLabel?: string
  waiting: boolean
  timedOut?: boolean
  warning?: string
}
export interface LibraryPost extends Post {
  sourceStatus: 'available' | 'unavailable' | 'deleted'
  cover?: Media | null
  tags?: string[]
  unseen: number
  files: number
}
export interface Detail extends LibraryPost {
  media: (Media & { unseen?: boolean })[]
  cursor: string | null
  done: boolean
}
export interface Scan {
  id: string
  title: string
  kind: string
  updated: number
  state: 'ready' | 'paused'
  progress?: { posts: number; selected: number; files?: number | null; postTitle?: string; unconfirmed?: number }
  snapshot: unknown
}
export interface Rule {
  id: string
  name: string
  source: string
  kind: 'channel' | 'post'
  main: Kind[]
  comments: Kind[]
  range: 'new' | 'month' | 'all'
  dir: string
  dup: Duplicate
  filter: string
  start: string
  end: string
  enabled: boolean
  revision: number
}
export interface Subscription extends Rule {
  chatId: string
  channelTitle: string
  state: 'paused' | 'watching' | 'downloading' | 'scheduled' | 'scanning' | 'attention' | 'archived'
  saved: number
  skipped: number
  bytes: number
  review: number
  blockedCount?: number
  heldCount?: number
  busy?: boolean
  checked: number
  rateLimited?: boolean
  checkPending?: boolean
  lastCheck?: {
    at: number
    scope: 'head' | 'continuation' | 'post' | 'error'
    posts: number
    comments: number | null
    newFiles: number
    more: boolean
    issue: string
  } | null
  nextAt: number
  lastAt: number
  issue: string
  sourceIssue?: boolean
  latest?: Task | null
}
export interface Task {
  id: string
  title: string
  source: string
  ruleId: string | null
  state:
    | 'queued'
    | 'running'
    | 'verifying'
    | 'retry'
    | 'space'
    | 'paused'
    | 'attention'
    | 'completed'
    | 'pausing'
  count: number
  saved: number
  skipped: number
  bytes: number
  totalBytes: number
  speed: number
  nextAt: number
  created: number
  updated: number
  dir: string
  dup: Duplicate
  issue: string
  bot: boolean
  hasEntry?: boolean
  needsEntry: boolean
  ruleHeld: boolean
  manual?: boolean
}
export interface TaskRow extends Task {
  batchNumber?: number
  batches?: {
    total: number
    active: number
    waiting: number
    paused: number
    completed: number
    attention: number
    offset?: number
    items?: TaskRow[]
  }
}
export interface TaskDetail extends Task {
  partialBytes: number
  revision: number
  files: {
    id: string
    name: string
    size: number
    kind: string
    path: string
    state: string
    bytes: number
    issue: string
    local?: 'saved' | 'missing' | 'invalid' | 'offline'
    replacementId?: string | null
    hasSource?: boolean
  }[]
  totalFiles: number
}
export type SourceKind = Rule['kind'] | 'bot'
export type Page = 'library' | 'task' | 'sub' | 'settings' | 'editor'
export interface Route {
  source?: string
  page: Page
  id?: string
  ruleId?: string
  ruleName?: string
  edit?: Subscription
  post?: Post
  scan?: Scan
  once?: boolean
  scroll?: number
}
