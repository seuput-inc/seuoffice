import type { CSSProperties, ReactNode } from 'react'
import { useI18n } from './i18n/locale'
import { useModalDialog } from './modal-dialog'

export interface DialogFrameProps {
  readonly title: string
  readonly className?: string | undefined
  readonly style?: CSSProperties | undefined
  readonly bodyClassName?: string | undefined
  readonly bodyRole?: string | undefined
  readonly rawBody?: boolean | undefined
  readonly onClose: () => void
  readonly closeOnBackdrop?: boolean | undefined
  readonly closeDisabled?: boolean | undefined
  readonly header?: ReactNode | undefined
  readonly footer?: ReactNode | undefined
  readonly onConfirm?: (() => void) | undefined
  readonly confirmLabel?: string | undefined
  readonly confirmDisabled?: boolean | undefined
  readonly confirmOnEnter?: boolean | undefined
  readonly cancelLabel?: string | undefined
  readonly cancelDisabled?: boolean | undefined
  readonly actionVariant?: 'compact' | 'primary-action' | undefined
  readonly extraActions?: ReactNode | undefined
  readonly error?: string | null | undefined
  readonly children: ReactNode
}

/** Shared modal shell for Sheets dialogs (backdrop + focus trap + header/body/footer). */
export function DialogFrame({
  title,
  className = 'format-cells-dialog',
  style,
  bodyClassName = 'dialog-body',
  bodyRole,
  rawBody = false,
  onClose,
  closeOnBackdrop = true,
  closeDisabled = false,
  header,
  footer,
  onConfirm,
  confirmLabel,
  confirmDisabled,
  confirmOnEnter = false,
  cancelLabel,
  cancelDisabled = false,
  actionVariant = 'compact',
  extraActions,
  error,
  children,
}: DialogFrameProps): React.JSX.Element {
  const { t } = useI18n()
  const modal = useModalDialog(() => {
    if (!closeDisabled) onClose()
  })
  const secondaryCls = actionVariant === 'primary-action' ? 'secondary' : undefined
  const primaryCls = actionVariant === 'primary-action' ? 'primary-action' : 'primary'
  const errorNode = error ? (
    <p className="dialog-note dialog-error" role="alert">
      {error}
    </p>
  ) : null
  return (
    <div
      className="dialog-backdrop"
      onClick={closeOnBackdrop && !closeDisabled ? onClose : undefined}
    >
      <div
        className={className}
        style={style}
        role="dialog"
        {...modal}
        aria-label={title}
        onClick={(event) => event.stopPropagation()}
        onKeyDown={(event) => {
          if (
            confirmOnEnter &&
            onConfirm &&
            !confirmDisabled &&
            event.key === 'Enter' &&
            !(event.target instanceof HTMLButtonElement) &&
            !(event.target instanceof HTMLTextAreaElement)
          ) {
            event.preventDefault()
            onConfirm()
            return
          }
          modal.onKeyDown(event)
        }}
      >
        {header !== undefined ? header : <header>{title}</header>}
        {rawBody ? (
          <>
            {children}
            {errorNode}
          </>
        ) : (
          <div className={bodyClassName} role={bodyRole} aria-label={bodyRole ? title : undefined}>
            {children}
            {errorNode}
          </div>
        )}
        {footer !== undefined ? (
          footer
        ) : onConfirm || cancelLabel ? (
          <footer className="dialog-actions">
            {extraActions}
            <button
              type="button"
              className={secondaryCls}
              disabled={cancelDisabled}
              onClick={onClose}
            >
              {cancelLabel ?? t(actionVariant === 'primary-action' ? 'cancel' : 'cancel')}
            </button>
            {onConfirm && (
              <button
                type="button"
                className={primaryCls}
                disabled={confirmDisabled}
                onClick={onConfirm}
              >
                {confirmLabel ?? t(actionVariant === 'primary-action' ? 'ok' : 'ok')}
              </button>
            )}
          </footer>
        ) : null}
      </div>
    </div>
  )
}
