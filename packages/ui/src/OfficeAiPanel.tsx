import { useState, type CSSProperties, type ReactNode, type Ref } from 'react'
import { isRtlLang, type Lang } from '@seuoffice/i18n'
import { AiMark } from './AiMark'
import { AiPanelSideButton } from './AiPanelSideButton'
import type { AiPanelPrefs, AiPanelSide } from './ai-panel-prefs'
import {
  IconCheck,
  IconClock,
  IconClose,
  IconCopy,
  IconNewChat,
  IconRegenerate,
  IconRollback,
  IconSidebarCollapse,
} from './icons'
import { aiSubscriptionText } from './strings-ai-subscription'

export interface OfficeAiPanelProps {
  /** Root class name: `'copilot'` (default) or `'ai-panel'` (docs/slides). */
  readonly rootClassName?: string
  readonly lang: Lang
  readonly asideRef?: Ref<HTMLElement>
  readonly style?: CSSProperties
  readonly dragOver?: boolean
  readonly onDragOver?: React.DragEventHandler<HTMLElement>
  readonly onDragLeave?: React.DragEventHandler<HTMLElement>
  readonly onDrop?: React.DragEventHandler<HTMLElement>
  readonly resizing?: boolean
  readonly onStartResize?: React.PointerEventHandler<HTMLDivElement>
  /** Optional project chat switcher menu. */
  readonly chatMenu?: ReactNode
  /** Place `chatMenu` between title & actions (`'between'`) or inside `.ai-panel-header-actions` (`'actions'`). */
  readonly chatMenuPlacement?: 'between' | 'actions'
  /** When supplied, renders `<AiPanelSideButton>` in header actions. */
  readonly onMoveSide?: (side: AiPanelSide) => Promise<AiPanelPrefs>
  readonly showNewChat?: boolean
  readonly newChatLabel?: string
  readonly onNewChat?: () => void
  readonly collapseLabel?: string
  readonly onCollapse?: () => void
  readonly headerExtraActions?: ReactNode
  /** Optional band mounted directly beneath the header (e.g. PDF overview). */
  readonly headerBelow?: ReactNode
  readonly logRef?: Ref<HTMLDivElement>
  readonly onLogScroll?: React.UIEventHandler<HTMLDivElement>
  /** Chat messages or empty state rendered inside `.ai-chat`. */
  readonly children: ReactNode
  /** Optional band between `.ai-chat` and `.ai-composer` (e.g. `<AiVersionsBar>`). */
  readonly betweenLogAndComposer?: ReactNode
  /** Composer area content. */
  readonly composer?: ReactNode
  /** Wrap `composer` inside `<div className="ai-composer">` (default `true`). */
  readonly wrapComposer?: boolean
  /** Optional overlay / modal mounted inside `<aside>`. */
  readonly overlay?: ReactNode
}

/**
 * Shared Office AI side panel layout shell: resizer, header (`AiMark` + title +
 * side toggle + new chat + collapse), scrollable `.ai-chat`, optional versions
 * band, and `.ai-composer` slot. Keeps exact class names for 1:1 CSS parity.
 */
export function OfficeAiPanel({
  rootClassName = 'copilot',
  lang,
  asideRef,
  style,
  dragOver,
  onDragOver,
  onDragLeave,
  onDrop,
  resizing,
  onStartResize,
  chatMenu,
  chatMenuPlacement = 'between',
  onMoveSide,
  showNewChat,
  newChatLabel,
  onNewChat,
  collapseLabel,
  onCollapse,
  headerExtraActions,
  headerBelow,
  logRef,
  onLogScroll,
  children,
  betweenLogAndComposer,
  composer,
  wrapComposer = true,
  overlay,
}: OfficeAiPanelProps) {
  const titleText = aiSubscriptionText(lang, 'aiAssistant')
  const classes = [
    rootClassName,
    dragOver ? 'ai-panel-dragover' : '',
    resizing ? 'ai-panel-resizing' : '',
  ]
    .filter(Boolean)
    .join(' ')

  return (
    <aside
      ref={asideRef}
      className={classes}
      style={style}
      dir={isRtlLang(lang) ? 'rtl' : undefined}
      onDragOver={onDragOver}
      onDragLeave={onDragLeave}
      onDrop={onDrop}
    >
      {onStartResize && (
        <div
          className="ai-panel-resizer"
          role="separator"
          aria-orientation="vertical"
          aria-label={titleText}
          onPointerDown={onStartResize}
        />
      )}
      <header className="ai-panel-header">
        <span className="ai-panel-title">
          <AiMark size={22} />
          {titleText}
        </span>
        {chatMenu && chatMenuPlacement === 'between' && chatMenu}
        <div className="ai-panel-header-actions">
          {chatMenu && chatMenuPlacement === 'actions' && chatMenu}
          {headerExtraActions}
          {onMoveSide && <AiPanelSideButton lang={lang} onMove={onMoveSide} />}
          {showNewChat && onNewChat && (
            <button
              type="button"
              className="ai-header-btn"
              onClick={onNewChat}
              data-tip={newChatLabel}
              aria-label={newChatLabel ?? 'New chat'}
            >
              <IconNewChat size={15} />
            </button>
          )}
          {onCollapse && (
            <button
              type="button"
              className="ai-header-btn ai-panel-collapse"
              onClick={onCollapse}
              data-tip={collapseLabel}
              aria-label={collapseLabel ?? 'Collapse panel'}
            >
              <IconSidebarCollapse size={15} />
            </button>
          )}
        </div>
      </header>
      {headerBelow}
      <div ref={logRef} className="ai-chat" onScroll={onLogScroll}>
        {children}
      </div>
      {betweenLogAndComposer}
      {composer && (wrapComposer ? <div className="ai-composer">{composer}</div> : composer)}
      {overlay}
    </aside>
  )
}

/* ---- Composable AI Panel Sub-Primitives ---- */

export interface AiReplyToolbarProps {
  readonly copyLabel: string
  readonly copiedLabel?: string
  readonly onCopy: () => void
  readonly regenerateLabel?: string
  readonly onRegenerate?: () => void
  readonly rollbackLabel?: string
  readonly onRollback?: () => void
  readonly extra?: ReactNode
}

/** Standard assistant message footer toolbar (copy, regenerate, rollback). */
export function AiReplyToolbar({
  copyLabel,
  copiedLabel,
  onCopy,
  regenerateLabel,
  onRegenerate,
  rollbackLabel,
  onRollback,
  extra,
}: AiReplyToolbarProps) {
  const [copied, setCopied] = useState(false)

  const handleCopy = () => {
    onCopy()
    setCopied(true)
    setTimeout(() => setCopied(false), 1500)
  }

  return (
    <div className="ai-msg-toolbar">
      <button
        type="button"
        className="ai-msg-tool-btn"
        onClick={handleCopy}
        data-tip={copied ? (copiedLabel ?? copyLabel) : copyLabel}
        aria-label={copied ? (copiedLabel ?? copyLabel) : copyLabel}
      >
        {copied ? <IconCheck size={14} /> : <IconCopy size={14} />}
      </button>
      {onRegenerate && (
        <button
          type="button"
          className="ai-msg-tool-btn"
          onClick={onRegenerate}
          data-tip={regenerateLabel}
          aria-label={regenerateLabel ?? 'Regenerate'}
        >
          <IconRegenerate size={14} />
        </button>
      )}
      {onRollback && (
        <>
          <span className="ai-rollback-sep" aria-hidden />
          <button
            type="button"
            className="ai-rollback-btn"
            onClick={onRollback}
            data-tip={rollbackLabel}
          >
            <IconRollback size={13} />
            {rollbackLabel && <span>{rollbackLabel}</span>}
          </button>
        </>
      )}
      {extra}
    </div>
  )
}

export interface AiScopeBarProps {
  readonly label: string
  readonly hint?: string
  readonly previewText?: string
  readonly previewExtra?: ReactNode
  readonly clearLabel?: string
  readonly onClear?: () => void
}

/** Standard composer selection-scope indicator row + optional excerpt preview. */
export function AiScopeBar({
  label,
  hint,
  previewText,
  previewExtra,
  clearLabel,
  onClear,
}: AiScopeBarProps) {
  return (
    <>
      <div className="ai-scope-row">
        {hint && <span className="ai-scope-hint">{hint}</span>}
        <span className="ai-scope-label">{label}</span>
        {onClear && (
          <button
            type="button"
            className="ai-scope-clear"
            onClick={onClear}
            data-tip={clearLabel}
            aria-label={clearLabel ?? 'Clear selection scope'}
          >
            <IconClose size={12} />
          </button>
        )}
      </div>
      {(previewText || previewExtra) && (
        <div className="ai-scope-preview">
          {previewText}
          {previewExtra}
        </div>
      )}
    </>
  )
}

export interface AiStarterPrompt {
  readonly id?: string
  readonly label: string
  readonly prompt: string
}

export interface AiEmptyStateProps {
  readonly title: string
  readonly body: string
  readonly note?: string
  readonly starters?: readonly AiStarterPrompt[]
  readonly onSelectStarter?: (prompt: string) => void
  readonly children?: ReactNode
}

/** Standard empty-conversation welcome card with clickable starter prompts. */
export function AiEmptyState({
  title,
  body,
  note,
  starters,
  onSelectStarter,
  children,
}: AiEmptyStateProps) {
  return (
    <div className="ai-chat-empty">
      <div className="ai-chat-empty-title">{title}</div>
      <div className="ai-chat-empty-body">{body}</div>
      {note && <div className="ai-chat-empty-note">{note}</div>}
      {starters && starters.length > 0 && onSelectStarter && (
        <div className="ai-starter-list">
          {starters.map((item, idx) => (
            <button
              key={item.id ?? `${item.label}-${idx}`}
              type="button"
              className="ai-starter"
              onClick={() => onSelectStarter(item.prompt)}
            >
              {item.label}
            </button>
          ))}
        </div>
      )}
      {children}
    </div>
  )
}

export interface AiVersionEntry {
  readonly id: string
  readonly label: string
  readonly timeText?: string
}

export interface AiVersionsBarProps {
  readonly title: string
  readonly note?: string
  readonly versions: readonly AiVersionEntry[]
  readonly rollbackLabel: string
  readonly onRollback: (id: string) => void
}

/** Standard recent-AI-changes rollback footer strip (markdown, html, mindmap, diagram). */
export function AiVersionsBar({
  title,
  note,
  versions,
  rollbackLabel,
  onRollback,
}: AiVersionsBarProps) {
  if (versions.length === 0) return null
  return (
    <div className="ai-versions">
      <div className="ai-versions-title">
        <IconClock size={13} />
        <span>{title}</span>
      </div>
      {note && <div className="ai-versions-note">{note}</div>}
      {versions.map((v) => (
        <div key={v.id} className="ai-version-row">
          <span className="ai-version-label" title={v.label}>
            {v.label}
          </span>
          {v.timeText && <span className="ai-version-time">{v.timeText}</span>}
          <button type="button" className="ai-version-rollback" onClick={() => onRollback(v.id)}>
            {rollbackLabel}
          </button>
        </div>
      ))}
    </div>
  )
}
