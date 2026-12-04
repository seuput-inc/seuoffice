import { describe, expect, it } from 'vitest'

import { ribbonCue } from '../src/renderer/ribbon-scroll-cues'

const body = (scrollLeft: number, scrollWidth: number, clientWidth = 900) => ({
  scrollLeft,
  scrollWidth,
  clientWidth,
  clientHeight: 92,
  offsetTop: 38,
})

describe('ribbonCue', () => {
  it('shows nothing on a ribbon that fits', () => {
    expect(ribbonCue(body(0, 900))).toBeNull()
  })

  it('points right at the start, both ways in the middle and left at the end', () => {
    expect(ribbonCue(body(0, 1500))).toEqual({ top: 38, height: 92, left: false, right: true })
    expect(ribbonCue(body(300, 1500))).toMatchObject({ left: true, right: true })
    expect(ribbonCue(body(600, 1500))).toMatchObject({ left: true, right: false })
  })

  it('takes a sub-pixel remainder of a zoomed page for an edge', () => {
    expect(ribbonCue(body(0, 900.6))).toBeNull()
    expect(ribbonCue(body(599.5, 1500))).toMatchObject({ left: true, right: false })
  })
})
