import { useEffect, useLayoutEffect, useRef, useState, type Ref } from 'react'
import { IconClose, IconSparkle } from './icons'
import { trapTab } from './modal-keys'

export interface AiAskAnchorRect {
  readonly left: number
  readonly top: number
  readonly right: number
  readonly bottom: number
  /** Optional vertical band to stay inside (e.g. stage below ribbon). */
  readonly viewTop?: number
  readonly viewBottom?: number
}

export interface AiAskChip {
  readonly id: string
  readonly label: string
  /** Text inserted into input on click; defaults to `label`. */
  readonly fillText?: string
  /** Optional custom action handler (skips default input fill when provided). */
  readonly onClick?: () => void
}

export interface AiAskPopoverProps {
  /** Static anchor snapshot (e.g. PDF selection). */
  readonly rect?: AiAskAnchorRect | null
  /** Live anchor resolver re-evaluated on scroll/resize (e.g. docs/markdown/html/slides). */
  readonly getAnchorRect?: () => AiAskAnchorRect | null
  /** Scroll container element or CSS selector whose scroll updates `getAnchorRect`. */
  readonly scrollContainer?: HTMLElement | string | null
  readonly title: string
  readonly subtitle?: string
  readonly initialText?: string
  readonly placeholder: string
  readonly closeLabel: string
  readonly maxLength?: number
  readonly chips?: readonly AiAskChip[]
  readonly primaryAction: {
    readonly label: string
    readonly disabled?: boolean
    readonly tooltip?: string
    readonly onClick: (trimmedText: string) => void
  }
  readonly secondaryAction?: {
    readonly label: string
    readonly disabled?: boolean
    /** Disable automatically when input is empty (e.g. "Send now"). Default `false`. */
    readonly requireText?: boolean
    readonly onClick: (trimmedText: string) => void
  }
  /** Fallback invoked on Enter if `primaryAction` is disabled (e.g. queue full -> send now). */
  readonly onEnterFallback?: (trimmedText: string) => void
  readonly onClose: () => void
  /** Invoked on outside pointerdown (and optional window blur). Defaults to `onClose`. */
  readonly onOutsideDismiss?: (trimmedText: string) => void
  /** Dismiss/commit on window blur (needed when editor lives inside an iframe). */
  readonly dismissOnWindowBlur?: boolean
  /** Trap Tab navigation inside the popover (default `true`). */
  readonly trapFocus?: boolean
  readonly width?: number
  readonly gap?: number
  readonly edge?: number
}

export interface AiAskTriggerProps {
  readonly pos: { readonly left: number; readonly top: number }
  readonly label: string
  readonly onOpen: () => void
  readonly buttonRef?: Ref<HTMLButtonElement>
}

const DEFAULT_WIDTH = 340
const DEFAULT_GAP = 8
const DEFAULT_EDGE = 8
const DEFAULT_EST_HEIGHT = 150

/**
 * Compute viewport-clamped popover coordinates anchored below (or flipped above)
 * `rect`, staying inside `[viewTop, viewBottom]` when provided.
 */
export function computeAskPopoverPosition(
  rect: AiAskAnchorRect,
  size: { readonly width: number; readonly height: number },
  viewport: { readonly width: number; readonly height: number },
  opts?: { readonly gap?: number; readonly edge?: number },
): { left: number; top: number } {
  const gap = opts?.gap ?? DEFAULT_GAP
  const edge = opts?.edge ?? DEFAULT_EDGE
  const minTop = Math.max(edge, rect.viewTop ?? edge)
  const maxBottom = Math.min(viewport.height - edge, rect.viewBottom ?? viewport.height - edge)

  const maxLeft = Math.max(edge, viewport.width - size.width - edge)
  const left = Math.min(Math.max(edge, rect.left), maxLeft)

  const belowTop = rect.bottom + gap
  const aboveTop = rect.top - size.height - gap
  let top = belowTop
  if (belowTop + size.height > maxBottom && aboveTop >= minTop) {
    top = aboveTop
  } else if (belowTop + size.height > maxBottom) {
    top = Math.max(minTop, maxBottom - size.height)
  } else if (top < minTop) {
    top = minTop
  }
  return { left, top }
}

/** Floating sparkle pill rendered near an active selection to open `<AiAskPopover>`. */
export function AiAskTrigger({ pos, label, onOpen, buttonRef }: AiAskTriggerProps) {
  return (
    <button
      ref={buttonRef}
      type="button"
      className="ai-ask-trigger"
      style={{ left: pos.left, top: pos.top }}
      onPointerDown={(e) => {
        // Keep the editor selection alive while clicking the floating pill.
        e.preventDefault()
      }}
      onClick={onOpen}
    >
      <IconSparkle size={14} />
      <span>{label}</span>
    </button>
  )
}

/**
 * Anchored Ask-AI popover shared across docs, markdown, html, slides, and pdf.
 * Preserves `.ai-ask-pop*` class names, outside-click dismissal/commit, IME-safe
 * Enter submission, Esc close, and Tab focus trapping.
 */
export function AiAskPopover({
  rect,
  getAnchorRect,
  scrollContainer,
  title,
  subtitle,
  initialText = '',
  placeholder,
  closeLabel,
  maxLength = 500,
  chips,
  primaryAction,
  secondaryAction,
  onEnterFallback,
  onClose,
  onOutsideDismiss,
  dismissOnWindowBlur = false,
  trapFocus = true,
  width = DEFAULT_WIDTH,
  gap = DEFAULT_GAP,
  edge = DEFAULT_EDGE,
}: AiAskPopoverProps) {
  const [text, setText] = useState(initialText)
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null)
  const popRef = useRef<HTMLDivElement>(null)
  const inputRef = useRef<HTMLInputElement>(null)
  const textRef = useRef(text)
  textRef.current = text

  const resolveRect = (): AiAskAnchorRect | null =>
    getAnchorRect ? getAnchorRect() : (rect ?? null)

  const updatePos = () => {
    const anchor = resolveRect()
    if (!anchor) {
      setPos(null)
      return
    }
    const measuredHeight = popRef.current?.offsetHeight || DEFAULT_EST_HEIGHT
    setPos(
      computeAskPopoverPosition(
        anchor,
        { width, height: measuredHeight },
        { width: window.innerWidth, height: window.innerHeight },
        { gap, edge },
      ),
    )
  }

  useLayoutEffect(() => {
    updatePos()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [rect, getAnchorRect, width, gap, edge, subtitle, chips?.length])

  useEffect(() => {
    inputRef.current?.focus()
  }, [])

  useEffect(() => {
    const onReflow = () => updatePos()
    window.addEventListener('resize', onReflow)
    const scroller =
      typeof scrollContainer === 'string'
        ? document.querySelector<HTMLElement>(scrollContainer)
        : scrollContainer
    scroller?.addEventListener('scroll', onReflow, { passive: true })
    return () => {
      window.removeEventListener('resize', onReflow)
      scroller?.removeEventListener('scroll', onReflow)
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [scrollContainer, getAnchorRect, rect])

  useEffect(() => {
    const dismiss = () => {
      const trimmed = textRef.current.trim()
      if (onOutsideDismiss) onOutsideDismiss(trimmed)
      else onClose()
    }
    const onPointerDown = (e: PointerEvent) => {
      if (popRef.current?.contains(e.target as Node)) return
      dismiss()
    }
    document.addEventListener('pointerdown', onPointerDown, true)
    if (dismissOnWindowBlur) window.addEventListener('blur', dismiss)
    return () => {
      document.removeEventListener('pointerdown', onPointerDown, true)
      if (dismissOnWindowBlur) window.removeEventListener('blur', dismiss)
    }
  }, [onClose, onOutsideDismiss, dismissOnWindowBlur])

  if (!pos) return null

  const trimmed = text.trim()
  const primaryDisabled = Boolean(primaryAction.disabled) || trimmed.length === 0
  const secondaryDisabled =
    Boolean(secondaryAction?.disabled) ||
    (Boolean(secondaryAction?.requireText) && trimmed.length === 0)

  return (
    <div
      ref={popRef}
      className="ai-ask-pop"
      role="dialog"
      aria-label={title}
      style={{ left: pos.left, top: pos.top, width }}
      onKeyDown={(e) => {
        if (e.key === 'Escape') {
          e.preventDefault()
          e.stopPropagation()
          onClose()
        } else if (trapFocus && e.key === 'Tab' && popRef.current) {
          trapTab(popRef.current, e)
        }
      }}
    >
      <button
        type="button"
        className="ai-ask-pop-close"
        aria-label={closeLabel}
        data-tip={closeLabel}
        onClick={onClose}
      >
        <IconClose size={13} />
      </button>
      <div className="ai-ask-pop-title">{title}</div>
      {subtitle && (
        <div className="ai-ask-pop-sub" title={subtitle}>
          {subtitle}
        </div>
      )}
      <input
        ref={inputRef}
        className="ai-ask-pop-input"
        type="text"
        value={text}
        maxLength={maxLength}
        placeholder={placeholder}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
            e.preventDefault()
            if (!trimmed) return
            if (!primaryAction.disabled) primaryAction.onClick(trimmed)
            else onEnterFallback?.(trimmed)
          }
        }}
      />
      {chips && chips.length > 0 && (
        <div className="ai-ask-pop-chips">
          {chips.map((chip) => (
            <button
              key={chip.id}
              type="button"
              className="ai-ask-chip"
              onClick={() => {
                if (chip.onClick) {
                  chip.onClick()
                } else {
                  setText(chip.fillText ?? chip.label)
                  inputRef.current?.focus()
                }
              }}
            >
              {chip.label}
            </button>
          ))}
        </div>
      )}
      <div className="ai-ask-pop-foot">
        {secondaryAction && (
          <button
            type="button"
            className="ai-ask-cancel"
            disabled={secondaryDisabled}
            onClick={() => secondaryAction.onClick(trimmed)}
          >
            {secondaryAction.label}
          </button>
        )}
        <button
          type="button"
          className="ai-ask-confirm"
          disabled={primaryDisabled}
          data-tip={primaryAction.tooltip}
          onClick={() => primaryAction.onClick(trimmed)}
        >
          {primaryAction.label}
        </button>
      </div>
    </div>
  )
}
