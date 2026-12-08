import type { LangDicts } from './index'

function defineDict<D extends Record<string, string>>(dicts: LangDicts<D>): LangDicts<D> {
  return dicts
}

/**
 * Common renderer UI strings shared across the 10 office apps:
 * core buttons, save/file state labels, view/zoom actions, and find/replace controls.
 */
export const commonUiStrings = defineDict({
  en: {
    // Core buttons & actions
    save: 'Save',
    saveAs: 'Save As…',
    cancel: 'Cancel',
    ok: 'OK',
    close: 'Close',
    closeEsc: 'Close (Esc)',
    apply: 'Apply',
    delete: 'Delete',
    copy: 'Copy',
    cut: 'Cut',
    paste: 'Paste',
    undo: 'Undo',
    redo: 'Redo',
    find: 'Find',
    replace: 'Replace',
    replaceAll: 'Replace All',
    print: 'Print',
    export: 'Export',
    import: 'Import',
    reset: 'Reset',
    retry: 'Retry',
    confirm: 'Confirm',
    clear: 'Clear',
    edit: 'Edit',
    settings: 'Settings',
    model: 'Model',

    // File & save state
    saving: 'Saving…',
    savedOk: 'Saved',
    unsaved: 'Unsaved',
    autoSave: 'Auto save',
    autoSaveTip: 'Saves every 30 seconds and when the window loses focus',
    loading: 'Loading…',
    untitled: 'Untitled',

    // View & zoom
    zoomIn: 'Zoom in',
    zoomOut: 'Zoom out',
    fitPage: 'Fit page',
    actualSize: 'Actual size',

    // Find & replace controls
    findPlaceholder: 'Find',
    replacePlaceholder: 'Replace with',
    matchCase: 'Match case',
    wholeWord: 'Whole words only',
    noResults: 'No results',
    nextMatch: 'Next (Enter)',
    prevMatch: 'Previous (Shift+Enter)',
  },
  ko: {
    // Core buttons & actions
    save: '저장',
    saveAs: '다른 이름으로 저장…',
    cancel: '취소',
    ok: '확인',
    close: '닫기',
    closeEsc: '닫기 (Esc)',
    apply: '적용',
    delete: '삭제',
    copy: '복사',
    cut: '잘라내기',
    paste: '붙여넣기',
    undo: '실행 취소',
    redo: '다시 실행',
    find: '찾기',
    replace: '바꾸기',
    replaceAll: '모두 바꾸기',
    print: '인쇄',
    export: '내보내기',
    import: '가져오기',
    reset: '초기화',
    retry: '다시 시도',
    confirm: '확인',
    clear: '지우기',
    edit: '편집',
    settings: '설정',
    model: '모델',

    // File & save state
    saving: '저장 중…',
    savedOk: '저장됨',
    unsaved: '저장 안 됨',
    autoSave: '자동 저장',
    autoSaveTip: '30초마다, 그리고 다른 창으로 넘어갈 때 저장합니다',
    loading: '불러오는 중…',
    untitled: '제목 없음',

    // View & zoom
    zoomIn: '확대',
    zoomOut: '축소',
    fitPage: '페이지 맞춤',
    actualSize: '실제 크기',

    // Find & replace controls
    findPlaceholder: '찾기',
    replacePlaceholder: '바꿀 내용',
    matchCase: '대/소문자 구분',
    wholeWord: '단어 단위로',
    noResults: '결과 없음',
    nextMatch: '다음 (Enter)',
    prevMatch: '이전 (Shift+Enter)',
  },
})

export type CommonUiKey = keyof typeof commonUiStrings.en
