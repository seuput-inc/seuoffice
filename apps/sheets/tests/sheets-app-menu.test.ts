import type { MenuItemConstructorOptions } from 'electron'
import { getUiLang, setUiLang } from '@seuoffice/i18n'
import { afterEach, expect, it, vi } from 'vitest'
import { installSheetsMenu } from '../src/main/sheets-main'

const { hide, build } = vi.hoisted(() => ({
  hide: vi.fn(),
  build: vi.fn((template: MenuItemConstructorOptions[]) => template),
}))

vi.mock('electron', () => ({
  app: { name: 'Test Office', hide, on: vi.fn(), isPackaged: true },
  Menu: { buildFromTemplate: build, setApplicationMenu: vi.fn() },
}))

const initialLang = getUiLang()
afterEach(() => {
  vi.unstubAllGlobals()
  vi.clearAllMocks()
  setUiLang(initialLang)
})

it.each(['ko', 'en'] as const)(
  'leaves Cmd+H to Replace and still hides the app by click (%s)',
  (lang) => {
    vi.stubGlobal('process', Object.create(process, { platform: { value: 'darwin' } }))
    setUiLang(lang)
    installSheetsMenu()
    const items = build.mock.calls[0]![0]
    const app = items.find((item) => item.label === 'Test Office')!
    const entries = app.submenu as MenuItemConstructorOptions[]
    // Electron assigns Cmd+H to the native hide role even without an explicit accelerator.
    expect(entries.some((entry) => entry.role === 'hide')).toBe(false)
    const hideApp = entries.find((entry) => entry.label?.includes('Test Office'))!
    expect(hideApp.accelerator).toBeUndefined()
    expect(hide).not.toHaveBeenCalled()
    Reflect.apply(hideApp.click!, null, [])
    expect(hide).toHaveBeenCalledOnce()
  },
)
