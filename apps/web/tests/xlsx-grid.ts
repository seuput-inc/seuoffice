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
