import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import test from 'node:test'
import * as vue from 'vue'
import { compileScript, parse } from 'vue/compiler-sfc'
import ts from 'typescript'
import * as library from '../src/library.ts'
import * as postCardContent from '../src/postCardContent.ts'

function compileComponent(name) {
  const parsed = parse(readFileSync(new URL(`../src/components/${name}.vue`, import.meta.url), 'utf8'), { filename: `${name}.vue` })
  assert.deepEqual(parsed.errors, [])
  const compiled = ts.transpileModule(compileScript(parsed.descriptor, { id: `test-${name}` }).content, {
    fileName: `${name}.ts`, compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  }).outputText
  return new Function('require', 'module', 'exports', 'window', compiled)
}
const evaluateImport = compileComponent('LibraryChannelImport')
const evaluateWorkspace = compileComponent('LibraryWorkspace')
const CHANNEL = { id: '-1009007199254740993', title: 'Synthetic channel' }
const OTHER_CHANNEL = { id: '-1009007199254740994', title: 'Another synthetic channel' }
const MESSAGE_IDS = ['9007199254740993000', '9007199254740992999', '9007199254740992998']
const CHANNELS_PATH = '/library/import/channels'
const PREVIEW_PATH = '/library/import/history'
const POSTS_PATH = '/library/import/posts'
class ApiError extends Error {
  constructor(message, status) { super(message); this.name = 'ApiError'; this.status = status }
}
const flush = async () => { await vue.nextTick(); await new Promise(setImmediate) }
const deferred = () => {
  let resolve
  const promise = new Promise(yes => { resolve = yes })
  return { promise, resolve }
}
const channels = (overrides = {}) => ({ items: [CHANNEL, OTHER_CHANNEL], scope: 'MANAGED_CHANNELS', partial: false, warnings: [], ...overrides })
const preview = (count = 3, overrides = {}) => ({
  channel: CHANNEL, items: MESSAGE_IDS.slice(0, count).map((messageId, index) => ({ messageId, albumId: index ? null : '77', title: `Synthetic post ${index + 1}` })),
  scope: 'CHANNEL_PAGE', limit: 10, nextCursor: 'opaque:first+/==', exhausted: false, hasMore: true, warnings: [], ...overrides,
})
const imported = (created = true, overrides = {}, index = 0) => ({ post: {
  key: `synthetic-post-${index}`, accountId: '1', channelId: CHANNEL.id, mainMessageId: MESSAGE_IDS[index], channelTitle: CHANNEL.title,
  title: 'Synthetic post', text: '', albumId: index ? null : '77', mainMessages: [{ chatId: CHANNEL.id, messageId: MESSAGE_IDS[index], link: null }], mainMedia: [], discussionChatId: null,
  discussionRootMessageId: null, discussionRoots: [], canReadComments: false, coverage: 'UNAVAILABLE', warnings: [], ...overrides,
}, created })
const request = (path, result, { method = 'GET', body, timeout } = {}) => ({ path, result, method, body, timeout })
const channelRequest = result => request(CHANNELS_PATH, result, { timeout: 60000 })
const previewRequest = (result, cursor = null) => request(PREVIEW_PATH, result, { method: 'POST', body: { channelId: CHANNEL.id, cursor }, timeout: 60000 })
const postRequest = (result, index = 0) => request(POSTS_PATH, result, { method: 'POST', body: { channelId: CHANNEL.id, messageId: MESSAGE_IDS[index] }, timeout: 90000 })

function mount(t, evaluate, initialSteps, initialProps = {}) {
  const steps = [...initialSteps], calls = [], failures = [], events = [], hooks = [], timers = []
  const props = vue.reactive({ authorized: true, available: true, accountId: '1', ...initialProps })
  const scope = vue.effectScope()
  let destroyed = false
  const api = async (path, options = {}) => {
    const call = { path, method: options.method ?? 'GET', body: options.body, timeout: options.timeout }
    calls.push(call)
    const expected = steps.shift()
    try {
      assert.ok(expected, `Unexpected request: ${call.method} ${path}`)
      assert.deepEqual(call, { path: expected.path, method: expected.method, body: expected.body, timeout: expected.timeout })
    } catch (error) { failures.push(error); throw error }
    if (expected.result instanceof Error) throw expected.result
    return expected.result
  }
  const modules = { vue: { ...vue, onBeforeUnmount: callback => hooks.push(callback) }, '../api': { api, ApiError }, '../library': library, '../postCardContent': postCardContent }
  const module = { exports: {} }
  evaluate(name => {
    if (name.endsWith('.vue')) return {}
    assert.ok(Object.hasOwn(modules, name), `Unexpected component dependency: ${name}`)
    return modules[name]
  }, module, module.exports, { scrollY: 0, scrollTo() {}, setTimeout: callback => { timers.push(callback); return timers.length } })
  const state = scope.run(() => module.exports.default.setup(props, { expose() {}, emit: (...event) => events.push(event) }))
  const destroy = () => {
    if (destroyed) return
    destroyed = true; hooks.forEach(callback => callback()); scope.stop()
  }
  t.after(() => { destroy(); assert.deepEqual(failures, []); assert.equal(steps.length, 0, 'Expected API steps must all execute') })
  return { state, props, calls, events, timers, destroy, expect: (...next) => steps.push(...next), postCalls: () => calls.filter(call => call.path === POSTS_PATH) }
}
async function setupImport(t, result = channels(), props = {}) {
  const accessible = (props.authorized ?? true) && (props.available ?? true) && (Object.hasOwn(props, 'accountId') ? !!props.accountId : true)
  const f = mount(t, evaluateImport, accessible ? [channelRequest(result)] : [], props)
  await flush()
  return f
}

const endPage = (count = 3, overrides = {}) => preview(count, { nextCursor: null, exhausted: true, hasMore: false, ...overrides })
const ids = f => [...f.state.candidates.values()].map(item => item.messageId)
async function showResults(f, result = endPage()) {
  f.state.selectChannel(CHANNEL.id)
  f.expect(previewRequest(result))
  await f.state.scanChannel(true)
  assert.equal(f.state.scanComplete.value, true)
}
async function nextTurn(f) {
  assert.ok(f.timers.length, 'The operation must yield to controls between requests')
  f.timers.shift()()
  await flush()
}

test('one refresh reads the whole channel, including pages with every post already imported', async t => {
  const f = await setupImport(t, channels({ partial: true, warnings: ['Synthetic partial channel list'] }))
  f.state.selectChannel(CHANNEL.id)
  assert.equal(f.calls.length, 1, 'Choosing a channel does not read or import its history')
  assert.equal(f.state.channels.value.partial, true)
  f.expect(
    previewRequest(preview(0)),
    previewRequest(preview(1, { nextCursor: 'opaque:second', warnings: ['Synthetic warning'] }), 'opaque:first+/=='),
    previewRequest(endPage(3, {
      items: [{ messageId: '9007199254740992997', albumId: '77', title: 'Older album member' }, ...preview().items.slice(1)],
      warnings: ['Synthetic warning'],
    }), 'opaque:second'),
  )

  const scan = f.state.scanChannel(true)
  await flush()
  assert.equal(f.state.scanComplete.value, false)
  assert.equal(f.state.candidates.size, 0)
  await nextTurn(f)
  assert.deepEqual(ids(f), [MESSAGE_IDS[0]])
  f.state.togglePost('album:77')
  assert.equal(f.state.canImport.value, false, 'While reading, selection stays available and importing waits')
  await nextTurn(f)
  await scan

  assert.equal(f.state.scanComplete.value, true)
  assert.deepEqual(ids(f), MESSAGE_IDS)
  assert.deepEqual([...f.state.selected], ['album:77'], 'Selections survive appended results')
  assert.deepEqual([...f.state.warnings], ['Synthetic warning'])
  assert.deepEqual(f.postCalls(), [])
  assert.equal(f.calls.some(call => call.path.includes('/all/')), false)
})

test('all pending rows start unchecked and only explicitly selected posts are saved', async t => {
  const f = await setupImport(t)
  await showResults(f)
  await f.state.importSelected()
  assert.equal(f.postCalls().length, 0)
  f.state.toggleAll()
  assert.equal(f.state.allSelected.value, true)
  f.state.togglePost('message:' + MESSAGE_IDS[1])

  const first = deferred()
  f.expect(postRequest(first.promise), postRequest(imported(false, {}, 2), 2))
  const running = f.state.importSelected()
  await flush()
  assert.equal(f.postCalls().length, 1)

  first.resolve(imported(true, { mainMessageId: '9007199254740992910' }))
  await flush()
  assert.deepEqual(ids(f), MESSAGE_IDS.slice(1), 'The confirmed album disappears even with a different canonical message')
  await nextTurn(f)
  await running
  assert.deepEqual(ids(f), [MESSAGE_IDS[1]])
  assert.deepEqual(f.postCalls().map(call => call.body.messageId), [MESSAGE_IDS[0], MESSAGE_IDS[2]])
  assert.deepEqual(f.state.progress.value, { completed: 2, total: 2 })
  assert.equal(f.state.selected.size, 0)
})

test('all and cancel all cover the entire accumulated list', async t => {
  const f = await setupImport(t)
  await showResults(f)
  f.state.toggleAll()
  assert.equal(f.state.selected.size, 3)
  f.state.toggleAll()
  assert.equal(f.state.selected.size, 0)
  assert.deepEqual(f.postCalls(), [])
})

test('an exhausted empty refresh stays empty and cannot import', async t => {
  const f = await setupImport(t)
  await showResults(f, endPage(0))
  assert.equal(f.state.scanComplete.value, true)
  f.state.toggleAll()
  await f.state.importSelected()
  assert.equal(f.state.canImport.value, false)
  assert.deepEqual(f.postCalls(), [])
})

test('stopping a scan accepts the in-flight page and resumes from its confirmed cursor', async t => {
  const f = await setupImport(t)
  f.state.selectChannel(CHANNEL.id)
  const first = deferred()
  f.expect(previewRequest(first.promise))
  const running = f.state.scanChannel(true)
  await flush()
  f.state.stop()
  first.resolve(preview(1))
  await running
  assert.deepEqual(ids(f), [MESSAGE_IDS[0]])
  assert.equal(f.state.scanComplete.value, false)
  assert.equal(f.timers.length, 0)
  f.state.toggleAll()
  f.expect(previewRequest(endPage(2, { items: preview().items.slice(1) }), 'opaque:first+/=='))
  await f.state.scanChannel(false)
  assert.equal(f.state.scanComplete.value, true)
  assert.deepEqual(ids(f), MESSAGE_IDS)
  assert.equal(f.state.selected.size, 1)
})

test('history that stalls with partial results stays resumable, and a cycling cursor is rejected', async t => {
  const f = await setupImport(t)
  f.state.selectChannel(CHANNEL.id)
  f.expect(
    previewRequest(preview(1)),
    previewRequest(preview(1, { nextCursor: null, hasMore: false }), 'opaque:first+/=='),
  )
  const running = f.state.scanChannel(true)
  await flush()
  await nextTurn(f)
  await running
  assert.equal(f.state.scanComplete.value, false)
  assert.deepEqual(ids(f), [MESSAGE_IDS[0]])
  assert.match(f.state.error.value, /暂未读完/)

  f.expect(previewRequest(preview(2), 'opaque:first+/=='))
  await f.state.scanChannel(false)
  assert.deepEqual(ids(f), [MESSAGE_IDS[0]])
  assert.match(f.state.error.value, /无法确认/)
  assert.deepEqual(f.postCalls(), [])
})

for (const inFlight of [true, false]) {
  test('stopping import preserves the last receipt and remaining selection ' + (inFlight ? 'during a write' : 'between writes'), async t => {
    const f = await setupImport(t)
    await showResults(f)
    f.state.toggleAll()
    const write = deferred()
    f.expect(postRequest(write.promise))
    const running = f.state.importSelected()
    await flush()
    if (inFlight) f.state.stop()
    write.resolve(imported())
    await flush()
    if (!inFlight) {
      f.state.stop()
      await nextTurn(f)
    }
    await running
    assert.equal(f.postCalls().length, 1)
    assert.deepEqual(ids(f), MESSAGE_IDS.slice(1))
    assert.equal(f.state.progress.value.completed, 1)
    assert.equal(f.state.canImport.value, true)
  })
}

for (const [problem, failure] of [
  ['timeout', new Error('Synthetic timeout')],
  ['wrong account', imported(true, { accountId: '2' }, 1)],
  ['wrong channel', imported(true, { channelId: OTHER_CHANNEL.id }, 1)],
  ['wrong message', imported(true, { mainMessageId: MESSAGE_IDS[2] }, 1)],
]) {
  test('unconfirmed receipt blocks further writes until an explicit refresh after ' + problem, async t => {
    const f = await setupImport(t)
    await showResults(f)
    f.state.toggleAll()
    f.expect(postRequest(imported()), postRequest(failure, 1))
    const running = f.state.importSelected()
    await flush()
    await nextTurn(f)
    await running
    assert.equal(f.state.progress.value.completed, 1)
    assert.equal(f.state.canImport.value, false)
    assert.match(f.state.error.value, /刷新整个频道/)
    await f.state.importSelected()
    assert.equal(f.postCalls().length, 2)

    f.expect(previewRequest(endPage(1, { items: preview().items.slice(2) })))
    await f.state.scanChannel(true)
    assert.deepEqual(ids(f), [MESSAGE_IDS[2]])
    assert.equal(f.state.selected.size, 1)
    assert.equal(f.state.importNeedsRefresh.value, false)
  })
}

test('an album receipt must include the exact selected member', async t => {
  const f = await setupImport(t)
  await showResults(f, endPage(1))
  f.state.toggleAll()
  f.expect(postRequest(imported(true, { mainMessages: [{ chatId: CHANNEL.id, messageId: '100' }] })))
  await f.state.importSelected()
  assert.equal(f.state.progress.value.completed, 0)
  assert.notEqual(f.state.candidates.size, 0)
  assert.equal(f.state.importNeedsRefresh.value, true)
})

test('a failed same-channel refresh keeps the previous candidates and selections until a full refresh succeeds', async t => {
  const f = await setupImport(t)
  await showResults(f)
  f.state.toggleAll()
  f.expect(previewRequest(preview(1)), previewRequest(new Error('频道暂时无法读取'), 'opaque:first+/=='))
  const running = f.state.scanChannel(true)
  await flush()
  await nextTurn(f)
  await running
  assert.deepEqual(ids(f), MESSAGE_IDS)
  assert.equal(f.state.selected.size, MESSAGE_IDS.length)
  assert.equal(f.state.canImport.value, false)

  f.expect(previewRequest(endPage(1, { items: preview().items.slice(2) }), 'opaque:first+/=='))
  await f.state.scanChannel(false)
  assert.deepEqual(ids(f), [MESSAGE_IDS[0], MESSAGE_IDS[2]])
  assert.equal(f.state.selected.size, 2)
  assert.equal(f.state.canImport.value, true)
})

test('channel changes clear previous results without reading the new channel automatically', async t => {
  const f = await setupImport(t)
  await showResults(f)
  f.state.toggleAll()
  f.state.selectChannel(OTHER_CHANNEL.id)
  assert.equal(f.state.candidates.size, 0)
  assert.equal(f.state.selected.size, 0)
  assert.equal(f.state.scanningStarted.value, false)
  assert.equal(f.calls.length, 2)
})

test('recovering the connection lets the user resume from the last confirmed history cursor', async t => {
  const f = await setupImport(t)
  f.state.selectChannel(CHANNEL.id)
  const pending = deferred()
  f.expect(previewRequest(preview(1)), previewRequest(pending.promise, 'opaque:first+/=='))
  const running = f.state.scanChannel(true)
  await flush()
  await nextTurn(f)
  f.props.available = false
  await flush()
  pending.resolve(endPage(3))
  await running
  f.props.available = true
  await flush()
  assert.deepEqual(ids(f), [MESSAGE_IDS[0]])
  assert.equal(f.state.scanComplete.value, false)
  f.expect(previewRequest(endPage(3), 'opaque:first+/=='))
  await f.state.scanChannel(false)
  assert.deepEqual(ids(f), MESSAGE_IDS)
})

for (const interrupt of ['account', 'unmount']) {
  for (const phase of ['channels', 'scan', 'import']) {
    test(interrupt + ' invalidates a delayed ' + phase + ' response', async t => {
      const pending = deferred()
      const f = await setupImport(t, phase === 'channels' ? pending.promise : channels())
      let running
      if (phase === 'scan') {
        f.state.selectChannel(CHANNEL.id)
        f.expect(previewRequest(pending.promise))
        running = f.state.scanChannel(true)
      } else if (phase === 'import') {
        await showResults(f)
        f.state.toggleAll()
        f.expect(postRequest(pending.promise))
        running = f.state.importSelected()
      }
      await flush()
      if (interrupt === 'account') {
        f.expect(channelRequest(channels({ items: [OTHER_CHANNEL] })))
        f.props.accountId = '2'
      } else f.destroy()
      await flush()
      pending.resolve(phase === 'channels' ? channels() : phase === 'scan' ? endPage(3) : imported())
      await running
      await flush()
      if (interrupt === 'account') {
        assert.deepEqual(f.state.channels.value.items, [OTHER_CHANNEL])
        assert.equal(f.state.selectedChannelId.value, '')
        assert.equal(f.state.candidates.size, 0)
      }
      assert.equal(f.state.progress.value?.completed ?? 0, 0)
      assert.equal(f.postCalls().length, phase === 'import' ? 1 : 0)
    })
  }
}

for (const [missing, value, restored] of [['authorized', false, true], ['available', false, true], ['accountId', null, '1']]) {
  test('requests require ' + missing, async t => {
    const f = await setupImport(t, channels(), { [missing]: value })
    await f.state.loadChannels()
    await f.state.scanChannel(true)
    await f.state.importSelected()
    assert.equal(f.calls.length, 0)
    f.expect(channelRequest(channels()))
    f.props[missing] = restored
    await flush()
    assert.equal(f.calls.length, 1)
  })
}

test('returning from import refreshes the catalog while preserving existing filters, page and view', async t => {
  const catalogPath = '/library/catalog?tags=&keywords=&limit=20&offset=0&sort=published-desc'
  const catalog = { items: [], limit: 20, offset: 0, total: 0, indexedPosts: 0, indexedChannels: 0, hasMore: false, scope: 'INDEXED_ONLY' }
  const f = mount(t, evaluateWorkspace, [request('/library/channels', []), request(catalogPath, catalog)])
  await flush()
  f.state.selectedChannels.value = [CHANNEL.id]
  f.state.appliedTags.value = f.state.tagsInput.value = '旅行'
  f.state.appliedKeywords.value = f.state.keywordsInput.value = '周末'
  f.state.offset.value = 40; f.state.view.value = 'list'; f.state.selectedPostKey.value = 'synthetic-selected'
  f.state.openImport()
  await flush()
  assert.equal(f.state.mode.value, 'import')
  assert.equal(f.state.selectedPostKey.value, '')
  assert.equal(f.calls.length, 2)
  const query = new URLSearchParams({ tags: '旅行', keywords: '周末', limit: '20', offset: '40', sort: 'published-desc' })
  query.append('channelIds', CHANNEL.id)
  f.expect(request('/library/channels', [{ ...CHANNEL, indexedPosts: 1 }]), request(`/library/catalog?${query}`, { ...catalog, offset: 40, total: 41, indexedPosts: 41, indexedChannels: 1 }))
  f.state.mode.value = 'catalog'
  await flush()
  assert.equal(f.calls.length, 4)
  assert.deepEqual(f.state.selectedChannels.value, [CHANNEL.id])
  assert.equal(f.state.appliedTags.value, '旅行'); assert.equal(f.state.appliedKeywords.value, '周末')
  assert.equal(f.state.offset.value, 40); assert.equal(f.state.view.value, 'list')
  assert.equal(f.state.catalog.value.indexedPosts, 41)
})

test('removing the last post on a catalog page returns to the last valid page', async t => {
  const query = offset => '/library/catalog?tags=&keywords=&limit=20&offset=' + offset + '&sort=published-desc'
  const row = { post: imported().post, updatedAt: 1, tags: [] }
  const lastPage = { items: [row], limit: 20, offset: 20, total: 21, indexedPosts: 21, indexedChannels: 1, hasMore: false, scope: 'INDEXED_ONLY' }
  const previousPage = { ...lastPage, items: [], offset: 0, total: 20, indexedPosts: 20 }
  const f = mount(t, evaluateWorkspace, [
    request('/library/channels', [{ ...CHANNEL, indexedPosts: 21 }]),
    request(query(0), { ...lastPage, offset: 0, hasMore: true }),
  ])
  await flush()
  f.expect(request(query(20), lastPage))
  await f.state.loadCatalog(20)

  f.state.openPost(row.post.key)
  f.expect(request('/library/channels', [{ ...CHANNEL, indexedPosts: 20 }]),
    request(query(20), { ...previousPage, offset: 20 }), request(query(0), previousPage))
  f.state.postRemoved(row.post.key)
  assert.equal(f.state.selectedPostKey.value, '')
  assert.deepEqual(f.state.catalog.value.items, [])
  await flush()
  assert.equal(f.state.offset.value, 0)
  assert.equal(f.state.catalog.value.indexedPosts, 20)
})
