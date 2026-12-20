import test from 'node:test'
import assert from 'node:assert/strict'
import {
  beijingDate,
  checkSummary,
  conflictPrompt,
  matchPost,
  content,
  scopeChanged,
  timeRange,
  postLink,
  telegramLinks,
  isPostLink,
  librarySource,
  taskProgress,
  unique,
  bytes,
  downloadEstimate,
} from '../src/logic.ts'
import { initialForm } from '../src/form.ts'

test('confirmation explains queued, historical and within-selection skips and separates disks', () => {
  const estimate = { queued: 1, known: 3, within: 2, count: 4, bytes: 2048, targetShort: 0, cacheShort: 1048576 }
  const summary = downloadEstimate({ estimate })
  assert.match(summary, /1 项已在其他批次/)
  assert.match(summary, /3 项有下载记录/)
  assert.match(summary, /2 项在本次选择中重复/)
  assert.match(summary, /预计新下载 4 项，2 KB/)
  assert.match(summary, /缓存盘预计还差 1 MB/)
  assert.doesNotMatch(summary, /保存盘预计还差/)
})

test('new subscriptions default to future posts and video comments only', () => {
  const f = initialForm({ page: 'editor' }, 'D:\\docs', 'skip')
  assert.equal(f.range, 'new')
  assert.equal(content(f), '评论视频')
  assert.equal(initialForm({ page: 'editor', once: true }, 'D:\\docs', 'skip').range, 'month')
})
test('editing a draft cannot modify live rule media', () => {
  const sub = initialForm({ page: 'editor' }, 'D:\\docs', 'skip')
  const f = initialForm({ page: 'editor', edit: sub }, '', 'keep')
  f.comments.push('photo')
  assert.deepEqual(sub.comments, ['video'])
  assert.equal(f.dup, 'skip')
  assert.equal(scopeChanged(f, { ...f, dir: 'D:\\other', comments: ['photo', 'video'] }), false)
  assert.equal(scopeChanged(f, sub), true)
  assert.equal(scopeChanged(f, { ...f, range: 'month' }), true)
})
test('post links preserve 64-bit TDLib message ids and limit sources to telegram', () => {
  const link = postLink({ chatId: '-1001234', messageId: String(8273640n << 20n) })
  assert.equal(link, 'https://t.me/c/1234/8273640')
  assert.equal(isPostLink(link), true)
  assert.equal(isPostLink('https://t.me/Example_Name/42?single'), true)
  assert.equal(isPostLink('https://t.me.example/a/1234'), false)
  assert.equal(isPostLink('https://t.me/name'), false)
  assert.equal(postLink({ chatId: '1', messageId: 'bad' }), '')
})
test('Telegram links select the exact post, album member or discussion comment', () => {
  const mid = n => String(BigInt(n) << 20n)
  const post = { chatId: '-1003141592653', messageId: mid(200) }
  const web = 'https://t.me/c/3141592653/200'
  const desktop = 'tg://privatepost?channel=3141592653&post=200'
  assert.deepEqual(telegramLinks(post), { web, desktop })
  const file = { zone: 'main', chatId: post.chatId, messageId: mid(201) }
  assert.deepEqual(telegramLinks(post, file), {
    web: 'https://t.me/c/3141592653/201?single',
    desktop: 'tg://privatepost?channel=3141592653&post=201&single',
  })
  const comment = { zone: 'comment', chatId: '-1001111111111', messageId: mid(912345678) }
  assert.deepEqual(telegramLinks(post, comment), {
    web: web + '?comment=912345678',
    desktop: desktop + '&comment=912345678',
  })
  for (const channel of ['1234', '3141592653', '11234567890']) {
    const link = 'https://t.me/c/' + channel + '/200'
    assert.equal(postLink({ ...post, chatId: librarySource(link).channel }), link)
  }
  assert.equal(telegramLinks({ ...post, sourceStatus: 'deleted' }, comment), undefined)
  assert.equal(telegramLinks(post, { ...file, sourceDeleted: true }), undefined)
  assert.equal(telegramLinks(post, { ...file, chatId: '-1001111111111' }), undefined)
  assert.equal(telegramLinks(post, { ...comment, zone: 'bot' }), undefined)
  for (const messageId of ['0', '-1', '1048577', 'abc', '1048576&comment=77']) {
    assert.equal(postLink({ ...post, messageId }), '')
    assert.equal(telegramLinks(post, { ...comment, messageId }), undefined)
  }
})
test('a post can preview its whole channel without changing the single download source', () => {
  const post = 'https://t.me/c/3141592653/199'
  assert.deepEqual(librarySource(post + '?single'), { channel: '-1003141592653', post })
  assert.deepEqual(librarySource('t.me/c/1234'), { channel: '-1000000001234' })
  assert.deepEqual(librarySource('https://telegram.me/SampleName/7'), {
    channel: '@SampleName', post: 'https://t.me/SampleName/7',
  })
  assert.deepEqual(librarySource('https://t.me/SampleName'), { channel: '@SampleName' })
  assert.deepEqual(librarySource('-1003141592653'), { channel: '-1003141592653' })
  assert.equal(librarySource('https://t.me/+demo_token').invite, true)
  assert.equal(librarySource('https://t.me/joinchat/example_123').invite, true)
  for (const link of ['https://t.me.example/c/1234/1', 'https://t.me@elsewhere/c/1234/1', 'https://t.me/c/12/abc']) {
    assert.deepEqual(librarySource(link), { channel: link })
  }
  assert.equal(isPostLink(post), true)
})
test('inclusive Beijing days and all keywords', () => {
  const post = { text: 'Trip #Video 新照片', date: Date.parse('2025-04-05T16:00Z') / 1000 }
  assert.equal(beijingDate(post.date), '2025-04-06')
  assert.equal(matchPost(post, '  #video  照片 ', '2025-04-06', '2025-04-06'), '')
  assert.equal(matchPost(post, 'trip 记录'), '主帖文字不匹配')
  assert.equal(matchPost(post, '', '', '2025-04-05'), '日期不匹配')
  assert.equal(matchPost({ ...post, date: 0 }, '', '2025-04-05'), '发布时间未知')
})
test('tag terms match only whole, case-insensitive tags and combine with keywords', () => {
  const post = { date: 1, text: '假期推荐 #旅行社 #Video_2' }
  assert.equal(matchPost(post, '#旅行'), '主帖文字不匹配')
  assert.equal(matchPost(post, '#Video'), '主帖文字不匹配')
  assert.equal(matchPost(post, '旅行 #VIDEO_2 推荐'), '')
  assert.equal(matchPost({ ...post, text: '看 #旅行，#摄影' }, '#摄影 #旅行'), '')
  assert.equal(matchPost({ ...post, text: '看#旅行' }, '#旅行'), '主帖文字不匹配')
  const rule = { range: 'all', main: [], comments: ['video'], filter: '推荐 #Video_2' }
  assert.equal(scopeChanged(rule, { ...rule, filter: '#video_2  推荐  推荐' }), false)
})
test('conflict warnings link exact matches and explain the overlapping duplicate policy', () => {
  const item = { id: 'r1', name: '旅行频道', dup: 'skip' }
  assert.equal(conflictPrompt({ overlaps: [] }, 'skip'), undefined)
  const duplicate = conflictPrompt({ exact: item }, 'skip', true)
  assert.equal(duplicate.existing, 'r1')
  assert.match(duplicate.body, /保留在归档/)
  const overlap = conflictPrompt({ overlaps: [item] }, 'skip')
  assert.match(overlap.body, /旅行频道.*会跳过/)
  assert.equal(overlap.existing, '')
  assert.match(conflictPrompt({ overlaps: [{ ...item, dup: 'keep' }] }, 'skip', true).body, /保存多份.*暂停/)
})
test('manual check reports separate pages, partial reads and errors from cumulative results', () => {
  const report = { scope: 'head', posts: 3, comments: null, newFiles: 2, more: true, issue: '' }
  assert.match(checkSummary(report), /最新一页.*3 条主帖.*2 项.*分页/)
  assert.match(checkSummary({ ...report, scope: 'post', comments: 8, issue: '限流' }), /8 条评论.*限流/)
  assert.equal(checkSummary({ ...report, scope: 'error', issue: '权限不足' }), '未能完成检查。权限不足')
})
test('cross-midnight windows', () => {
  assert.equal(timeRange({ start: '', end: '' }), '全天')
  assert.equal(timeRange({ start: '22:00', end: '06:00' }), '22:00 至 次日 06:00 · 北京时间')
  assert.equal(timeRange({ start: '22:00', end: '22:00' }), '请检查时段')
})
test('deduplicate media by opaque id without losing different parts of one post', () => {
  assert.deepEqual(unique([{ id: 'x.0', fileId: 1 }, { id: 'x.1' }, { id: 'x.0', fileId: 2 }]), [
    { id: 'x.0', fileId: 2 },
    { id: 'x.1' },
  ])
})
test('skipped files are never counted as saved', () => {
  assert.equal(taskProgress({ state: 'completed', count: 5, saved: 2, skipped: 3 }), '已保存 2 · 跳过 3')
  assert.equal(
    taskProgress({ state: 'running', count: 5, saved: 2, skipped: 1 }),
    '已保存 2 · 跳过 1 · 剩余 2',
  )
  assert.equal(bytes(11 * 1024 ** 3), '11 GB')
  assert.equal(bytes(-1), '未知')
})
