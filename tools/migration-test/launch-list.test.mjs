import assert from 'node:assert/strict'
import { test } from 'node:test'
import { runInNewContext } from 'node:vm'

import { ANSWER_LAUNCH_LIST, answerLaunchList } from './launch-list.mjs'

// A shell page as the old Electron app renders it: the crash-recovery launch
// list (RecoveryList.tsx of 0.12.15 and 0.12.61) is a role="dialog" whose
// aria-label is the list title, and "Decide later" is its close button.
function shellDocument({ list = false, lang = 'en', busy = false, onDismiss = () => {} } = {}) {
  const title =
    lang === 'ko' ? '저장하지 않은 내용이 남아 있는 문서' : 'Documents with unsaved content'
  const later = lang === 'ko' ? '나중에 정하기' : 'Decide later'
  const state = { open: list }
  const button = {
    disabled: busy,
    getAttribute: (name) => (name === 'aria-label' ? later : null),
    click() {
      if (this.disabled) return
      state.open = false
      onDismiss()
    },
  }
  const restoreAll = { disabled: false, getAttribute: () => null, click() {} }
  const dialog = {
    getAttribute: (name) => (name === 'aria-label' ? title : null),
    querySelectorAll: (sel) => (sel === 'button' ? [restoreAll, button] : []),
  }
  const onboarding = { getAttribute: () => 'Welcome', querySelectorAll: () => [] }
  return {
    state,
    document: {
      querySelectorAll: (sel) =>
        sel === '[role="dialog"]' ? (state.open ? [onboarding, dialog] : [onboarding]) : [],
    },
  }
}

/** A fake app: its pages over time, and what the answer expression sees in each */
function fakeApp(steps) {
  let tick = 0
  const clock = { t: 0 }
  return {
    clock,
    pages: async () => {
      const step = steps[Math.min(tick, steps.length - 1)]
      tick += 1
      if (step instanceof Error) throw step
      return step.pages
    },
    evaluateIn: async (target, expression) =>
      runInNewContext(expression, { document: target.doc.document }),
    sleep: async (ms) => {
      clock.t += ms
    },
    now: () => clock.t,
  }
}

const SHELL =
  'file:///Applications/SeuOffice.app/Contents/Resources/app.asar/out/renderer/index.html'
const UPDATE =
  'file:///Applications/SeuOffice.app/Contents/Resources/app.asar/out/renderer/update.html'
const DOCS = 'file:///Applications/SeuOffice.app/Contents/Resources/app.asar/out/docs/index.html'

test('the launch list the seeded recovery copy raises is answered with Decide later, then the launch file may open', async () => {
  let dismissed = 0
  const shell = shellDocument({ list: true, onDismiss: () => (dismissed += 1) })
  const docs = shellDocument()
  const app = fakeApp([
    {
      pages: [
        { url: UPDATE, doc: shellDocument() },
        { url: SHELL, doc: shell },
      ],
    },
    {
      pages: [
        { url: UPDATE, doc: shellDocument() },
        { url: SHELL, doc: shell },
      ],
    },
    {
      pages: [
        { url: SHELL, doc: shell },
        { url: DOCS, doc: docs },
      ],
    },
  ])
  const outcome = await answerLaunchList({ ...app, timeoutMs: 60_000 })
  assert.deepEqual(outcome, { list: 'answered' })
  assert.equal(dismissed, 1)
  assert.equal(shell.state.open, false)
})

test('the Korean launch list is answered the same way', async () => {
  const shell = shellDocument({ list: true, lang: 'ko' })
  const app = fakeApp([{ pages: [{ url: SHELL, doc: shell }] }])
  assert.deepEqual(await answerLaunchList({ ...app, timeoutMs: 60_000 }), { list: 'answered' })
  assert.equal(shell.state.open, false)
})

test('no launch list: the document page alone ends the wait without pressing anything', async () => {
  const app = fakeApp([
    new Error('connect ECONNREFUSED 127.0.0.1:9229'),
    { pages: [{ url: SHELL, doc: shellDocument() }] },
    {
      pages: [
        { url: SHELL, doc: shellDocument() },
        { url: DOCS, doc: shellDocument() },
      ],
    },
  ])
  assert.deepEqual(await answerLaunchList({ ...app, timeoutMs: 60_000 }), { list: 'none' })
})

test('a list that stays open (its buttons wait) is a failure at the deadline, never a pass', async () => {
  const shell = shellDocument({ list: true, busy: true })
  const app = fakeApp([
    {
      pages: [
        { url: SHELL, doc: shell },
        { url: DOCS, doc: shellDocument() },
      ],
    },
  ])
  await assert.rejects(answerLaunchList({ ...app, timeoutMs: 10_000 }), /launch list .*still open/)
})

test('neither a list nor the document page within the deadline is a failure', async () => {
  const app = fakeApp([{ pages: [{ url: SHELL, doc: shellDocument() }] }])
  await assert.rejects(answerLaunchList({ ...app, timeoutMs: 10_000 }), /neither/)
})

test('the answer expression presses only the close button of the recovery list', () => {
  let dismissed = 0
  const page = shellDocument({ list: true, onDismiss: () => (dismissed += 1) })
  assert.equal(runInNewContext(ANSWER_LAUNCH_LIST, { document: page.document }), 'pressed')
  assert.equal(dismissed, 1)
  assert.equal(runInNewContext(ANSWER_LAUNCH_LIST, { document: page.document }), 'none')
})
