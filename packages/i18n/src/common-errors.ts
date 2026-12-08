import type { LangDicts } from './index'

function defineDict<D extends Record<string, string>>(dicts: LangDicts<D>): LangDicts<D> {
  return dicts
}

/**
 * Common renderer error strings shared across the 10 office apps.
 */
export const commonErrorStrings = defineDict({
  en: {
    loadFailed: 'Could not open the file',
    saveFailed: 'Save failed: {error}',
    saveFailedStatus: 'Save failed',
    printFailed: 'Print failed: {error}',
    exportFailed: 'Export failed: {error}',
    imageLoadFail: 'Failed to load image',
    imageProcessFail: 'Image processing failed',
    errNetwork: 'Network error. Check your connection and try again.',
    errInvalidFormat: 'Invalid file format',
    errPermissionDenied: 'Permission denied',
    errCancelled: 'Operation cancelled',
    errUnknown: 'Unknown error',
  },
  ko: {
    loadFailed: '파일을 열 수 없습니다',
    saveFailed: '저장 실패: {error}',
    saveFailedStatus: '저장 실패',
    printFailed: '인쇄 실패: {error}',
    exportFailed: '내보내기 실패: {error}',
    imageLoadFail: '이미지 로드 실패',
    imageProcessFail: '이미지 처리 실패',
    errNetwork: '네트워크 오류가 발생했습니다. 연결을 확인한 후 다시 시도하세요.',
    errInvalidFormat: '잘못된 파일 형식입니다',
    errPermissionDenied: '권한이 없습니다',
    errCancelled: '작업이 취소되었습니다',
    errUnknown: '알 수 없는 오류',
  },
})

export type CommonErrorKey = keyof typeof commonErrorStrings.en

/**
 * Common Electron main-process dialog and attachment validation strings shared
 * verbatim across the office apps.
 */
export const commonMainDialogStrings = defineDict({
  en: {
    closeUnsavedMsg: 'Do you want to save changes to "{name}"?',
    closeUnsavedDetail: "Your changes will be lost if you don't save them.",
    btnSave: 'Save',
    btnDontSave: "Don't Save",
    btnCancel: 'Cancel',
    untitledFile: 'Untitled',
    dlgAddAttachment: 'Attach files',
    filterSupported: 'Supported Files',
    filterAll: 'All Files',
    filterImages: 'Images',
    filterPdf: 'PDF Files',
    errUnsupportedExt: '{name}: unsupported format ({ext})',
    errNotFile: '{name}: not a file',
    errTooLarge: '{name}: exceeds {mb} MB',
    errImageTooLarge: '{name}: image exceeds {mb} MB',
    errUnreadable: '{name}: unreadable',
    errFileTooLarge: 'File exceeds {mb} MB',
    errParseFailed: 'Could not parse file',
    errImageNoText: 'Images cannot be read as text',
    errNotImage: 'Not an image file',
  },
  ko: {
    closeUnsavedMsg: '"{name}"의 변경 내용을 저장하시겠습니까?',
    closeUnsavedDetail: '저장하지 않으면 변경 내용이 사라집니다.',
    btnSave: '저장',
    btnDontSave: '저장 안 함',
    btnCancel: '취소',
    untitledFile: '제목 없음',
    dlgAddAttachment: '파일 첨부',
    filterSupported: '지원되는 파일',
    filterAll: '모든 파일',
    filterImages: '이미지',
    filterPdf: 'PDF 파일',
    errUnsupportedExt: '{name}: 지원하지 않는 형식({ext})',
    errNotFile: '{name}: 파일이 아닙니다',
    errTooLarge: '{name}: {mb}MB를 넘습니다',
    errImageTooLarge: '{name}: 이미지가 {mb}MB를 넘습니다',
    errUnreadable: '{name}: 읽을 수 없습니다',
    errFileTooLarge: '파일이 {mb}MB를 넘습니다',
    errParseFailed: '파일을 읽지 못했습니다',
    errImageNoText: '이미지는 텍스트로 읽을 수 없습니다',
    errNotImage: '이미지 파일이 아닙니다',
  },
})

export type CommonMainDialogKey = keyof typeof commonMainDialogStrings.en
