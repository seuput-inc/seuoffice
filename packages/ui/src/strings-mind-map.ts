import type { Lang } from '@seuoffice/i18n'

export interface MindMapCardLabels {
  readonly title: string
  readonly nodeCount: (count: number) => string
  readonly layoutLeftRight: string
  readonly layoutTopDown: string
  readonly toggleLayout: string
  readonly resetView: string
  readonly exportPng: string
  readonly exportSvg: string
  readonly insert: string
  readonly jumpToBlock: string
  readonly expand: string
  readonly collapse: string
}

export const MIND_MAP_CARD_LABELS: Record<Lang, MindMapCardLabels> = {
  en: {
    title: 'Mind map',
    nodeCount: (count) => `${count} nodes`,
    layoutLeftRight: 'Switch to left-right layout',
    layoutTopDown: 'Switch to top-down layout',
    toggleLayout: 'Toggle layout',
    resetView: 'Reset view',
    exportPng: 'Download PNG',
    exportSvg: 'Download SVG',
    insert: 'Insert into document',
    jumpToBlock: 'Jump to cited block',
    expand: 'Expand branch',
    collapse: 'Collapse branch',
  },
  ko: {
    title: '마인드맵',
    nodeCount: (count) => `노드 ${count}개`,
    layoutLeftRight: '좌우 레이아웃으로 전환',
    layoutTopDown: '상하 레이아웃으로 전환',
    toggleLayout: '레이아웃 전환',
    resetView: '보기 초기화',
    exportPng: 'PNG 내려받기',
    exportSvg: 'SVG 내려받기',
    insert: '문서에 삽입',
    jumpToBlock: '인용 위치로 이동',
    expand: '가지 펼치기',
    collapse: '가지 접기',
  },
}
