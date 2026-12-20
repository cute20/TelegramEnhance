import { computed, nextTick, onUnmounted, ref, shallowRef, watch } from 'vue'
import type { Page, Route, Status, Subscription, Task } from './models'

const sessionKey = 'resourceDeskSession'
const fragment = new URLSearchParams(location.hash.slice(1))
if (fragment.has('token')) {
  sessionStorage.setItem(sessionKey, fragment.get('token')!)
  history.replaceState(null, '', location.pathname + location.search)
}
export const token = sessionStorage.getItem(sessionKey)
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
  return reason instanceof Error ? reason.message : '操作未完成，请检查连接。'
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
  if (!token) throw new Error('请双击 TelegramEnhance.exe 打开资源台，获取有效的本机访问凭证。')
  const guarded = !publicActions.has(action)
  const { accountId, generation } = status.value ?? {}
  if (guarded && (!accountId || !connected.value)) throw new Error('当前账号未连接，请先在设置中登录。')
  const identityRequired =
    guarded || ['auth', 'resend', 'disconnect', 'logout', 'config', 'connect'].includes(action)
  const payload = identityRequired ? { ...input, action, accountId, generation } : { ...input, action }
  const timeout = AbortSignal.timeout(action === 'status' ? 12000 : 120000)
  let response: Response, data
  try {
    response = await fetch('/api', {
      method: 'POST',
      credentials: 'omit',
      cache: 'no-store',
      redirect: 'error',
      signal: signal ? AbortSignal.any([timeout, signal]) : timeout,
      headers: { 'Content-Type': 'application/json', 'X-Session': token },
      body: JSON.stringify(payload),
    })
    if (response.status !== 413) data = await response.json()
  } catch {
    if (signal?.aborted) throw new Error('已停止读取。')
    throw new Unconfirmed('本机服务未响应，暂时无法确认操作结果。')
  }
  if (guarded && (status.value?.accountId !== accountId || status.value?.generation !== generation))
    throw new Error('账号连接已变化，请重新核对内容。')
  if (response.status === 413) throw new Error('本次选帖内容过多，请分段选择较小的日期范围。')
  if (!response.ok)
    throw new Error(
      data?.error ||
        (response.status === 401 ? '本机访问凭证已失效，请双击 TelegramEnhance.exe 重新打开。' : '操作未完成，请重试。'),
    )
  return data as T
}

let statusSequence = 0
export async function refresh() {
  const seq = ++statusSequence
  try {
    const fresh = await api<Status>('status')
    if (seq !== statusSequence) return
    if (!fresh.prefs || !fresh.proxy || !fresh.stage) throw new Error('无法确认服务状态，请重新启动资源台。')
    if (
      status.value?.generation !== fresh.generation ||
      status.value?.accountId !== fresh.accountId ||
      (status.value?.authorized !== fresh.authorized && fresh.authorized)
    ) {
      const last = sessionStorage.getItem('last:' + fresh.accountId)
      question.value?.done(false)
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
