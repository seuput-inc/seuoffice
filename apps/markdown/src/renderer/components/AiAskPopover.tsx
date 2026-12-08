/**
 * Floating "Ask AI" entry on a text selection, plus the anchored popover that
 * captures one instruction — sent immediately or queued as an anchored edit.
 * Clicking a queued anchor in the document re-opens the popover in edit mode.
 */
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { ReactElement } from 'react'
import type { Editor } from '@tiptap/core'
import { NodeSelection } from '@tiptap/pm/state'
import { CellSelection } from '@tiptap/pm/tables'
import {
  AiAskPopover as SharedAiAskPopover,
  AiAskTrigger,
  type AiAskAnchorRect,
  type AiAskChip,
} from '@seuoffice/ui'
import { useI18n, type StringKey } from '../i18n/locale'
import { AI_QUEUE_ANCHOR_CLICK, queueAnchorRange } from '../editor/aiQueueAnchors'
import { setInactiveSelectionShown } from '../editor/inactiveSelection'
import {
  EDIT_INSTRUCTION_MAX,
  EDIT_QUEUE_MAX,
  truncate,
  type EditQueueItem,
} from '../ai/edit-queue'

interface Props {
  editor: Editor
  queueFull: boolean
  getItem: (qid: string) => EditQueueItem | undefined
  /** run the instruction right away as a normal selection-scoped request */
  onSendNow: (text: string) => void
  /** anchor the current selection and append to the queue */
  onQueueAdd: (text: string) => void
  onQueueUpdate: (qid: string, text: string) => void
  onQueueRemove: (qid: string) => void
}

type OpenState = { mode: 'new' } | { mode: 'edit'; qid: string }
type SelectionKind = 'image' | 'table' | 'code' | 'task' | 'text'

const CHIP_KEYS: Record<SelectionKind, StringKey[]> = {
  image: ['aiChipReplaceImage', 'aiChipRegenImage', 'aiChipImageCaption'],
  table: ['aiChipTableEdit', 'aiChipPolish', 'aiChipFixGrammar'],
  code: ['aiChipExplainCode', 'aiChipFixCode', 'aiChipCommentCode'],
  task: ['aiChipSplitTasks', 'aiChipPrioritizeTasks', 'aiChipPolish'],
  text: ['aiChipPolish', 'aiChipShorten', 'aiChipExpand', 'aiChipFixGrammar'],
}

function selectionKind(editor: Editor): SelectionKind {
  const sel = editor.state.selection
  if (sel instanceof CellSelection) return 'table'
  if (sel instanceof NodeSelection) {
    if (sel.node.type.name === 'image') return 'image'
    if (sel.node.type.name === 'table') return 'table'
  }
  const { $from } = sel
  for (let depth = $from.depth; depth > 0; depth--) {
    const name = $from.node(depth).type.name
    if (name === 'codeBlock') return 'code'
    if (name === 'taskItem') return 'task'
    if (name === 'table') return 'table'
  }
  return 'text'
}

function rangeRect(editor: Editor, from: number, to: number): AiAskAnchorRect | null {
  try {
    const a = editor.view.coordsAtPos(from)
    const b = editor.view.coordsAtPos(to)
    return {
      left: Math.min(a.left, b.left),
      top: Math.min(a.top, b.top),
      right: Math.max(a.right, b.right),
      bottom: Math.max(a.bottom, b.bottom),
    }
  } catch {
    return null
  }
}

export function AiAskPopover({
  editor,
  queueFull,
  getItem,
  onSendNow,
  onQueueAdd,
  onQueueUpdate,
  onQueueRemove,
}: Props): ReactElement | null {
  const { t } = useI18n()
  const [trigger, setTrigger] = useState<{ left: number; top: number } | null>(null)
  const [open, setOpen] = useState<OpenState | null>(null)
  const [kind, setKind] = useState<SelectionKind>('text')
  const [initialText, setInitialText] = useState('')
  const openRef = useRef(open)
  openRef.current = open

  const getAnchorRect = useCallback((): AiAskAnchorRect | null => {
    const state = openRef.current
    if (!state) return null
    if (state.mode === 'edit') {
      const range = queueAnchorRange(editor.state, state.qid)
      return range ? rangeRect(editor, range.from, range.to) : null
    }
    const { from, to, empty } = editor.state.selection
    return empty ? null : rangeRect(editor, from, to)
  }, [editor])

  useEffect(() => {
    const update = () => {
      if (openRef.current) {
        setTrigger(null)
        return
      }
      const { empty, to } = editor.state.selection
      if (empty || !editor.isFocused) {
        setTrigger(null)
        return
      }
      const c = rangeRect(editor, to, to)
      setTrigger(c ? { left: c.right + 6, top: c.bottom + 4 } : null)
    }
    const hide = () => setTrigger(null)
    editor.on('selectionUpdate', update)
    editor.on('focus', update)
    editor.on('blur', hide)
    const scroller = document.querySelector('.editor-scroll')
    scroller?.addEventListener('scroll', update, { passive: true })
    window.addEventListener('resize', update)
    return () => {
      editor.off('selectionUpdate', update)
      editor.off('focus', update)
      editor.off('blur', hide)
      scroller?.removeEventListener('scroll', update)
      window.removeEventListener('resize', update)
    }
  }, [editor])

  useEffect(() => {
    const onAnchorClick = (e: Event) => {
      const qid = (e as CustomEvent<{ qid: string }>).detail?.qid
      const item = qid ? getItem(qid) : undefined
      if (!item) return
      setInitialText(item.instruction)
      setOpen({ mode: 'edit', qid: item.qid })
      setTrigger(null)
    }
    window.addEventListener(AI_QUEUE_ANCHOR_CLICK, onAnchorClick)
    return () => window.removeEventListener(AI_QUEUE_ANCHOR_CLICK, onAnchorClick)
  }, [getItem])

  const close = useCallback(() => {
    setOpen(null)
    setInitialText('')
    setInactiveSelectionShown(editor, false)
  }, [editor])

  const openFromSelection = () => {
    setInitialText('')
    setKind(selectionKind(editor))
    setOpen({ mode: 'new' })
    setTrigger(null)
    setInactiveSelectionShown(editor, true)
  }

  const editItem = open?.mode === 'edit' ? getItem(open.qid) : undefined
  const excerpt = (() => {
    if (!open) return ''
    if (open.mode === 'edit') {
      const range = queueAnchorRange(editor.state, open.qid)
      return range
        ? editor.state.doc.textBetween(range.from, range.to, ' ', ' ')
        : (editItem?.capturedText ?? '')
    }
    const { from, to } = editor.state.selection
    return editor.state.doc.textBetween(from, to, ' ', ' ')
  })()
    .replace(/\s+/g, ' ')
    .trim()

  const chips = useMemo<AiAskChip[]>(
    () => (open?.mode === 'new' ? CHIP_KEYS[kind].map((key) => ({ id: key, label: t(key) })) : []),
    [open?.mode, kind, t],
  )

  return (
    <>
      {trigger && !open && (
        <AiAskTrigger pos={trigger} label={t('aiAskBtn')} onOpen={openFromSelection} />
      )}
      {open && (
        <SharedAiAskPopover
          key={open.mode === 'edit' ? `edit:${open.qid}` : 'new'}
          getAnchorRect={getAnchorRect}
          scrollContainer=".editor-scroll"
          title={t(open.mode === 'edit' ? 'aiAskEditTitle' : 'aiAskTitle')}
          subtitle={excerpt ? truncate(excerpt, 60) : undefined}
          initialText={initialText}
          placeholder={t('aiAskPlaceholder')}
          closeLabel={t('aiCancel')}
          maxLength={EDIT_INSTRUCTION_MAX}
          chips={chips}
          primaryAction={
            open.mode === 'edit'
              ? {
                  label: t('aiAskUpdate'),
                  onClick: (value) => {
                    onQueueUpdate(open.qid, value)
                    close()
                  },
                }
              : {
                  label: t('aiAskQueue'),
                  disabled: queueFull,
                  tooltip: queueFull ? t('aiQueueFullNotice', { max: EDIT_QUEUE_MAX }) : undefined,
                  onClick: (value) => {
                    onQueueAdd(value)
                    close()
                  },
                }
          }
          secondaryAction={
            open.mode === 'edit'
              ? {
                  label: t('blockDelete'),
                  onClick: () => {
                    onQueueRemove(open.qid)
                    close()
                  },
                }
              : {
                  label: t('aiAskSendNow'),
                  requireText: true,
                  onClick: (value) => {
                    onSendNow(value)
                    close()
                  },
                }
          }
          onClose={close}
          onOutsideDismiss={(value) => {
            if (value) {
              if (open.mode === 'edit') onQueueUpdate(open.qid, value)
              else if (!queueFull) onQueueAdd(value)
            }
            close()
          }}
        />
      )}
    </>
  )
}
