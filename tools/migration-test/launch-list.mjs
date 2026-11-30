// The crash-recovery launch list of the old Electron app (spec 5 of its
// recovery design, RecoveryList.tsx in 0.12.15 and 0.12.61). G6 seeds an
// undecided untitled recovery copy into the profile the old app uses; its next
// launch then judges the previous exit abnormal ("unresolvedCopies"), shows
// "Documents with unsaved content" and holds the launch file until the list is
// answered. A person closes it with "Decide later": nothing is deleted, the
// copy stays (state "later", which g6-profile.mjs verify accepts) and the
// launch file opens. This answers the list the same way, over the DevTools
// protocol, and fails when the list stays open.

const TITLES = ['Documents with unsaved content', '저장하지 않은 내용이 남아 있는 문서']
const DECIDE_LATER = ['Decide later', '나중에 정하기']

/**
 * Evaluated in a page: "none" without the list, "pressed" after pressing its
 * "Decide later" close button, "waiting" while that button is missing or
 * disabled (a result is being applied).
 */
export const ANSWER_LAUNCH_LIST = `(() => {
  const titles = ${JSON.stringify(TITLES)}
  const later = ${JSON.stringify(DECIDE_LATER)}
  const list = [...document.querySelectorAll('[role="dialog"]')].find((d) =>
    titles.includes(d.getAttribute('aria-label')),
  )
  if (!list) return 'none'
  const close = [...list.querySelectorAll('button')].find((b) =>
    later.includes(b.getAttribute('aria-label')),
  )
  if (!close || close.disabled) return 'waiting'
  close.click()
  return 'pressed'
})()`

/**
 * Waits until the launch list is answered and gone, or until the document page
 * shows without a list. Resolves { list: "answered" | "none" }; rejects at the
 * deadline while the list is still open, or when neither came.
 *
 * pages() lists the DevTools targets ({ url }), evaluateIn(target, expression)
 * evaluates in one; a page that cannot be read (the app still starting) counts
 * as not showing the list this round.
 */
export async function answerLaunchList({
  pages,
  evaluateIn,
  sleep,
  now = Date.now,
  timeoutMs,
  docsPage = 'docs/index.html',
}) {
  const deadline = now() + timeoutMs
  let pressed = false
  let open = false
  while (now() < deadline) {
    let targets
    try {
      targets = await pages()
    } catch {
      targets = null
    }
    if (targets) {
      open = false
      for (const target of targets) {
        let state
        try {
          state = await evaluateIn(target, ANSWER_LAUNCH_LIST)
        } catch {
          continue
        }
        if (state === 'pressed') pressed = true
        if (state === 'pressed' || state === 'waiting') open = true
      }
      if (!open && pressed) return { list: 'answered' }
      if (!open && targets.some((target) => target.url.includes(docsPage))) {
        return { list: 'none' }
      }
    }
    await sleep(500)
  }
  if (open) {
    throw new Error(
      `the launch list "${TITLES[0]}" is still open after ${timeoutMs / 1000} s (Decide later ${pressed ? 'pressed' : 'never available'})`,
    )
  }
  throw new Error(`neither the launch list nor ${docsPage} appeared within ${timeoutMs / 1000} s`)
}
