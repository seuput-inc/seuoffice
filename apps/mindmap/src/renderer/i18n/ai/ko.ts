import type { en } from './en'

export const ko = {
  aiEmptyTitle: 'AI와 함께 지도 만들기',
  aiEmptyBody:
    '어떤 주제든 새 지도를 만들어 달라고 하거나, 지금 지도를 넓히고 정리하고 설명해 달라고 하세요. 파일을 첨부하면 그 내용으로 지도를 만듭니다.',
  aiStarterNewMap: '…에 대한 지도',
  aiStarterNewMapPrompt: '다음 주제로 마인드맵을 만들어 줘: ',
  aiStarterExpand: '고른 토픽 넓히기',
  aiStarterExpandPrompt: '고른 토픽에 하위 토픽을 더해 줘.',
  aiStarterTidy: '지도 정리하기',
  aiStarterTidyPrompt: '비슷한 토픽끼리 묶고 긴 제목을 줄여 줘. 아무것도 지우지는 마.',
  aiStarterSummarize: '지도 요약하기',
  aiStarterSummarizePrompt: '이 지도를 몇 문장으로 요약해 줘.',
  aiComposerPlaceholder: '지도를 만들거나 고쳐 달라고 AI에게 말해 보세요…',
  aiTurnsTitle: 'AI 차례 되돌리기',
  aiRollback: '되돌리기',
  aiRollbackIncomplete:
    '그 차례의 일부는 되돌리지 못했습니다. 지도의 되돌리기 기록이 그만큼 남아 있지 않습니다.',
  aiOverloadedError: 'AI 서비스가 혼잡합니다. 잠시 후 다시 시도하세요',
  aiToolReadMap: '지도 읽기',
  aiToolReadTopic: '토픽 "{title}" 읽기',
  aiToolEditMap: '지도 고침 · 편집 {total}개 중 {done}개',
  aiToolEditMapFailed: '지도를 고치지 못함',
  aiToolWriteMap: '지도 쓰기 · 시트 {count}개',
  aiToolWriteMapFailed: '지도를 쓰지 못함',
  aiToolImageSearchDone: '"{query}" 이미지 검색 ({count}장)',
  aiToolInsertImage: '이미지 넣기',
  aiToolInsertImageDone: '이미지를 넣었습니다',
  aiToolGenImageDone: 'AI 생성 이미지를 넣었습니다',
} satisfies Record<keyof typeof en, string>
