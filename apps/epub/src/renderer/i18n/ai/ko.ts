import type { en } from './en'

export const ko = {
  aiEmptyTitle: 'AI와 함께 책 다루기',
  aiEmptyBody:
    '책 내용을 묻거나, 글을 바로잡거나 다시 쓰게 하거나, 책 전체를 다른 언어로 번역하게 해 보세요.',
  aiComposerPlaceholder: '책에 대해 묻거나 고칠 내용을 AI에게 말해 보세요…',
  aiStarterSummary: '이 장 요약하기',
  aiStarterSummaryPrompt: '지금 보이는 장을 몇 문장으로 요약해 줘.',
  aiStarterFind: '책에서 찾기',
  aiStarterFindPrompt: '책에서 다음 내용이 나오는 곳을 찾아 줘: ',
  aiStarterProofread: '이 장 교정하기',
  aiStarterProofreadPrompt: '지금 보이는 장의 오타와 맞춤법 실수를 고쳐 줘. 다른 것은 바꾸지 마.',
  aiStarterTranslate: '책 번역하기',
  aiStarterTranslatePrompt: '이 책을 다음 언어로 번역해 줘: ',
  aiToolReadBook: '책 정보와 목차 읽기',
  aiToolReadChapter: '{n}장 읽기',
  aiToolReadChapterPlain: '장 읽기',
  aiToolFindText: '책에서 "{query}" 찾기 · 결과 {count}개',
  aiToolFindTextPlain: '책에서 찾기',
  aiToolEditBlocks: '책 고침 · 편집 {count}개',
  aiToolEditBlocksRefused: '책을 고치지 못함',
  aiToolTranslate: '책 번역 창 열기',
  aiToolTranslateFailed: '책 번역 창을 열지 못함',
  aiOverloadedError: 'AI 서비스가 혼잡합니다. 잠시 후 다시 시도하세요',
} satisfies Record<keyof typeof en, string>
