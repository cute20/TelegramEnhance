import test from 'node:test'
import assert from 'node:assert/strict'
import {
  advanceReplies,
  freshHistory,
  freshProgress,
  historyStep,
  recheckReplies,
  reconcileFiles,
} from '../src/scan.ts'
import { initialForm } from '../src/form.ts'

const post = { id: 'post-1', chatId: '-10', messageId: '1' }
const video = (n, key = 'file-' + n) => ({
  id: 'comment-' + n, messageId: String(n), uniqueId: key, chatId: '-20',
  zone: 'comment', kind: 'video', size: 123, fileId: n,
})
const page = (n, thread = '1') => ({
  hasDiscussion: true,
  threadChatId: '-20',
  threadId: thread,
  cursor: 'page-' + n,
  tailMessageId: String(n),
  items: [video(n)],
  done: false,
})

test('history requests stay bound to the original workspace and channel', async () => {
  const h = freshHistory('@sample')
  const api = async (action) =>
    action === 'resolve' ? { id: '-10' } : { channel: { id: '-20' }, items: [post], done: true }
  await assert.rejects(historyStep(h, api), /频道身份/)
  assert.deepEqual(h, freshHistory('@sample'))
})

test('overlapping history pages preserve the previously chosen album', async () => {
  const h = freshHistory('@sample')
  h.channel = { id: post.chatId }
  h.posts = [post]
  h.selected = [post.id]
  const next = { ...post, id: 'next' }
  await historyStep(h, async () => ({
    channel: h.channel, items: [{ ...post, main: [video(4)] }, next], done: true, cursor: null,
  }))
  assert.deepEqual(h.posts, [post, next])
  assert.deepEqual(h.selected, [post.id])
})

test('restoring a draft does not mutate its saved form and media filters', () => {
  const form = initialForm({ page: 'editor', once: true }, 'D:/sample', 'skip')
  const edited = initialForm({ scan: { snapshot: { form } } }, '', 'keep')
  edited.comments.push('photo')
  edited.source = '@changed'
  assert.equal(form.source, '')
  assert.deepEqual(form.comments, ['video'])
})

test('an inserted head page cannot push a previously selected file out of resumed read range', async () => {
  const original = await advanceReplies(async () => page(5), post, freshProgress(['video']), ['video'])
  const cursors = []
  const fresh = await recheckReplies(async (_, v) => {
    cursors.push(v.cursor)
    return page(v.cursor ? 5 : 6)
  }, post, original, ['video'], () => false)
  assert.deepEqual(cursors, [null, 'page-6'])
  assert.equal(fresh.cursor, 'page-5')
  const diff = reconcileFiles(original.comments, fresh.comments, new Set(['comment-5']))
  assert.deepEqual(diff, { kept: [video(5)], added: 1, removed: 0 })
  assert.equal(original.comments.length, 1)
})

test('fresh file handles replace old handles, changed files and explicit deselections stay unchecked', () => {
  const before = [video(1), video(2), video(3)]
  const after = [{ ...video(1), fileId: 71 }, video(2, 'edited'), video(3), video(4)]
  const changes = reconcileFiles(before, after, new Set(['comment-1', 'comment-2']))
  assert.deepEqual(changes, { kept: [after[0]], added: 2, removed: 1 })
  assert.equal(reconcileFiles(before, after, new Set()).kept.length, 0)
})

test('unreadable or different discussions never replace an existing checkpoint', async () => {
  const previous = await advanceReplies(async () => page(5), post, freshProgress(['video']), ['video'])
  await assert.rejects(
    recheckReplies(async () => page(4, 'other'), post, previous, ['video'], () => false),
    /讨论串已改变/,
  )
  await assert.rejects(advanceReplies(async () => page(5), post, previous, ['video']), /读取位置/)
  await assert.rejects(advanceReplies(async () => page(7), post, previous, ['video']), /读取范围/)
  assert.equal(previous.cursor, 'page-5')
  assert.equal(previous.pages, 1)
})

test('main-only selection and interrupted checks never trigger another comment request', async () => {
  const reject = async () => assert.fail('unexpected comment lookup')
  const empty = freshProgress([])
  assert.equal(await advanceReplies(reject, post, empty, []), empty)
  const previous = await advanceReplies(async () => page(5), post, freshProgress(['video']), ['video'])
  await assert.rejects(recheckReplies(reject, post, previous, ['video'], () => true), /停止/)
})
