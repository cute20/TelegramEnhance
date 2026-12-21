import { computed, nextTick, onUnmounted, ref, shallowRef, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import type { Page, Route, Status, Subscription, Task } from './models'

export const status = shallowRef<Status>()
export const route = shallowRef<Route>({ page: 'library' })
const backStack: { route: Route; focus: HTMLElement | null }[] = []
export const connected = computed(() => !!(status.value?.authorized && status.value.accountId))
export const loadingError = ref('')
export const closing = ref(false)
export const toastText = ref('')
let toastTimer: ReturnType<typeof setTimeout>
export function toast(text: string) {
  toastText.value = text
  clearTimeout(toastTimer)
  toastTimer = setTimeout(() => {
    toastText.value = ''
  }, 5000)
}
export function message(reason: unknown) {
  if (typeof reason === 'string' && reason) return reason
  return reason instanceof Error ? reason.message : '操作未完成，请检查连接。'
}
export function openTelegram(event: MouseEvent, nativeUrl?: string) {
  event.preventDefault()
  const web = (event.currentTarget as HTMLAnchorElement).getAttribute('href')
  if (!web) return
  const plainClick = event.button === 0 && !event.ctrlKey && !event.metaKey && !event.shiftKey && !event.altKey
  const url = nativeUrl && status.value?.hasTelegramHandler && plainClick ? nativeUrl : web
  void invoke('open_telegram', { url }).catch((reason) => toast(message(reason)))
}
export const drafts = { download: shallowRef<Route>(), subscription: shallowRef<Route>() }
export const liveScan = shallowRef<{ id: string; draft: Route; reading: boolean; stop: () => void }>()
export function draftFor(r: Route) {
  return r.once ? drafts.download : drafts.subscription
}
export const blocked = ref(false)
export async function navigate(to: Route, push = true) {
  if (to.page === 'editor' && to.scan && to.scan.id === liveScan.value?.id &&
      liveScan.value.draft === drafts.download.value) to = liveScan.value.draft
  const draft = draftFor(to)
  if (blocked.value && draftFor(route.value).value) {
    toast('请先核对当前提交的结果。')
    return
  }
  if (to.page === 'editor' && draft.value && draft.value !== to) {
    const existing = draft.value
    if (!to.post && !to.edit && !to.scan && !to.source && !existing.edit && !!existing.once === !!to.once)
      to = existing
    else if (
      !(await confirmAction(
        '打开新表单？',
        '已有尚未提交的草稿。继续会丢弃这份草稿，已保存的选帖进度保留在下载任务中。',
        '继续',
      ))
    )
      return
    else if (existing !== draft.value) return
  }
  if (to === route.value) return
  if (push && route.value.page !== 'editor') {
    backStack.push({
      route: { ...route.value, scroll: window.scrollY },
      focus: document.activeElement instanceof HTMLElement ? document.activeElement : null,
    })
    if (backStack.length > 15) backStack.shift()
  } else backStack.length = 0
  route.value = to
  if (to.page !== 'editor' && status.value?.accountId)
    sessionStorage.setItem('last:' + status.value.accountId, to.page)
  void nextTick(() => {
    window.scrollTo(0, to.scroll ?? 0)
    document.querySelector('main')?.focus({ preventScroll: true })
  })
}
export function back(page: Page = 'library') {
  const prev = backStack.pop()
  if (!prev) return navigate({ page }, false)
  route.value = prev.route
  void nextTick(() => {
    window.scrollTo(0, prev.route.scroll ?? 0)
    if (prev.focus?.isConnected) prev.focus.focus({ preventScroll: true })
    else document.querySelector('main')?.focus({ preventScroll: true })
  })
}
export const question = shallowRef<{
  title: string
  body: string
  accept: string
  done: (ok: boolean) => void
}>()
export function confirmAction(title: string, body: string, accept: string): Promise<boolean> {
  question.value?.done(false)
  return new Promise((resolve) => {
    question.value = {
      title,
      body,
      accept,
      done: (ok) => {
        question.value = undefined
        resolve(ok)
      },
    }
  })
}

export class Unconfirmed extends Error {}
// Cancelling the wait cannot retract an IPC command already running in Rust.
// A lost acknowledgement must go through the same result check as a timeout.
async function requestDesktop<T>(input: object, timeout: number, signal?: AbortSignal) {
  if (signal?.aborted) throw new Error('已停止读取。')
  let stop!: () => void
  const interrupted = new Promise<never>((_, reject) => { stop = reject })
  const timer = setTimeout(stop, timeout)
  signal?.addEventListener('abort', stop, { once: true })
  try {
    return await Promise.race([invoke<T>('desk_api', { input }), interrupted])
  } catch (reason) {
    if (signal?.aborted) throw new Error('已停止读取。')
    if (typeof reason === 'string') throw new Error(reason)
    throw new Unconfirmed('应用未响应，暂时无法确认操作结果。')
  } finally {
    clearTimeout(timer)
    signal?.removeEventListener('abort', stop)
  }
}
// Capture the active identity at component creation. Queued writes and finally blocks
// must never pick up the identity of a subsequently connected account.
export function useWorkspaceApi() {
  const identity = status.value!
  return async function request<T = { ok: true }>(action: string, input: object = {}, signal?: AbortSignal) {
    if (identity.generation !== status.value?.generation || identity.accountId !== status.value?.accountId)
      throw new Error('账号已切换，请重新打开工作区。')
    return api<T>(action, input, signal)
  }
}
const publicActions = new Set([
  'status',
  'config',
  'connect',
  'disconnect',
  'logout',
  'auth',
  'resend',
  'testProxy',
  'quit',
  'diagnostics',
])
export async function api<T = { ok: true }>(
  action: string,
  input: object = {},
  signal?: AbortSignal,
): Promise<T> {
  const guarded = !publicActions.has(action)
  const { accountId, generation } = status.value ?? {}
  if (guarded && (!accountId || !connected.value)) throw new Error('当前账号未连接，请先在设置中登录。')
  const identityRequired =
    guarded || ['auth', 'resend', 'disconnect', 'logout', 'config', 'connect'].includes(action)
  const payload = identityRequired ? { ...input, action, accountId, generation } : { ...input, action }
  const data = await requestDesktop<T>(payload, action === 'status' ? 12000 : 120000, signal)
  if (guarded && (status.value?.accountId !== accountId || status.value?.generation !== generation))
    throw new Error('账号连接已变化，请重新核对内容。')
  return data
}

let statusSequence = 0
export async function refresh() {
  const seq = ++statusSequence
  try {
    const fresh = await api<Status>('status')
    if (seq !== statusSequence) return
    if (!fresh.prefs || !fresh.proxy || !fresh.stage) throw new Error('无法读取应用状态，请重新启动资源台。')
    if (
      status.value?.generation !== fresh.generation ||
      status.value?.accountId !== fresh.accountId ||
      (status.value?.authorized !== fresh.authorized && fresh.authorized)
    ) {
      const last = sessionStorage.getItem('last:' + fresh.accountId)
      // A tray quit request may arrive before the first status reply.
      if (status.value) question.value?.done(false)
      drafts.download.value = undefined
      liveScan.value = undefined
      drafts.subscription.value = undefined
      blocked.value = false
      status.value = fresh
      void navigate({ page: last === 'sub' || last === 'task' ? last : 'library' }, false)
      toastText.value = ''
    }
    status.value = fresh
    loadingError.value = ''
  } catch (err) {
    if (seq === statusSequence) loadingError.value = message(err)
  }
}
export function useBusy() {
  const busy = ref(false),
    error = ref('')
  async function run(action: () => Promise<void>) {
    if (busy.value) return
    busy.value = true
    error.value = ''
    try {
      await action()
    } catch (reason) {
      error.value = message(reason)
    } finally {
      busy.value = false
    }
  }
  return { busy, error, run }
}
export function usePoll(page: Page, fn: () => Promise<void>, interval = 5000) {
  let timer: ReturnType<typeof setTimeout>
  let sequence = 0
  function schedule() {
    const n = ++sequence
    clearTimeout(timer)
    const poll = async () => {
      if (route.value.page !== page || n !== sequence || document.hidden) return
      try {
        await fn()
      } finally {
        if (n === sequence) timer = setTimeout(poll, interval)
      }
    }
    void poll()
  }
  watch(route, schedule, { immediate: true })
  document.addEventListener('visibilitychange', schedule)
  onUnmounted(() => {
    ++sequence
    clearTimeout(timer)
    document.removeEventListener('visibilitychange', schedule)
  })
}

// A lost creation response is resolved before a second request can be issued.
export function useCreation() {
  const api = useWorkspaceApi()
  const unresolved = ref(false)
  let pending:
    | {
        action: 'create' | 'saveRule'
        body: object
        operationId: string
        done: (value: Task | Subscription) => void
      }
    | undefined
  async function submit() {
    if (!pending) return
    const request = pending
    const { action, body, operationId, done } = request
    try {
      const value = await api<(Task | Subscription) & {deliveryId?: string}>(action, {
        ...body, operationId, trackResult: true,
      })
      if (value.deliveryId === operationId) await acknowledge(operationId)
      pending = undefined
      unresolved.value = false
      done(value)
    } catch (err) {
      unresolved.value = err instanceof Unconfirmed
      if (!unresolved.value) pending = undefined
      throw err
    }
  }
  async function acknowledge(operationId: string) {
    // Receiving the original result already confirms success. A lost ack
    // leaves a recoverable banner, never an invitation to submit twice.
    try {
      await api('acknowledge', { operationId })
    } catch {
      void refresh()
    }
  }
  async function create<T extends Task | Subscription>(
    action: 'create' | 'saveRule',
    body: object,
    done: (value: T) => void,
  ) {
    if (pending) throw new Error('请先核对上一次提交的结果。')
    pending = {
      action,
      body: JSON.parse(JSON.stringify(body)),
      operationId: crypto.randomUUID(),
      done: (value) => done(value as T),
    }
    await submit()
  }
  async function lookup() {
    if (!pending) return
    const request = pending
    const found = await api<{ task?: Task; rule?: Subscription; deliveryId?: string }>('lookup', {
      operationId: request.operationId,
      trackResult: true,
    })
    const item = request.action === 'create' ? found.task : found.rule
    if (item) {
      if (found.deliveryId === request.operationId) await acknowledge(request.operationId)
      pending = undefined
      unresolved.value = false
      request.done(item)
    } else if (await confirmAction('暂未查到结果', '是否使用原操作编号和原参数重试？', '重试原操作')) {
      await submit()
    }
  }
  return { create, lookup, unresolved }
}
