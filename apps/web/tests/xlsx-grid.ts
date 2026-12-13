import { expect, type FrameLocator } from '@playwright/test'

/** Enter a reference as a person would. Single-cell jumps replace the
 * lowercase input with the selected address when the grid takes the jump. */
export async function select(frame: FrameLocator, address: string) {
  const box = frame.locator('input.univer-appearance-none').first()
  await expect(box).not.toHaveValue('')
  await box.fill(address.toLowerCase())
  await box.press('Enter')
  if (!address.includes(':')) await expect(box).toHaveValue(address)
  await box.blur()
  await expect(frame.locator('[id="__editor___INTERNAL_EDITOR__DOCS_NORMAL"]')).toBeFocused()
}

export async function grid(frame: FrameLocator) {
  const canvases = await frame.locator('#univer-container canvas').all()
  const boxes = await Promise.all(canvases.map((canvas) => canvas.boundingBox()))
  const box = boxes.find(
    (candidate) => candidate && candidate.width > 500 && candidate.height > 300,
  )
  if (!box) throw new Error('no sheet canvas')
  return box
}
