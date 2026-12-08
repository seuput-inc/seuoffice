import type { Lang } from '@seuoffice/i18n'
import { EDIT_QUEUE_MAX } from '@seuoffice/agent-core/edit-queue'

export interface EditQueueCardLabels {
  readonly title: string
  readonly countText: (count: number) => string
  readonly hint: string
  readonly orphanTip?: string
  readonly editRowLabel: string
  readonly removeRowLabel: string
  readonly discardLabel: string
  readonly cancelLabel: string
  readonly discardConfirmText: (count: number) => string
  readonly sendLabel: (liveCount: number) => string
}

/** Build localized `EditQueueCard` labels matching the 4 apps' exact copy. */
export function createEditQueueLabels(
  lang: Lang,
  max: number = EDIT_QUEUE_MAX,
): EditQueueCardLabels {
  if (lang === 'ko') {
    return {
      title: '수정 대기열',
      countText: (count) => `${count}/${max}`,
      hint: '항목을 클릭하면 해당 위치로 이동합니다',
      orphanTip: '대상 텍스트가 삭제되거나 변경되었습니다',
      editRowLabel: '편집',
      removeRowLabel: '삭제',
      discardLabel: '버리기',
      cancelLabel: '취소',
      discardConfirmText: (count) => `대기열 ${count}개를 모두 비울까요?`,
      sendLabel: (liveCount) => `${liveCount}개 보내기`,
    }
  }
  return {
    title: 'Queued edits',
    countText: (count) => `${count}/${max}`,
    hint: 'Click an item to jump to its target',
    orphanTip: 'Target text was removed or modified',
    editRowLabel: 'Edit',
    removeRowLabel: 'Delete',
    discardLabel: 'Discard',
    cancelLabel: 'Cancel',
    discardConfirmText: (count) => `Discard all ${count} queued edits?`,
    sendLabel: (liveCount) => `Send ${liveCount}`,
  }
}
