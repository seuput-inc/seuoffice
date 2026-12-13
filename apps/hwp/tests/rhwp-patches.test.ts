import { existsSync, readFileSync, readdirSync } from 'node:fs'
import { createRequire } from 'node:module'
import { dirname, join } from 'node:path'
import ts from 'typescript'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { RENDERER_SCHEME } from '../../../packages/electron-utils/src/renderer-scheme'
import {
  AGENT_PLUGIN_MODULE,
  APP_SCHEME,
  HANCOM_KEYS_MODULE,
  PASSWORD_FLAG,
  PC_FONTS_MODULE,
  STUDIO_PATCHES,
  WEBKIT_MODELESS_IME_MODULE,
  applyPatch,
  hancomHooks,
  missingHancomCommands,
  missingPluginHooks,
  patchTargets,
  pluginHooks,
} from '../scripts/rhwp-patches.mjs'
import {
  AGENT_PLUGIN_ID,
  EASY_WORDS_COMMAND,
  REDO_GATE,
  RUN_LOCK_GATE,
} from '../studio-plugin/agent-plugin.mjs'
import { DIALOGS_MODULE, studioDialogs } from '../studio-plugin/dialogs.mjs'

const require = createRequire(import.meta.url)

describe('rhwp scheme patches', () => {
  it('admit the scheme the packaged renderers are served from', () => {
    expect(APP_SCHEME).toBe(RENDERER_SCHEME)
  })

  it('apply to the installed @rhwp/editor transport', () => {
    const transport = join(dirname(require.resolve('@rhwp/editor')), 'transport.js')
    const patched = applyPatch('sdk-scheme', readFileSync(transport, 'utf8'))
    expect(patched).toContain(`targetUrl.protocol !== '${APP_SCHEME}:'`)
    // the shell's per-module schemes (`genoffice-app-hwp`) and their opaque "null" origin
    expect(patched).toContain(`targetUrl.protocol.startsWith('${APP_SCHEME}-')`)
    expect(patched).toContain("targetUrl.origin !== 'null'")
    // http and https stay accepted: the dev server origin depends on them
    expect(patched).toContain("targetUrl.protocol !== 'http:' && targetUrl.protocol !== 'https:'")
  })

  it('patch the studio origin check', () => {
    const source = "    return protocol === 'http:' || protocol === 'https:';\n"
    expect(applyPatch('studio-scheme', source)).toBe(
      `    return protocol === 'http:' || protocol === 'https:' || protocol === '${APP_SCHEME}:' || protocol.startsWith('${APP_SCHEME}-');\n`,
    )
  })
})

describe('rhwp password-flag patch', () => {
  it('adds the protection flag to the command context, next to the dirty flag', () => {
    const source = [
      '  return {',
      '    hasDocument: hasDoc,',
      '    isDirty: documentState.isDirty(),',
      '  };',
      '',
    ].join('\n')
    expect(applyPatch('studio-password-flag', source)).toBe(
      [
        '  return {',
        '    hasDocument: hasDoc,',
        '    isDirty: documentState.isDirty(),',
        `    ${PASSWORD_FLAG}: wasm.requiresPasswordForSave,`,
        '  };',
        '',
      ].join('\n'),
    )
  })
})

describe('rhwp plugin-allow patch', () => {
  it('lets the studio load the app plugin, and nothing else new', () => {
    const source = [
      'async function resolvePlugin(id: string): Promise<StudioPlugin | null> {',
      "  if (id === 'hwpctrl') return hwpctrlPlugin;",
      "  if (import.meta.env.DEV && id === 'dev-probe') {",
      '    return devProbePlugin;',
      '  }',
      '  return null;',
      '}',
      '',
    ].join('\n')
    const patched = applyPatch('studio-plugin-allow', source)
    expect(patched).toContain(`if (id === '${AGENT_PLUGIN_ID}') {`)
    expect(patched).toContain(`import('${AGENT_PLUGIN_MODULE}')`)
    // the studio's own entries stay, in their order
    expect(patched.indexOf("id === 'hwpctrl'")).toBeLessThan(patched.indexOf(AGENT_PLUGIN_ID))
    expect(patched).toContain("  if (import.meta.env.DEV && id === 'dev-probe') {")
    expect(patched.split('if (').length).toBe(source.split('if (').length + 1)
  })
})

describe('a patch whose text is gone', () => {
  it('fails loudly instead of building an unpatched editor', () => {
    expect(() => applyPatch('sdk-scheme', 'export class EditorTransport {}')).toThrow(/rhwp patch/)
    expect(() => applyPatch('studio-scheme', 'export const x = 1')).toThrow(/rhwp patch/)
    expect(() => applyPatch('studio-password-flag', 'return { hasDocument }')).toThrow(/rhwp patch/)
    expect(() => applyPatch('studio-plugin-allow', 'return null')).toThrow(/rhwp patch/)
  })

  it('refuses to guess between two matches', () => {
    const twice = "return protocol === 'http:' || protocol === 'https:';\n".repeat(2)
    expect(() => applyPatch('studio-scheme', twice)).toThrow(/exactly one/)
  })
})

describe('what the plugin reaches into the studio for', () => {
  const complete = (file: string) => {
    const needles = [...pluginHooks, ...hancomHooks]
      .filter((hook) => hook.file === file)
      .flatMap((hook) => hook.needles)
    return needles.length > 0 ? needles.join('\n') : null
  }

  it('is all there in a source that has every name', () => {
    expect(missingPluginHooks(complete)).toEqual([])
  })

  it('names the file and the name when one is gone', () => {
    const renamed = (file: string) =>
      (complete(file) ?? '').replace('getSelectionOrdered()', 'selectionInOrder()')
    expect(missingPluginHooks(renamed)).toEqual(['src/engine/cursor.ts: getSelectionOrdered()'])
  })

  it('counts every name of a file that is gone', () => {
    const gone = (file: string) => (file === 'src/automation/types.ts' ? null : complete(file))
    expect(missingPluginHooks(gone)).toEqual([
      'src/automation/types.ts: registerCommand(def: ExtCommandDef): void',
    ])
  })
})

describe('rhwp format-copy safety patch', () => {
  const source = [
    'const FORMAT_COPY_CELL_KEYS: Array<keyof CellProperties> = [',
    "  'cellProtect',",
    "  'fieldName',",
    "  'editableInForm',",
    "  'borderFillId',",
    '];',
  ].join('\n')

  it('drops the form field name and editability from a copied cell look', () => {
    const patched = applyPatch('studio-format-copy-safety', source)
    expect(patched).not.toContain("'fieldName'")
    expect(patched).not.toContain("'editableInForm'")
    expect(patched).toContain("'cellProtect'")
    expect(patched).toContain("'borderFillId'")
  })
})

describe('rhwp nested-table patches', () => {
  // the studio's text around each patch, as the pinned release has it
  const bridge = [
    '  deleteTableControl(sec: number, parentPara: number, controlIdx: number): { ok: boolean } {',
    "    if (!this.doc) throw new Error('문서가 로드되지 않았습니다');",
    '    return JSON.parse(this.doc.deleteTableControl(sec, parentPara, controlIdx));',
    '  }',
    '',
    '  getCellProperties(sec: number) {}',
    '',
  ].join('\n')

  it('give the bridge one call for a table in the body or in a cell', () => {
    const patched = applyPatch('studio-table-delete-at', bridge)
    expect(patched).toContain('deleteTableAt(ref: {')
    // a path of two or more is a table in a cell: the cell is all but the last step
    expect(patched).toContain(
      'if (path.length < 2) return this.deleteTableControl(ref.sec, ref.ppi, ref.ci);',
    )
    expect(patched).toContain(
      'JSON.stringify(path.slice(0, -1)), path[path.length - 1].controlIndex',
    )
    expect(patched).toContain('this.doc.deleteCellTableControlByPath(')
    // the studio's own call stays as it was
    expect(patched.startsWith(bridge.split('\n\n')[0])).toBe(true)
    expect(patched).toContain('  getCellProperties(sec: number) {}')
  })

  it('let Delete take a selected table in a cell instead of dropping the selection', () => {
    const source = [
      '    if (this.cursor.isInTableObjectSelection()) {',
      '      const ref = this.cursor.getSelectedTableRef();',
      '      if (!ref) return;',
      '      if (ref.cellPath && ref.cellPath.length > 1) {',
      '        this.cursor.moveOutOfSelectedTable();',
      "        this.eventBus.emit('table-object-selection-changed', false);",
      '        this.updateCaret();',
      '        return;',
      '      }',
      '      this.cursor.moveOutOfSelectedTable();',
      "      this.eventBus.emit('table-object-selection-changed', false);",
      "      this.executeOperation({ kind: 'snapshot', operationType: 'deleteTable', operation: (wasm: WasmBridge) => {",
      '        wasm.deleteTableControl(ref.sec, ref.ppi, ref.ci);',
      '        return this.cursor.getPosition();',
      '      }});',
      '',
    ].join('\n')
    const patched = applyPatch('studio-nested-table-delete', source)
    expect(patched).not.toContain('ref.cellPath.length > 1')
    expect(patched).not.toContain('deleteTableControl')
    expect(patched).toContain(
      '        wasm.deleteTableAt(ref);\n        return this.cursor.getPosition();',
    )
    expect(patched.split('moveOutOfSelectedTable()').length).toBe(2)
  })

  it('let Cut take a selected table in a cell, after copying it', () => {
    // the studio's text around the patch, as the pinned commit has it: the copy already
    // takes a table in a cell (tableObjectClipboardTarget), the guard and the delete did not
    const source = [
      '    if (!ref) return;',
      '    // 중첩 표 잘라내기는 지원하지 않는다. keydown 경로도 같은 선택 상태를 유지한다.',
      '    if (table?.cellPath && table.cellPath.length > 1) return;',
      '    const handle = this.wasm.borrowDocumentHandle();',
      '      if (!await this.copySelectedObject(isCurrent) || !isCurrent()) return;',
      '      } else {',
      '        this.cursor.moveOutOfSelectedTable();',
      "        this.executeOperation({ kind: 'snapshot', operationType: 'cutTable', operation: (wasm: WasmBridge) => {",
      '          wasm.deleteTableControl(ref.sec, ref.ppi, ref.ci);',
      '          return this.cursor.getPosition();',
      '        }});',
      '',
    ].join('\n')
    const patched = applyPatch('studio-nested-table-cut', source)
    expect(patched).not.toContain('cellPath.length > 1')
    expect(patched).not.toContain('deleteTableControl')
    expect(patched.indexOf('this.copySelectedObject(isCurrent)')).toBeLessThan(
      patched.indexOf('wasm.deleteTableAt(table!);'),
    )
  })

  it('make Delete Table take the table the caret is in, not the outer one', () => {
    const source = [
      '    execute(services) {',
      '      const ih = services.getInputHandler();',
      '      if (!ih) return;',
      '      const ref = ih.getSelectedTableRef();',
      '      if (ref) {',
      '        safeTableOp(() => ih.executeOperation({',
      "          kind: 'snapshot',",
      "          operationType: 'deleteTable',",
      '          operation: (wasm) => {',
      '            wasm.deleteTableControl(ref.sec, ref.ppi, ref.ci);',
      '',
    ].join('\n')
    const patched = applyPatch('studio-nested-table-command', source)
    // a selected table in a cell goes the way Delete takes it
    const nested = patched.indexOf('if ((ref?.cellPath?.length ?? 0) > 1) {')
    expect(nested).toBeGreaterThan(-1)
    expect(patched.indexOf('ih.performDelete();')).toBeGreaterThan(nested)
    // from the caret, a path of two or more means the inner table, and the caret stays in its cell
    expect(patched).toContain('(at.cellPath?.length ?? 0) > 1')
    expect(patched).toContain('cellPath: at.cellPath')
    expect(patched).toContain('cellPath: outer,')
    // a table in the body is still deleted as before
    expect(patched).toContain('      if (ref) {\n        safeTableOp(() => ih.executeOperation({')
    expect(patched).toContain('wasm.deleteTableControl(ref.sec, ref.ppi, ref.ci);')
  })

  it('match a checkout with CRLF line ends, and keep them', () => {
    const patched = applyPatch('studio-table-delete-at', bridge.replaceAll('\n', '\r\n'))
    expect(patched).toContain('deleteTableAt(ref: {')
    expect(patched.replaceAll('\r\n', '')).not.toContain('\n')
  })

  it('are all in the studio build', () => {
    for (const name of [
      'studio-table-delete-at',
      'studio-nested-table-delete',
      'studio-nested-table-cut',
      'studio-nested-table-command',
    ] as const) {
      expect(STUDIO_PATCHES).toContain(name)
    }
  })
})

describe('rhwp memo menu patches', () => {
  // the studio's text around the command, as the pinned release has it
  const insert = [
    "  stub('insert:para-band', t('command.insert.paraBand.label')),",
    "  stub('insert:comment', t('command.insert.comment.label'), 'icon-comment'),",
    '  {',
    "    id: 'insert:footnote',",
  ].join('\n')

  it('turn the comment stub into a command that asks the app for a memo', () => {
    const patched = applyPatch('studio-memo-command', insert)
    expect(patched).not.toContain("stub('insert:comment'")
    expect(patched).toContain("    id: 'insert:comment',")
    expect(patched).toContain("    icon: 'icon-comment',")
    expect(patched).toContain('canExecute: (ctx) => ctx.hasDocument && !ctx.isFormMode')
    expect(patched).toContain("globalThis.dispatchEvent(new CustomEvent('ieum:memo-insert'))")
    // no shortcut: the menu shows none for the memo
    const command = patched.slice(
      patched.indexOf("    id: 'insert:comment',"),
      patched.indexOf("    id: 'insert:footnote',"),
    )
    expect(command).not.toContain('shortcutLabel')
  })

  it('name the menu 메모 in Korean and Memo in English', () => {
    const ko = '  "command.insert.comment.label": "주석",'
    expect(applyPatch('studio-memo-label-ko', ko)).toBe('  "command.insert.comment.label": "메모",')
    const en = '  "command.insert.comment.label": "Comments",'
    expect(applyPatch('studio-memo-label-en', en)).toBe('  "command.insert.comment.label": "Memo",')
  })

  it('fail when the stub or a label is gone', () => {
    expect(() => applyPatch('studio-memo-command', 'export const insertCommands = []')).toThrow(
      /rhwp patch/,
    )
    expect(() => applyPatch('studio-memo-label-ko', 'const catalog = {}')).toThrow(/rhwp patch/)
    expect(() => applyPatch('studio-memo-label-en', 'const catalog = {}')).toThrow(/rhwp patch/)
  })

  it('refuse to guess between two matches', () => {
    const twice = [
      "  stub('insert:comment', t('command.insert.comment.label'), 'icon-comment'),",
      "  stub('insert:comment', t('command.insert.comment.label'), 'icon-comment'),",
    ].join('\n')
    expect(() => applyPatch('studio-memo-command', twice)).toThrow(/exactly one/)
    expect(() =>
      applyPatch('studio-memo-label-ko', '  "command.insert.comment.label": "주석",\n'.repeat(2)),
    ).toThrow(/exactly one/)
    expect(() =>
      applyPatch(
        'studio-memo-label-en',
        '  "command.insert.comment.label": "Comments",\n'.repeat(2),
      ),
    ).toThrow(/exactly one/)
  })

  // the ends of the two right-click lists, as the pinned release has them
  const menus = [
    '  private getTableContextMenuItems(): ContextMenuItem[] {',
    '    return [',
    "      { type: 'command', commandId: 'table:formula', label: '계산식(F)...' },",
    "      { type: 'separator' },",
    "      { type: 'command', commandId: 'table:split', label: '표 나누기' },",
    '    ];',
    '  }',
    '  private getDefaultContextMenuItems(): ContextMenuItem[] {',
    '    return [',
    "      { type: 'command', commandId: 'format:para-num-shape', label: '문단 번호 모양(N)...' },",
    '    ];',
    '  }',
  ].join('\n')

  it('put the memo command in the body and table cell right-click menus', () => {
    const patched = applyPatch('studio-memo-context-menu', menus)
    const table = patched.slice(0, patched.indexOf('getDefaultContextMenuItems'))
    const body = patched.slice(patched.indexOf('getDefaultContextMenuItems'))
    for (const menu of [table, body]) {
      expect(menu.match(/commandId: 'insert:comment'/g)).toHaveLength(1)
    }
    // no label of its own: the menu shows the command's localized 메모 / Memo
    expect(patched).toContain("      { type: 'command', commandId: 'insert:comment' },")
    expect(body).toMatch(/'insert:comment' \},\n {4}\];/)
  })

  it('keep CRLF sources working and fail when a list changed', () => {
    const crlf = applyPatch('studio-memo-context-menu', menus.replaceAll('\n', '\r\n'))
    expect(crlf.match(/'insert:comment'/g)).toHaveLength(2)
    expect(crlf).not.toMatch(/[^\r]\n/)
    expect(() =>
      applyPatch('studio-memo-context-menu', menus.replace("'table:formula'", "'table:sum'")),
    ).toThrow(/rhwp patch/)
  })

  it('are all in the studio build', () => {
    for (const name of [
      'studio-memo-command',
      'studio-memo-context-menu',
      'studio-memo-label-ko',
      'studio-memo-label-en',
    ] as const) {
      expect(STUDIO_PATCHES).toContain(name)
    }
  })
})

describe('rhwp easy-words menu patch', () => {
  // the ends of the two right-click lists and what follows them, as the pinned release has them
  const menus = [
    '  private getTableContextMenuItems(): ContextMenuItem[] {',
    '    return [',
    "      { type: 'command', commandId: 'table:formula', label: '계산식(F)...' },",
    "      { type: 'separator' },",
    "      { type: 'command', commandId: 'table:split', label: '표 나누기' },",
    "      { type: 'command', commandId: 'table:delete' },",
    '    ];',
    '  }',
    '',
    '  /** 일반 컨텍스트 메뉴 항목 */',
    '  private getDefaultContextMenuItems(): ContextMenuItem[] {',
    '    return [',
    "      { type: 'command', commandId: 'format:para-num-shape', label: '문단 번호 모양(N)...' },",
    '    ];',
    '  }',
    '',
    '  /** 특수 키 처리 (Backspace, Enter, 화살표, Ctrl+Z/Y) */',
    '  private onKeyDown(e: KeyboardEvent): void {',
  ].join('\n')
  const item = `      { type: 'command', commandId: '${EASY_WORDS_COMMAND}' },`
  const split = (patched: string) => {
    const at = patched.indexOf('getDefaultContextMenuItems')
    return { table: patched.slice(0, at), body: patched.slice(at) }
  }

  it("put the plugin's command in the body and table cell menus, once each, by its own name", () => {
    const patched = applyPatch('studio-easy-words-context-menu', menus)
    const { table, body } = split(patched)
    for (const menu of [table, body]) expect(menu.split(item)).toHaveLength(2)
    // no label of its own: the menu shows the label the app gives the command
    expect(patched).not.toMatch(/ieum-easy-words', label/)
    expect(body).toContain(`${item}\n    ];`)
    expect(table).toContain(
      `${item}\n      { type: 'separator' },\n      { type: 'command', commandId: 'table:split'`,
    )
  })

  it('stand right after 메모 once the memo patch is in, as the build applies them', () => {
    expect(STUDIO_PATCHES.indexOf('studio-easy-words-context-menu')).toBe(
      STUDIO_PATCHES.indexOf('studio-memo-context-menu') + 1,
    )
    const patched = applyPatch(
      'studio-easy-words-context-menu',
      applyPatch('studio-memo-context-menu', menus),
    )
    const memo = "      { type: 'command', commandId: 'insert:comment' },"
    const { table, body } = split(patched)
    expect(body).toContain(`${memo}\n${item}\n    ];`)
    expect(table).toContain(`${memo}\n${item}\n      { type: 'separator' },`)
  })

  it('keep CRLF sources working and fail when a list changed', () => {
    const crlf = applyPatch('studio-easy-words-context-menu', menus.replaceAll('\n', '\r\n'))
    expect(crlf.split(EASY_WORDS_COMMAND)).toHaveLength(3)
    expect(crlf).not.toMatch(/[^\r]\n/)
    expect(() =>
      applyPatch('studio-easy-words-context-menu', menus.replace('표 나누기', '표 쪼개기')),
    ).toThrow(/rhwp patch/)
    expect(() =>
      applyPatch(
        'studio-easy-words-context-menu',
        menus.replace('/** 특수 키 처리', '/** 키 처리'),
      ),
    ).toThrow(/rhwp patch/)
  })
})

describe('rhwp AI run lock patch', () => {
  // the studio's own gate for edits, with only the lines the patch reads
  const gate = [
    'type OperationDescriptor = { kind: string };',
    'class Handler {',
    "  editMode: 'normal' | 'form' = 'normal';",
    '  private isOperationAllowedInEditMode(desc: OperationDescriptor): boolean {',
    "    if (this.editMode !== 'form') return true;",
    '    return false;',
    '  }',
    '  allowed(desc: OperationDescriptor): boolean {',
    '    return this.isOperationAllowedInEditMode(desc);',
    '  }',
    '  count = 0;',
    '  private withCommandErrorBoundary(_operation: string, run: () => void): void { run(); }',
    '  private handleRedo(): void {',
    "    this.withCommandErrorBoundary('redo', () => {",
    '      this.count += 1;',
    '    });',
    '  }',
    '  redo(): void { this.handleRedo(); }',
    '  redone(): number { return this.count; }',
    '}',
    '',
  ].join('\n')
  const handler = (): {
    allowed(desc: { kind: string }): boolean
    redo(): void
    redone(): number
  } => {
    const js = ts.transpileModule(
      `${applyPatch('studio-ai-run-lock', gate)}\nreturn new Handler()`,
      {
        compilerOptions: { target: ts.ScriptTarget.ES2020 },
      },
    ).outputText
    return new Function(js)()
  }
  const window = globalThis as unknown as Record<string, unknown>

  it('refuses an edit of the person while the plugin says a run holds the document', () => {
    window[RUN_LOCK_GATE] = () => true
    try {
      const studio = handler()
      expect(studio.allowed({ kind: 'command' })).toBe(false)
      expect(studio.allowed({ kind: 'snapshot' })).toBe(false)
      // an edit already made is only recorded: refusing it would leave one no undo knows
      expect(studio.allowed({ kind: 'record' })).toBe(true)
    } finally {
      delete window[RUN_LOCK_GATE]
    }
  })

  it('lets every edit through when no run holds the document, or no plugin is loaded', () => {
    expect(handler().allowed({ kind: 'command' })).toBe(true)
    window[RUN_LOCK_GATE] = () => false
    try {
      expect(handler().allowed({ kind: 'snapshot' })).toBe(true)
    } finally {
      delete window[RUN_LOCK_GATE]
    }
  })

  it('does no redo while a run waits on the redo stack, and redoes as before otherwise', () => {
    window[REDO_GATE] = () => true
    try {
      const studio = handler()
      studio.redo()
      expect(studio.redone()).toBe(0)
    } finally {
      delete window[REDO_GATE]
    }
    const studio = handler()
    studio.redo()
    expect(studio.redone()).toBe(1)
  })

  it('fails when the studio text is gone, and is in the studio build', () => {
    expect(() => applyPatch('studio-ai-run-lock', 'class Handler {}')).toThrow(/rhwp patch/)
    expect(STUDIO_PATCHES).toContain('studio-ai-run-lock')
  })
})

describe('rhwp read-only pointer patch', () => {
  // the studio's double click and right click handlers, with only the lines the patch reads
  const mouse = [
    "import { emitHeaderFooterModeChanged } from './header-footer-mode';",
    '',
    'function onDblClick(this: any): void {',
    '  if (!this.cursor.isInHeaderFooter()) {',
    '    try {',
    '      this.cursor.enterHeaderFooterMode();',
    '      emitHeaderFooterModeChanged();',
    '      return;',
    '    } catch { /* ignored */ }',
    '  }',
    '  this.selectWord();',
    '}',
    '',
    'function onContextMenu(this: any, e: { preventDefault(): void }): void {',
    '  e.preventDefault();',
    '  if (!this.active || !this.contextMenu) return;',
    '  this.contextMenu.show();',
    '}',
    '',
  ].join('\n')
  const pointerOn = (readOnly: boolean): string[] => {
    const patched = applyPatch('studio-read-only-pointer', mouse)
    const importsGate = /^import \{ STUDIO_READ_ONLY \} from '[^']+';$/m
    expect(patched).toMatch(importsGate)
    const js = ts.transpileModule(
      patched
        .replace(importsGate, `const STUDIO_READ_ONLY = ${readOnly};`)
        .replace(/^import .*$/m, 'const emitHeaderFooterModeChanged = () => {};') +
        '\nreturn { onDblClick, onContextMenu }',
      { compilerOptions: { target: ts.ScriptTarget.ES2020 } },
    ).outputText
    const handlers = new Function(js)() as {
      onDblClick(this: unknown): void
      onContextMenu(this: unknown, e: { preventDefault(): void }): void
    }
    const seen: string[] = []
    const studio = {
      active: true,
      cursor: {
        isInHeaderFooter: () => false,
        enterHeaderFooterMode: () => seen.push('header editing'),
      },
      selectWord: () => seen.push('word selected'),
      contextMenu: { show: () => seen.push('menu') },
    }
    handlers.onDblClick.call(studio)
    handlers.onContextMenu.call(studio, { preventDefault: () => seen.push('browser menu off') })
    return seen
  }

  it('starts no header editing and opens no menu in a read-only studio', () => {
    // the double click still does what it does in the body, and the browser's menu stays out
    expect(pointerOn(true)).toEqual(['word selected', 'browser menu off'])
  })

  it('leaves both to a studio nobody asked to be read-only', () => {
    expect(pointerOn(false)).toEqual(['header editing', 'browser menu off', 'menu'])
  })

  it('keeps CRLF sources working, fails when the text is gone, and is in the studio build', () => {
    expect(applyPatch('studio-read-only-pointer', mouse.replaceAll('\n', '\r\n'))).toContain(
      '  if (!STUDIO_READ_ONLY && !this.cursor.isInHeaderFooter()) {\r\n',
    )
    expect(() =>
      applyPatch('studio-read-only-pointer', mouse.replace('isInHeaderFooter', 'x')),
    ).toThrow(/studio-read-only-pointer/)
    expect(STUDIO_PATCHES).toContain('studio-read-only-pointer')
  })
})

describe('rhwp PC fonts patch', () => {
  // the studio's text around the patch, as the pinned release has it
  const main = [
    "import { loadWebFonts, resolveCanvasKitFontPlan } from '@/core/font-loader';",
    'import {',
    '  clearStoredLocalFonts,',
    '  detectLocalFonts,',
    '  getLocalFontState,',
    '  loadStoredLocalFonts,',
    '  resolveLocalFont,',
    "} from '@/core/local-fonts';",
    '',
    '    setupZoomControls();',
    '    setupEventListeners();',
    '    setupModalFocusRestore();',
    '',
  ].join('\n')
  const patched = applyPatch('studio-pc-fonts', main)

  it('looks at the PC once the studio listens for font changes, with its own detection', () => {
    expect(patched).toContain(
      `import { installFontPresence, refreshPcFonts } from '${PC_FONTS_MODULE}';`,
    )
    // rhwp v0.9.0's main.ts does not import the records; the patch imports them under a
    // name of its own, which a later main.ts that imports them again cannot clash with
    expect(patched).toContain(
      "import { getLocalFontRecords as ieumLocalFontRecords } from '@/core/local-fonts';",
    )
    expect(patched).not.toMatch(/[^.\w]getLocalFontRecords\(/)
    const call = patched.indexOf('void refreshPcFonts({')
    expect(call).toBeGreaterThan(patched.indexOf('setupEventListeners();'))
    expect(call).toBeLessThan(patched.indexOf('setupModalFocusRestore();'))
    expect(patched).toContain('detect: () => detectLocalFonts({ force: true }),')
    expect(patched).toContain("eventBus.emit('local-fonts-changed'")
  })

  it('hands the font marks what the studio knows of the PC before it looks', () => {
    expect(patched).toContain(
      "import { getDetectedOSFonts, loadWebFonts, resolveCanvasKitFontPlan } from '@/core/font-loader';",
    )
    const hand = patched.indexOf('installFontPresence({')
    expect(hand).toBeGreaterThan(patched.indexOf('setupEventListeners();'))
    expect(hand).toBeLessThan(patched.indexOf('void refreshPcFonts({'))
    expect(patched).toContain(
      '      records: () => ieumLocalFontRecords({ includeRegistered: true }),\n',
    )
    expect(patched).toContain('      detected: getDetectedOSFonts,\n')
    expect(patched).toContain('      state: getLocalFontState,\n')
  })

  it('keeps CRLF sources working, fails when the text is gone, and is in the studio build', () => {
    expect(applyPatch('studio-pc-fonts', main.replaceAll('\n', '\r\n'))).toContain(
      'void refreshPcFonts({\r\n',
    )
    expect(() => applyPatch('studio-pc-fonts', main.replace('setupEventListeners', 'x'))).toThrow(
      /studio-pc-fonts/,
    )
    expect(STUDIO_PATCHES).toContain('studio-pc-fonts')
  })
})

describe('rhwp missing font marks patch', () => {
  // the studio's text around the patch, as the pinned release has it
  const toolbar = [
    "import { getLocalFonts } from '@/core/local-fonts';",
    '  ) {',
    "    this.styleName = container.querySelector('#style-name')!;",
    "    this.fontName = container.querySelector('#font-name')!;",
    "    this.fontSize = container.querySelector('#font-size')!;",
    '        button.textContent = entry.label;',
    '        button.title = entry.label;',
    "        button.addEventListener('click', () => this.selectFontMenuEntry(entry.value));",
    '',
  ].join('\n')
  const patched = applyPatch('studio-missing-font-marks', toolbar)

  it('watches the font box as soon as the toolbar has it', () => {
    expect(patched).toContain(`import { markFontOption, watchFontBox } from '${PC_FONTS_MODULE}';`)
    expect(patched).toContain(
      "    this.fontName = container.querySelector('#font-name')!;\n    watchFontBox(this.fontName);\n",
    )
  })

  it('marks each font menu entry after the studio named it', () => {
    expect(patched).toContain(
      '        button.title = entry.label;\n        markFontOption(button, entry.value);\n',
    )
  })

  it('keeps CRLF sources working, fails when the text is gone, and is in the studio build', () => {
    expect(applyPatch('studio-missing-font-marks', toolbar.replaceAll('\n', '\r\n'))).toContain(
      'markFontOption(button, entry.value);\r\n',
    )
    expect(() =>
      applyPatch('studio-missing-font-marks', toolbar.replace('button.title', 'x')),
    ).toThrow(/studio-missing-font-marks/)
    expect(STUDIO_PATCHES).toContain('studio-missing-font-marks')
  })
})

describe('rhwp clipboard objects patch', () => {
  // the studio's text around the patch, as the pinned release has it
  const keyboard = [
    "import { tableObjectClipboardTarget } from './table-object-clipboard-target';",
    'export function onCopy(this: any, e: ClipboardEvent): void {',
    '        } else {',
    '          html = this.wasm.exportSelectionHtml(',
    '            start.sectionIndex,',
    '            start.paragraphIndex, start.charOffset,',
    '            end.paragraphIndex, end.charOffset,',
    '          );',
    '        }',
    '}',
    '  const hasMatchingInternalControlText =',
    '    this.wasm.clipboardHasControl?.() === true &&',
    '    !!internalClipboardText &&',
    '    text === internalClipboardText;',
    '  const items = clipboardData?.items;',
    '  if (items) {',
    '    // 스냅샷으로 삽입 (Undo 지원)',
    '        if (p.parentParaIndex !== undefined) return undefined;',
    '        if (!parsed.ok) return undefined;',
    '      if (isNestedCellPosition(p)) {',
    '        result = wasm.pasteHtmlInCellByPath(',
    '          p.sectionIndex, p.parentParaIndex!, JSON.stringify(p.cellPath), p.charOffset, htmlForCore,',
    '        );',
    '      } else if (p.parentParaIndex !== undefined) {',
    '        result = wasm.pasteHtmlInCell(',
    '          p.sectionIndex, p.parentParaIndex, p.controlIndex!,',
    '          p.cellIndex!, p.cellParaIndex!, p.charOffset, htmlForCore,',
    '        );',
    '      }',
  ].join('\n')

  it('keep the caret in its cell when Hangul’s model is not pasted there', () => {
    const patched = applyPatch('studio-clipboard-objects', keyboard)
    expect(patched).toContain('        if (p.parentParaIndex !== undefined) return null;')
    expect(patched).toContain(
      '        if (!parsed.ok) return hasSelection ? this.cursor.getPosition() : null;',
    )
    expect(patched).not.toContain('return undefined;')
  })

  it('let the app put the pictures of HTML pasted into a cell', () => {
    const patched = applyPatch('studio-clipboard-objects', keyboard)
    expect(patched.match(/result = ieumPasteHtmlInCell\(wasm, p, htmlForCore,/g)).toHaveLength(2)
    expect(patched).not.toMatch(/result = wasm\.pasteHtmlInCell/)
  })

  it('send a pasted picture file through the HTML paste first', () => {
    const patched = applyPatch('studio-clipboard-objects', keyboard)
    expect(patched).toContain(
      [
        '    const ieumHtml = ieumPictureHtml(data, ext, wHwp, hHwp);',
        '    if (ieumHtml) {',
        "      pasteExternalHtml.call(this, ieumHtml, '', hasSelection);",
        '      return;',
        '    }',
        '    // 스냅샷으로 삽입 (Undo 지원)',
      ].join('\n'),
    )
  })

  it('let the app write a block, and leave another editor’s copy to that editor', () => {
    const patched = applyPatch('studio-clipboard-objects', keyboard)
    expect(patched).toContain(
      "import { ieumPasteHtmlInCell, ieumPictureHtml, ieumPictureIsRendering, ieumSelectionHtml } from '@ieum/clipboard-html';",
    )
    expect(patched).toContain(
      'html = ieumSelectionHtml(this.wasm,\n            start.sectionIndex,',
    )
    expect(patched).not.toContain('this.wasm.exportSelectionHtml(')
    expect(patched).toContain(
      '    text === internalClipboardText &&\n    readRhwpClipboardToken(html) === null;',
    )
    expect(patched).toContain(
      '  if (items && readRhwpClipboardToken(html) === null && !ieumPictureIsRendering(html, text)) {',
    )
  })

  it('fail when the text is gone, and are in the studio build', () => {
    expect(() =>
      applyPatch('studio-clipboard-objects', keyboard.replace('exportSelectionHtml', 'x')),
    ).toThrow(/rhwp patch/)
    expect(STUDIO_PATCHES).toContain('studio-clipboard-objects')
  })
})

/**
 * The names TypeScript cannot find in one file read alone (imports unresolved, so what a file
 * imports counts as declared): what the code uses that the file neither declares nor imports.
 */
function unresolvedNames(file: string, text: string): Set<string> {
  const slash = (path: string) => path.replaceAll('\\', '/')
  const target = slash(file)
  const host = ts.createCompilerHost({})
  const read = host.getSourceFile
  host.getSourceFile = (name, language) =>
    slash(name) === target ? ts.createSourceFile(name, text, language, true) : read(name, language)
  const program = ts.createProgram(
    [target],
    { noResolve: true, noEmit: true, lib: ['lib.esnext.d.ts', 'lib.dom.d.ts'], types: [] },
    host,
  )
  const names = new Set<string>()
  for (const diagnostic of program.getSemanticDiagnostics(program.getSourceFile(target))) {
    // 2304: cannot find name; 2552: cannot find name, did you mean
    if (diagnostic.code !== 2304 && diagnostic.code !== 2552) continue
    const message = ts.flattenDiagnosticMessageText(diagnostic.messageText, ' ')
    const name = /'([^']+)'/.exec(message)?.[1]
    if (name) names.add(name)
  }
  return names
}

describe('the studio source the build fetched', () => {
  // build-studio.mjs keeps it under the tag the engine names (vendor/rhwp-core, decision 0050)
  const core = JSON.parse(
    readFileSync(join(__dirname, '..', '..', '..', 'vendor', 'rhwp-core', 'package.json'), 'utf8'),
  )
  const studio = join(
    __dirname,
    '..',
    'node_modules',
    '.cache',
    'rhwp-studio',
    core.rhwp.tag,
    'rhwp-studio',
  )
  const files = [
    'src/main.ts',
    'src/embed/protocol.ts',
    'src/core/document-dirty-state.ts',
    'src/core/wasm-bridge.ts',
    'src/core/event-bus.ts',
    'src/engine/command.ts',
    'src/engine/input-handler.ts',
    'src/engine/input-handler-keyboard.ts',
    'src/engine/input-handler-mouse.ts',
    'src/engine/input-handler-text.ts',
    'src/engine/input-handler-table.ts',
    'src/command/commands/edit.ts',
    'src/command/commands/format.ts',
    'src/command/commands/insert.ts',
    'src/command/commands/table.ts',
    'src/command/shortcut-map.ts',
    'src/ui/dialog.ts',
    'src/ui/find-dialog.ts',
    'src/ui/table-cell-props-dialog.ts',
    'src/ui/toolbar.ts',
    'src/command/dispatcher.ts',
    'src/command/registry.ts',
    'src/i18n/locales/ko.ts',
    'src/i18n/locales/en.ts',
    'src/view/canvas-view.ts',
    'src/ui/bookmark-dialog.ts',
    'src/ui/font-set-dialog.ts',
    'src/ui/font-set-edit-dialog.ts',
    'src/ui/page-setup-dialog.ts',
    'src/ui/style-dialog.ts',
    'src/ui/style-edit-dialog.ts',
    'src/ui/history-dialog.ts',
  ].map((file) => join(studio, file))

  // only where a build has fetched it; a fresh checkout has nothing to look at
  it.skipIf(!existsSync(studio))('takes every studio patch exactly once', () => {
    for (const name of STUDIO_PATCHES) {
      const targets = files.filter((file) => patchTargets(name, file))
      expect(targets, name).toHaveLength(1)
    }
    // Later patches may deliberately anchor on text introduced by earlier ones.
    for (const file of files) {
      let code = readFileSync(file, 'utf8')
      for (const name of STUDIO_PATCHES) {
        if (patchTargets(name, file)) code = applyPatch(name, code)
      }
    }
  })

  // A patch that names something its file no longer has builds without a word (the bundler
  // leaves the name to the global scope) and fails when it runs: rhwp v0.9.0's main.ts stopped
  // importing getLocalFontRecords, which studio-pc-fonts called (decision 0116).
  it.skipIf(!existsSync(studio))(
    'names nothing its file does not declare or import',
    () => {
      for (const file of files) {
        const names = STUDIO_PATCHES.filter((name) => patchTargets(name, file))
        if (names.length === 0 || !existsSync(file)) continue
        const before = readFileSync(file, 'utf8')
        const after = names.reduce((code, name) => applyPatch(name, code), before)
        const known = unresolvedNames(file, before)
        expect(
          [...unresolvedNames(file, after)].filter((name) => !known.has(name)),
          file,
        ).toEqual([])
      }
    },
    120_000,
  )

  it.skipIf(!existsSync(studio))(
    'puts 쉬운 말로 풀기 after 메모 in both menus, in build order',
    () => {
      const file = join(studio, 'src/engine/input-handler.ts')
      let code = readFileSync(file, 'utf8')
      for (const name of STUDIO_PATCHES) {
        if (patchTargets(name, file)) code = applyPatch(name, code)
      }
      const lines = code.split(/\r?\n/)
      const after = (method: string) => {
        const from = lines.findIndex((line) =>
          line.includes(`private ${method}(): ContextMenuItem[]`),
        )
        const memo = lines.indexOf("      { type: 'command', commandId: 'insert:comment' },", from)
        return lines[memo + 1]
      }
      const item = `      { type: 'command', commandId: '${EASY_WORDS_COMMAND}' },`
      expect(after('getTableContextMenuItems')).toBe(item)
      expect(after('getDefaultContextMenuItems')).toBe(item)
    },
  )

  it.skipIf(!existsSync(studio))('has what the plugin and the Hangul keys reach into', () => {
    const read = (file: string) => {
      try {
        return readFileSync(join(studio, file), 'utf8')
      } catch {
        return null
      }
    }
    expect(missingPluginHooks(read)).toEqual([])
    const commands = join(studio, 'src', 'command', 'commands')
    const sources = readdirSync(commands)
      .filter((file) => file.endsWith('.ts'))
      .map((file) => readFileSync(join(commands, file), 'utf8'))
      .join('\n')
    expect(missingHancomCommands(sources)).toEqual([])
  })
})

describe('rhwp Hangul-key patches', () => {
  it('adapt the shortcut table after its last entry, importing the module', () => {
    const source = [
      'export const defaultShortcuts: [ShortcutDef, string][] = [',
      "  [{ key: 'z', ctrl: true }, 'edit:undo'],",
      "  [{ key: 'p', ctrl: true, shift: true }, 'table:block-product'],",
      '];',
      '',
      'export function matchShortcut() {}',
      '',
    ].join('\n')
    const patched = applyPatch('studio-hancom-shortcuts', source)
    expect(patched).toContain(`import { adaptToHancom } from '${HANCOM_KEYS_MODULE}';`)
    expect(patched.indexOf('adaptToHancom(defaultShortcuts);')).toBeGreaterThan(
      patched.indexOf('];'),
    )
    expect(patched).toContain("  [{ key: 'z', ctrl: true }, 'edit:undo'],")
    expect(patched).toContain('export function matchShortcut() {}')
  })

  it('give the menus the new labels through the command registry', () => {
    const source = [
      "import type { CommandDef } from './types';",
      '',
      'export class CommandRegistry {',
      '  register(def: CommandDef): void {',
      '    this.commands.set(def.id, def);',
      '  }',
      '}',
      '',
    ].join('\n')
    const patched = applyPatch('studio-hancom-labels', source)
    expect(patched).toContain(`import { withHancomLabel } from '${HANCOM_KEYS_MODULE}';`)
    expect(patched).toContain('    this.commands.set(def.id, withHancomLabel(def));')
    expect(patched).not.toContain('this.commands.set(def.id, def);')
  })

  it("register the new commands after the studio's own, in its locale", () => {
    const source = [
      "import { initI18n, t } from '@/i18n/index.ts';",
      'registry.registerAll(pageCommands);',
      'registry.registerAll(toolCommands);',
      '',
    ].join('\n')
    const patched = applyPatch('studio-hancom-commands', source)
    expect(patched).toContain("import { getLocale } from '@/i18n/core.ts';")
    expect(patched).toContain(
      `import { hancomCommands, installHancomMainKeys, installHancomMenuItems, installHanjaKey } from '${HANCOM_KEYS_MODULE}';`,
    )
    // the studio parts the new commands build on are handed over; the module imports none
    expect(patched).toContain(
      "import { InsertTextCommand, InsertTabCommand } from '@/engine/command';",
    )
    expect(patched).toContain("import { ModalDialog } from '@/ui/dialog';")
    expect(patched).toContain("import { FindDialog, navigateToSearchHit } from '@/ui/find-dialog';")
    expect(patched).toContain("import { CellBorderBgDialog } from '@/ui/cell-border-bg-dialog';")
    expect(patched).toContain("import { showToast } from '@/ui/toast';")
    expect(patched).toContain(
      '  InsertTextCommand, InsertTabCommand, ModalDialog, FindDialog, navigateToSearchHit,\n' +
        '  CellBorderBgDialog, TableCellPropsDialog, showToast,\n}));',
    )
    expect(patched.indexOf('registry.registerAll(hancomCommands(getLocale(), {')).toBeGreaterThan(
      patched.indexOf('registry.registerAll(toolCommands);'),
    )
    expect(patched).toContain('installHancomMenuItems(document, getLocale());')
    // the main process asks the editor about Ctrl+Shift+S and Ctrl+Shift+H through it
    expect(patched).toContain('installHancomMainKeys(window, () => inputHandler, dispatcher);')
    // the Hanja key on a word already typed
    expect(patched).toContain('installHanjaKey(window, () => inputHandler, dispatcher);')
  })

  it('give the bridge the page number calls of engine patch 0014', () => {
    const source = [
      '  applyStyle(sec: number, para: number, styleId: number): { ok: boolean } {',
      '    return { ok: true };',
      '  }',
      '',
    ].join('\n')
    const patched = applyPatch('studio-hancom-page-number', source)
    expect(patched).toContain(
      '  setPageNumberPos(sec: number, format: number, position: number, dash: boolean): string {',
    )
    expect(patched).toContain(
      'return (this.doc as any).setPageNumberPos(sec, format, position, dash);',
    )
    expect(patched).toContain('return (this.doc as any).getPageNumberPos(sec);')
    expect(patched.indexOf('setPageNumberPos(sec')).toBeLessThan(patched.indexOf('  applyStyle('))
  })

  it('give the bridge the one-cell resize call of engine patch 0016', () => {
    const source = [
      '  moveTableOffset(sec: number, parentPara: number, controlIdx: number, deltaH: number, deltaV: number): { ok: boolean; ppi: number; ci: number } {',
      '    return { ok: true, ppi: 0, ci: 0 };',
      '  }',
      '',
    ].join('\n')
    const patched = applyPatch('studio-single-cell-resize', source)
    expect(patched).toContain('  resizeTableCell(')
    expect(patched).toContain(
      'return JSON.parse((this.doc as any).resizeTableCell(sec, parentPara, controlIdx, row, col, vertical, forward));',
    )
    expect(patched.indexOf('resizeTableCell(')).toBeLessThan(patched.indexOf('  moveTableOffset('))
    // and the cell placing call of engine patch 0027 (H/W, Shift+Up/Down)
    expect(patched).toContain(
      'return JSON.parse((this.doc as any).setTableCellExtents(sec, parentPara, controlIdx, vertical, JSON.stringify(extents)));',
    )
  })

  it('puts a new row below a merged cell after the merge, in both insert paths', () => {
    const source = [
      "import { t } from '../../i18n/index.ts';",
      'function applyTableInsertRowColumn() {',
      '  switch (mode) {',
      "          case 'row-below':",
      '            wasm.insertTableRow(pos.sectionIndex, pos.parentParaIndex!, pos.controlIndex!, cellInfo.row, true);',
      '            break;',
      '  }',
      '}',
      'const commands = [',
      '  {',
      "    id: 'table:insert-row-below',",
      "    label: t('command.table.insertRowBelow.registryLabel'),",
      '    canExecute: inTable,',
      '    execute(services) {',
      '      const ih = services.getInputHandler();',
      '      if (!ih) return;',
      '      const pos = ih.getCursorPosition();',
      '      if (pos.parentParaIndex === undefined || pos.controlIndex === undefined || pos.cellIndex === undefined) return;',
      '      const cellInfo = services.wasm.getCellInfo(pos.sectionIndex, pos.parentParaIndex, pos.controlIndex, pos.cellIndex);',
      '      safeTableOp(() => ih.executeOperation({',
      "        kind: 'snapshot',",
      "        operationType: 'insertTableRow',",
      '        operation: (wasm) => {',
      '          wasm.insertTableRow(pos.sectionIndex, pos.parentParaIndex!, pos.controlIndex!, cellInfo.row, true);',
      '          return pos;',
      '        },',
      "      }), '줄 추가');",
      '    },',
      '  },',
      '];',
      '',
    ].join('\n')
    const patched = applyPatch('studio-merged-row-below', source)
    expect(patched).toContain(`import { insertRowBelow } from '${HANCOM_KEYS_MODULE}';`)
    expect(patched).toContain(
      'const afterRow = cellInfo.row + Math.max(1, cellInfo.rowSpan || 1) - 1 + i;',
    )
    expect(patched).toContain('wasm.mergeTableCells(')
    expect(patched).toContain('      insertRowBelow(services);')
    expect(patched).not.toContain('safeTableOp(() => ih.executeOperation({')
  })

  it('hand the equal-size stubs to the app’s own equalizer', () => {
    const source = [
      "import { t } from '../../i18n/index.ts';",
      '// HWP/HWPX cannot persist independent per-row or per-column geometry. Keep',
      '// commands that require that representation unavailable at command routing.',
      'const localTableGeometryCanPersist = () => false;',
      '',
      '  {',
      "    id: 'table:cell-height-equal',",
      "    label: t('command.table.cellHeightEqual.label'),",
      "    shortcutLabel: 'H',",
      '    canExecute: localTableGeometryCanPersist,',
      '    execute() {},',
      '  },',
      '  {',
      "    id: 'table:cell-width-equal',",
      "    label: t('command.table.cellWidthEqual.label'),",
      "    shortcutLabel: 'W',",
      '    canExecute: localTableGeometryCanPersist,',
      '    execute() {},',
      '  },',
      '',
    ].join('\n')
    const patched = applyPatch('studio-hancom-equal-cells', source)
    expect(patched).toContain(`import { equalizeTableCells } from '${HANCOM_KEYS_MODULE}';`)
    expect(patched).not.toContain('localTableGeometryCanPersist')
    expect(patched).toContain('    canExecute: inTableOrCellSelection,')
    expect(patched).toContain("      equalizeTableCells(services, 'height', getLocale() === 'ko');")
    expect(patched).toContain("      equalizeTableCells(services, 'width', getLocale() === 'ko');")
  })

  it('hand the sequences to the module, the second key first and the IME path too', () => {
    const source = [
      "import { matchShortcut, defaultShortcuts } from '@/command/shortcut-map';",
      'export function onKeyDown(this: any, e: KeyboardEvent): void {',
      '  this._cellBlockLetterImeGuard?.reset();',
      '  if (this._pendingChordK) {}',
      '  if (this.connectorDrawingMode) {',
      '    return;',
      '  }',
      '  if (e.isComposing || e.keyCode === 229) {',
      "    if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.code === 'KeyM') {",
      '      e.preventDefault();',
      '      this._pendingChordM = true;',
      '      return;',
      '    }',
      '  }',
      '}',
      'export function handleCtrlKey(this: any, e: KeyboardEvent): void {',
      "  if (e.key === '/' && !e.shiftKey && !e.altKey) {",
      '    this.commandPalette?.open();',
      '    return;',
      '  }',
      '  const cmdId = matchShortcut(e, defaultShortcuts);',
      "  if ((e.key === 'k' || e.key === 'K' || e.key === 'ㅏ') && !e.shiftKey && !e.altKey) {",
      '    this._pendingChordK = true;',
      '  }',
      '}',
      '',
    ].join('\n')
    const patched = applyPatch('studio-hancom-chords', source)
    expect(patched).toContain(
      `import { hancomCellBlockKey, hancomCellKey, hancomChordKey, hancomChordStart, hancomContextKey, hancomCtrlKey, hancomTableObjectKey } from '${HANCOM_KEYS_MODULE}';`,
    )
    // the second key is looked at before anything else the handler does
    expect(patched).toContain(
      '  this._cellBlockLetterImeGuard?.reset();\n  if (hancomChordKey(this, e)) return;\n  if (this._pendingChordK)',
    )
    // a table-object key and a cell block's keys come before the selection is dropped; the
    // block's keys are told what the studio's shortcut table makes of the key
    expect(patched).toContain(
      '  if (hancomTableObjectKey(this, e)) return;\n' +
        '  if (hancomCellBlockKey(this, e, (ev: KeyboardEvent) => matchShortcut(ev, defaultShortcuts))) return;\n' +
        '  if (hancomCellKey(this, e)) return;\n' +
        '  if (this.connectorDrawingMode) {',
    )
    // the studio no longer starts its own Ctrl+M on the IME path
    expect(patched).not.toContain('this._pendingChordM = true;')
    expect(patched).toContain(
      '  if (e.isComposing || e.keyCode === 229) {\n    if (hancomCtrlKey(this, e)) return;',
    )
    // the keys that depend on the caret come ahead of the studio's shortcut table
    const context = patched.indexOf('  if (hancomContextKey(this, e)) return;')
    expect(context).toBeGreaterThan(patched.indexOf('this.commandPalette?.open();'))
    expect(context).toBeLessThan(
      patched.indexOf('const cmdId = matchShortcut(e, defaultShortcuts);'),
    )
    // and the module comes ahead of the studio's Ctrl+K
    expect(
      patched.indexOf('  if (hancomChordStart(this, e)) return;\n  if ((e.key'),
    ).toBeGreaterThan(patched.indexOf('handleCtrlKey'))
  })

  it('fail when one edit of several is gone', () => {
    const source = "import type { CommandDef } from './types';\n"
    expect(() => applyPatch('studio-hancom-labels', source)).toThrow(/studio-hancom-labels/)
  })

  it('are all in the studio build', () => {
    for (const name of [
      'studio-hancom-shortcuts',
      'studio-hancom-labels',
      'studio-hancom-commands',
      'studio-hancom-chords',
      'studio-hancom-page-number',
    ] as const) {
      expect(STUDIO_PATCHES).toContain(name)
    }
  })
})

describe('the table/cell properties dialog on a cell block', () => {
  it('hands what its cell tab wrote to the module, in the same apply', () => {
    const source = [
      "import { t as i18nText } from '../i18n/index.ts';",
      '',
      '    const applyProps = () => {',
      '      this.wasm.setCellProperties(sec, ppi, ci, this.cellIdx, newCellProps as Partial<CellProperties>);',
      '      this.wasm.setTableProperties(sec, ppi, ci, newTableProps as Partial<TableProperties>);',
      '    };',
      '',
    ].join('\n')
    const patched = applyPatch('studio-hancom-cell-props-block', source)
    expect(patched).toContain(`import { hancomBlockCellProps } from '${HANCOM_KEYS_MODULE}';`)
    expect(patched).toContain(
      '      this.wasm.setCellProperties(sec, ppi, ci, this.cellIdx, newCellProps as Partial<CellProperties>);\n' +
        '      hancomBlockCellProps(this, newCellProps);\n' +
        '      this.wasm.setTableProperties(',
    )
    // after the border/fill patch, which rewrites the lines just above
    const order = STUDIO_PATCHES.indexOf('studio-hancom-cell-props-block')
    expect(order).toBeGreaterThan(STUDIO_PATCHES.indexOf('studio-table-props-border-bg'))
  })

  it('fails when the apply is gone', () => {
    expect(() =>
      applyPatch(
        'studio-hancom-cell-props-block',
        "import { t as i18nText } from '../i18n/index.ts';\n",
      ),
    ).toThrow(/exactly one occurrence/)
  })
})

describe('the character and paragraph dialogs on a cell block', () => {
  it("format the whole block through the editor's block path", () => {
    const source = [
      '    execute(services) {',
      '      const ih = services.getInputHandler();',
      '      if (!ih) return;',
      '      const charProps = ih.getCharProperties();',
      '      const savedSel = ih.getSelection();',
      '      if (!savedSel) return;',
      '      dialog.onApply = (mods) => {',
      '        ih.applyCharPropsToRange(savedSel.start, savedSel.end, mods);',
      '      };',
      '    },',
      '    execute(services) {',
      '      const range = sel ?? { start: curPos, end: curPos };',
      '      dialog.onApply = (mods) => {',
      '        ih.applyParaPropsToRange(range.start, range.end, mods);',
      '      };',
      '    },',
      '',
    ].join('\n')
    const patched = applyPatch('studio-hancom-block-format-dialogs', source)
    expect(patched).toContain('      if (!savedSel && !ieumBlock) return;')
    expect(patched).toContain("        if (ieumBlock) services.eventBus.emit('format-char', mods);")
    expect(patched).toContain(
      '        else if (savedSel) ih.applyCharPropsToRange(savedSel.start, savedSel.end, mods);',
    )
    expect(patched).toContain('        if (ieumBlock) ih.applyParaPropsAtCursor(mods);')
    expect(patched).toContain(
      '        else ih.applyParaPropsToRange(range.start, range.end, mods);',
    )
    expect(patched.split('const ieumBlock = ih.isInCellSelectionMode();')).toHaveLength(3)
    expect(STUDIO_PATCHES).toContain('studio-hancom-block-format-dialogs')
  })
})

describe("Hangul's plain drag of a horizontal table border", () => {
  it('asks the module first and lets the border go below the next line', () => {
    const source = [
      "import { showToast } from '@/ui/toast';",
      '  return {',
      '    min: prev === undefined ? -Infinity : prev + minSizePx,',
      '    max: next === undefined ? Infinity : next - minSizePx,',
      '  };',
      '  const inCellSel = this.cursor.isInCellSelectionMode();',
      "  if (state.edge.type === 'col' && inCellSel && range) {",
      '    updates = [];',
      '  } else {',
      '  }',
      '',
    ].join('\n')
    const patched = applyPatch('studio-hancom-row-drag', source)
    expect(patched).toContain(`import { hancomRowDragUpdates } from '${HANCOM_KEYS_MODULE}';`)
    expect(patched).toContain(
      "    max: next === undefined || edge.type === 'row' ? Infinity : next - minSizePx,",
    )
    expect(patched).toContain(
      '  const ieumRowDrag = hancomRowDragUpdates(this, state, deltaHwpUnit, e.altKey);',
    )
    expect(patched).toContain("  } else if (state.edge.type === 'col' && inCellSel && range) {")
    expect(STUDIO_PATCHES).toContain('studio-hancom-row-drag')
  })
})

describe('rhwp dialog patches', () => {
  const NAMES = STUDIO_PATCHES.filter((name) => name.startsWith('studio-dialogs-'))

  it('are all in the studio build', () => {
    expect(NAMES).toHaveLength(9)
  })

  it('await a confirm and a prompt, and do not wait for an alert', () => {
    const source = [
      "import type { CommandServices } from '@/command/types';",
      '  private doDelete(): void {',
      "    if (!confirm(t('dialog.bookmark.doDelete.message', { p1: bm.name }))) return;",
      '  }',
      '  private doRename(): void {',
      "    const newName = prompt('새 책갈피 이름:', bm.name);",
      "      alert(t('dialog.bookmark.doRename.message', { p1: MAX_BOOKMARK_NAME_LEN }));",
      '  }',
      '',
    ].join('\n')
    const patched = applyPatch('studio-dialogs-bookmark', source)
    expect(patched).toContain(
      `import { studioDialogs } from '${DIALOGS_MODULE}';\nimport type { CommandServices }`,
    )
    expect(patched).toContain('private async doDelete(): Promise<void> {')
    expect(patched).toContain('private async doRename(): Promise<void> {')
    expect(patched).toContain("if (!(await studioDialogs().confirm(t('dialog.bookmark.doDelete")
    expect(patched).toContain("await studioDialogs().prompt('새 책갈피 이름:', bm.name)")
    expect(patched).toContain('void studioDialogs().alert(t(')
    expect(patched).not.toMatch(/(?<![.\w])(confirm|prompt|alert)\(/)
  })

  it('keep CRLF sources working and fail when the call is gone', () => {
    const source = "import { ModalDialog } from './dialog';\r\n      alert(violation);\r\n"
    expect(applyPatch('studio-dialogs-page-setup', source)).toBe(
      `import { studioDialogs } from '${DIALOGS_MODULE}';\r\nimport { ModalDialog } from './dialog';\r\n` +
        '      void studioDialogs().alert(violation);\r\n',
    )
    expect(() =>
      applyPatch('studio-dialogs-page-setup', "import { ModalDialog } from './dialog';"),
    ).toThrow(/rhwp patch/)
  })
})

describe('the dialogs the studio asks through', () => {
  afterEach(() => vi.unstubAllGlobals())

  const own = {
    confirm: vi.fn(() => true),
    alert: vi.fn(),
    prompt: vi.fn(() => 'typed'),
  }

  it("run the window's own when the page holding the studio has none (the desktop app)", async () => {
    vi.stubGlobal('window', { ...own, parent: {} })
    expect(await studioDialogs().confirm('sure?')).toBe(true)
    expect(await studioDialogs().prompt('name', 'x')).toBe('typed')
    await studioDialogs().alert('hi')
    expect(own.confirm).toHaveBeenCalledWith('sure?')
    expect(own.prompt).toHaveBeenCalledWith('name', 'x')
    expect(own.alert).toHaveBeenCalledWith('hi')
  })

  it("ask the page's when it has them, and not the window's own", async () => {
    const page = { confirm: vi.fn(async () => false), alert: vi.fn(), prompt: vi.fn() }
    vi.stubGlobal('window', { ...own, parent: { seuofficeDialogs: page } })
    own.confirm.mockClear()
    expect(await studioDialogs().confirm('sure?')).toBe(false)
    expect(page.confirm).toHaveBeenCalledWith('sure?')
    expect(own.confirm).not.toHaveBeenCalled()
  })

  it("fall back to the window's own when the page is on another origin", async () => {
    const parent = {}
    Object.defineProperty(parent, 'seuofficeDialogs', {
      get() {
        throw new Error('SecurityError')
      },
    })
    vi.stubGlobal('window', { ...own, parent })
    own.confirm.mockClear()
    expect(await studioDialogs().confirm('sure?')).toBe(true)
    expect(own.confirm).toHaveBeenCalledOnce()
  })
})

describe('rhwp webkit-modeless-ime patch', () => {
  it('hooks macOS WebKit modeless Hangul handling after studio-collab-commit-ime', () => {
    expect(STUDIO_PATCHES.indexOf('studio-webkit-modeless-ime')).toBe(
      STUDIO_PATCHES.indexOf('studio-collab-commit-ime') + 1,
    )
    const source = [
      "import { showConfirm } from '@/ui/confirm-dialog';",
      '  if (!this.canInsertTextInFormMode?.(insertPos)) {',
      'export function onCompositionStart(this: any): void {',
      '  this.compositionBodyLogical = false;',
      "  if (this._cellBlockLetterImeGuard?.consume('compositionstart')) {",
      '    clearCellBlockLetterImeFollowup.call(this);',
      '    return;',
      '  }',
      '}',
      'export function onCompositionEnd(this: any): void {',
      '  if (anchor && finalLength > 0 && !headerFooterSelectionComposition) {',
      '  }',
      '}',
      'export function onInput(this: any, e?: InputEvent): void {',
      '  const text = normalizeTextNewlines(this.textarea.value);',
      '  if (this._isIOS && !this.isComposing) {',
      '  }',
      '}',
    ].join('\n')
    const afterQuick = applyPatch('studio-quick-correct', source)
    const afterCollab = applyPatch('studio-collab-commit-ime', afterQuick)
    const patched = applyPatch('studio-webkit-modeless-ime', afterCollab)
    expect(patched).toContain(WEBKIT_MODELESS_IME_MODULE)
    expect(patched).toContain('if (adoptWebKitModelessComposition(this)) return;')
    expect(patched).toContain(
      'if (finishWebKitModelessComposition(this, anchor, finalLength, fragmentId)) {',
    )
    expect(patched).toContain(
      'isMacWebKit() && handleWebKitModelessInput(this, e, text, charCount,',
    )
    expect(patched).toContain('meta?.hfTarget')
    expect(patched).toContain('meta?.fnTarget')
    expect(patched).toContain('meta?.bodyLogical')
  })
})
