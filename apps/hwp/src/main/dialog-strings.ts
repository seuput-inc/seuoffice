import { createI18n, getUiLang } from '@seuoffice/i18n'

/** Text the main process shows or hands back: the save dialogs, the unsaved-changes prompt, and attachment errors. */
const tDlg = createI18n({
  en: {
    dlgSaveTitle: 'Save HWP Document',
    untitledFile: 'Untitled',
    dlgExportPdfTitle: 'Export as PDF',
    filterHwp: 'HWP Documents (HWP)',
    filterHwpx: 'HWP Documents (HWPX)',
    filterPdf: 'PDF Documents',
    closeUnsavedMsg: 'This document has unsaved changes.',
    closeUnsavedDetail: 'Do you want to save them before closing?',
    btnSave: 'Save',
    btnDontSave: "Don't Save",
    btnCancel: 'Cancel',
    closeMemoMsg: 'A memo you are writing is still open.',
    closeMemoDetail:
      'Its text is not in the document yet. Discard it, along with any unsaved changes, and close?',
    btnDiscardClose: 'Discard and Close',
    errFileTooLarge: 'File exceeds the size limit',
    errParseFailed: 'Failed to parse file',
  },
  ko: {
    dlgSaveTitle: '한글 문서 저장',
    untitledFile: '제목 없음',
    dlgExportPdfTitle: 'PDF로 내보내기',
    filterHwp: '한글 문서 (HWP)',
    filterHwpx: '한글 문서 (HWPX)',
    filterPdf: 'PDF 문서',
    closeUnsavedMsg: '이 문서에 저장하지 않은 변경 사항이 있습니다.',
    closeUnsavedDetail: '닫기 전에 저장하시겠습니까?',
    btnSave: '저장',
    btnDontSave: '저장 안 함',
    btnCancel: '취소',
    closeMemoMsg: '작성 중인 메모 창이 열려 있습니다.',
    closeMemoDetail:
      '메모 내용은 아직 문서에 들어가지 않았습니다. 메모와 저장하지 않은 변경 사항을 버리고 닫을까요?',
    btnDiscardClose: '버리고 닫기',
    errFileTooLarge: '파일이 크기 제한을 초과했습니다',
    errParseFailed: '파일을 분석하지 못했습니다',
  },
})

export type DlgKey =
  | 'dlgSaveTitle'
  | 'untitledFile'
  | 'dlgExportPdfTitle'
  | 'filterHwp'
  | 'filterHwpx'
  | 'filterPdf'
  | 'closeUnsavedMsg'
  | 'closeUnsavedDetail'
  | 'btnSave'
  | 'btnDontSave'
  | 'btnCancel'
  | 'closeMemoMsg'
  | 'closeMemoDetail'
  | 'btnDiscardClose'
  | 'errFileTooLarge'
  | 'errParseFailed'

export const tm = (key: DlgKey, vars?: Record<string, string | number>): string =>
  tDlg(getUiLang(), key, vars)
