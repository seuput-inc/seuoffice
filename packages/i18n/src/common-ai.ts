import type { LangDicts } from './index'

function defineDict<D extends Record<string, string>>(dicts: LangDicts<D>): LangDicts<D> {
  return dicts
}

/**
 * Common AI panel, tool activity, edit queue, proposal, mind-map, and redaction
 * dialog strings shared across the 10 office apps.
 */
export const commonAiStrings = defineDict({
  en: {
    // Core AI panel chrome & status
    aiSend: 'Send',
    aiStop: 'Stop',
    aiNewChat: 'New chat',
    aiOpenAssistant: 'Open AI assistant',
    aiCollapsePanel: 'Collapse panel',
    aiThinking: 'Thinking',
    aiWorking: 'Working',
    aiGroupWorking: 'Working…',
    aiWorkedSteps: 'Worked · {n} steps',
    aiHintIdle: 'Enter to send, Shift+Enter for a new line',
    aiHintBusy: 'Replying…',
    aiRetry: 'Retry',
    aiUndelivered: 'Not sent',
    aiStopped: 'Stopped',
    aiNoReply: '(no reply)',
    aiTruncatedNote: '(The reply was cut off by the length limit and may be incomplete.)',
    aiTurnLimit: 'Reached the per-run step limit. Send another instruction to continue.',
    aiCopyReplyTitle: 'Copy reply',
    aiRegenerateTitle: 'Regenerate',
    aiCopied: 'Copied',

    // AI attachments & tools
    aiAttachTitle: 'Attach local files (or drag them onto the panel)',
    aiRemoveAttachmentTitle: 'Remove attachment',
    aiSumImageAttachment: 'Image attachment {name}',
    aiSumReadAttachment: 'Read attachment',
    aiSumReadAttachmentName: 'Read attachment {name}',
    aiTooManyImages: 'At most {max} images per message; extras were ignored',
    aiImageReadFail: '{name}: failed to read',
    aiToolWebSearch: 'Web search',
    aiToolWebSearchDone: 'Searched "{query}" · {count} results',
    aiToolReadUrl: 'Read web page',
    aiToolReadUrlDone: 'Read {host} · {chars} chars',
    aiToolGenImage: 'Generate image',
    aiToolImageSearch: 'Image search',

    // AI Ask popover, edit queue, proposals, chips & mind map
    aiAskBtn: 'Ask AI',
    aiAskQueue: 'Add to queue',
    aiAskSendNow: 'Send now',
    aiAskUpdate: 'Update',
    aiAskEditTitle: 'Edit instruction',
    aiQueueRowEdit: 'Edit',
    aiQueueDiscard: 'Discard',
    aiQueueFullNotice: 'Queue is full ({max} items). Send or remove one first.',
    aiQueueOrphan: 'Target text was removed or modified',
    aiSnapshotsTitle: 'Recent AI changes',
    aiSummarizeBtn: 'Summarize',
    aiSummarizePrompt: 'Summarize this document.',
    aiNameFile: 'Suggest file name',
    aiProposalAccept: 'Accept',
    aiProposalReject: 'Reject',
    aiProposalDismiss: 'Dismiss',
    aiRevisionAcceptAll: 'Accept all',
    aiRevisionRejectAll: 'Reject all',
    aiPartialAdopt: 'Keep',
    aiPartialDiscard: 'Discard',
    aiScopeClearTitle: 'Clear selection scope',
    aiMindMapTitle: 'Mind map',
    aiMindMapBtn: 'AI Mind Map',
    aiChipReplaceImage: 'Replace image',
    aiChipTableEdit: 'Edit table',
    aiChipFixGrammar: 'Fix grammar',

    // AI errors
    aiNetworkError:
      'Network problem: could not reach the AI service. Check your connection and try again',
    aiOverloadedError: 'The AI service is busy right now — please try again in a moment',
    aiTimeoutError: 'AI response timed out',
    aiUnknownError: 'The AI request failed. Try again',
    aiCreditsExhausted: 'Out of credits. Top up with your AI provider',

    // Redaction dialog
    redactMenuLabel: 'Hide the selection from AI',
    redactDialogDesc:
      'The words stay in the document and in the file; the model sees the placeholder below instead. Name it so the model knows what it stands for.',
    redactDialogScope:
      "Hiding covers this app's AI. The CLI, MCP tools and headless export read the file directly, and they still see these words.",
    redactDialogPlaceholder: 'Placeholder name, e.g. client phone',
    redactCancel: 'Cancel',
    redactInsert: 'Hide',
    redactEnable: 'Right-click a selection to hide it from the model.',
    redactShowLabel: 'Show the selection to AI again',
  },
  ko: {
    // Core AI panel chrome & status
    aiSend: '보내기',
    aiStop: '중지',
    aiNewChat: '새 대화',
    aiOpenAssistant: 'AI 도우미 열기',
    aiCollapsePanel: '패널 접기',
    aiThinking: '생각 중',
    aiWorking: '작업 중',
    aiGroupWorking: '작업 중…',
    aiWorkedSteps: '완료 · {n}단계',
    aiHintIdle: 'Enter로 보내기, Shift+Enter로 줄 바꿈',
    aiHintBusy: '답변 중…',
    aiRetry: '다시 시도',
    aiUndelivered: '보내지 못했습니다',
    aiStopped: '중지됨',
    aiNoReply: '(응답 없음)',
    aiTruncatedNote: '(응답이 길이 제한으로 잘려 내용이 불완전할 수 있습니다.)',
    aiTurnLimit: '한 번에 할 수 있는 단계를 다 썼습니다. 이어서 하려면 지시를 다시 보내세요.',
    aiCopyReplyTitle: '답변 복사',
    aiRegenerateTitle: '다시 생성',
    aiCopied: '복사됨',

    // AI attachments & tools
    aiAttachTitle: '로컬 파일을 첨부 (패널로 끌어다 놓아도 됩니다)',
    aiRemoveAttachmentTitle: '첨부 파일 제거',
    aiSumImageAttachment: '이미지 첨부 {name}',
    aiSumReadAttachment: '첨부 파일 읽기',
    aiSumReadAttachmentName: '첨부 파일 {name} 읽기',
    aiTooManyImages: '이미지는 메시지 하나에 {max}장까지 보낼 수 있습니다. 넘는 이미지는 뺐습니다',
    aiImageReadFail: '{name}: 읽기 실패',
    aiToolWebSearch: '웹 검색',
    aiToolWebSearchDone: '"{query}" 검색 · 결과 {count}개',
    aiToolReadUrl: '웹 문서 읽기',
    aiToolReadUrlDone: '{host} 읽음 · {chars}자',
    aiToolGenImage: '이미지 생성',
    aiToolImageSearch: '이미지 검색',

    // AI Ask popover, edit queue, proposals, chips & mind map
    aiAskBtn: 'AI 수정 요청',
    aiAskQueue: '대기열에 추가',
    aiAskSendNow: '바로 보내기',
    aiAskUpdate: '수정',
    aiAskEditTitle: '지시 수정',
    aiQueueRowEdit: '편집',
    aiQueueDiscard: '버리기',
    aiQueueFullNotice: '대기열이 가득 찼습니다({max}개). 먼저 보내거나 하나를 지우세요.',
    aiQueueOrphan: '대상 텍스트가 삭제되거나 변경되었습니다',
    aiSnapshotsTitle: '최근 AI 변경',
    aiSummarizeBtn: '요약',
    aiSummarizePrompt: '이 문서를 요약해 주세요.',
    aiNameFile: '파일 이름 추천',
    aiProposalAccept: '받아들이기',
    aiProposalReject: '거부',
    aiProposalDismiss: '닫기',
    aiRevisionAcceptAll: '모두 수락',
    aiRevisionRejectAll: '모두 거부',
    aiPartialAdopt: '사용',
    aiPartialDiscard: '버리기',
    aiScopeClearTitle: '선택 범위 해제',
    aiMindMapTitle: '마인드맵',
    aiMindMapBtn: 'AI 마인드맵',
    aiChipReplaceImage: '이미지 교체',
    aiChipTableEdit: '표 편집',
    aiChipFixGrammar: '맞춤법 교정',

    // AI errors
    aiNetworkError:
      '네트워크에 문제가 있어 AI 서비스에 연결할 수 없습니다. 연결을 확인한 후 다시 시도하세요',
    aiOverloadedError: 'AI 서비스가 혼잡합니다. 잠시 후 다시 시도하세요',
    aiTimeoutError: 'AI 응답 시간 초과',
    aiUnknownError: 'AI 요청이 실패했습니다. 다시 시도하세요',
    aiCreditsExhausted: '크레딧이 부족합니다. 사용 중인 AI 제공업체에서 충전하세요',

    // Redaction dialog
    redactMenuLabel: '선택한 부분을 AI에서 숨기기',
    redactDialogDesc:
      '문서는 그대로 두고 AI에게는 아래 자리표시자만 보냅니다. 이름을 붙이면 AI가 무엇을 뜻하는지 알 수 있습니다.',
    redactDialogScope:
      '이 앱의 AI에만 적용됩니다. CLI, MCP 도구, 창 없는 내보내기는 파일을 직접 읽으므로 이 단어들은 여전히 보입니다.',
    redactDialogPlaceholder: '자리표시자 이름, 예: 고객 전화',
    redactCancel: '취소',
    redactInsert: '숨기기',
    redactEnable: '선택한 부분을 오른쪽 클릭해 AI에서 숨깁니다.',
    redactShowLabel: '선택 영역을 AI에 다시 표시',
  },
})

export type CommonAiKey = keyof typeof commonAiStrings.en
