import type { en } from './en'

export const ko = {
  aiEmptyTitle: 'AI로 그리기',
  aiEmptyBody:
    '순서도, 시퀀스 다이어그램, 조직도를 그려 달라고 하거나, 이 다이어그램을 설명하고 늘리고 정리해 달라고 하세요. 파일을 첨부하면 그 내용을 다이어그램으로 만듭니다.',
  aiStarterFlowchart: '…의 순서도',
  aiStarterFlowchartPrompt: '다음 과정을 순서도로 그려 줘: ',
  aiStarterExplain: '이 다이어그램 설명',
  aiStarterExplainPrompt: '이 다이어그램이 무엇을 나타내는지 몇 문장으로 설명해 줘.',
  aiStarterTidy: '배치 정리',
  aiStarterTidyPrompt: '이 쪽의 도형을 가지런히 맞추고 간격을 고르게 해 줘. 아무것도 지우지 마.',
  aiStarterNext: '다음 단계 더하기',
  aiStarterNextPrompt: '선택한 도형 다음 단계를 더하고 선으로 이어 줘.',
  aiComposerPlaceholder: '다이어그램을 그리거나 고쳐 달라고 하세요…',
  aiTurnsTitle: 'AI 차례 되돌리기',
  aiRollback: '되돌리기',
  aiRollbackIncomplete:
    '그 차례의 일부를 되돌리지 못했습니다. 그 뒤에 다이어그램이 바뀌었습니다. 편집기의 실행 취소를 쓰세요.',
  aiOverloadedError: 'AI 서비스가 혼잡합니다. 잠시 후 다시 시도하세요',
  aiToolReadDiagram: '"{page}" 쪽 읽음',
  aiToolApplyOps: '다이어그램 고침 · 연산 {count}개',
  aiToolApplyMermaid: 'Mermaid 다이어그램을 그림',
  aiToolApplyOpsFailed: '다이어그램을 바꾸지 않음',
} satisfies Record<keyof typeof en, string>
