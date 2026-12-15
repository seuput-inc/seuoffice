# 0044 xlsx 저장 계획은 Rust 하나로 둔다

- 날짜: 2026-12-14
- 상태: 확정

## 맥락

xlsx 저장 계획기(편집 내용을 zip 항목 단위의 변경 계획 `MutationPlan`으로 바꾸는 코드)가 두 벌 있었다. Tauri 셸의 Rust(`crates/shell/src/host/d1/workbook_save*`, 41개 파일, 약 2만 1천 줄)와, 자바스크립트 호스트(Electron 메인, 웹, CLI, 기록 렌더러)가 쓰는 TypeScript(`packages/xlsx-gateway/src/gateway/`, 약 2만 5천 줄)다. Rust는 TypeScript를 옮겨 적은 것이라 같은 결함을 두 곳에서 따로 고쳐야 했고(PR #33), 한쪽만 고치면 두 판이 서로 다른 파일을 썼다. 결정 0025·0026은 문서 형식의 코어를 Rust로 두기로 했다.

## 결정

1. 계획기는 `crates/xlsx-save-planner` 하나다. 셸에서 Tauri와 무관한 계획 코드를 그대로 옮겼고, 셸은 그 crate를 링크한다(`crates/shell/src/host/d1.rs`의 `use xlsx_save_planner as workbook_save_planner;`). 셸에 계획 규칙은 남지 않는다. 공유 수식의 참조 이동은 `crates/xlsx-shared-formula`로 떼어 xlsx 엔진(사이드카)과 계획기가 함께 쓴다. 계획기가 사이드카 전체(ironcalc, calamine)를 wasm에 끌고 들어오지 않게 하려는 것이다.
2. 자바스크립트 호스트는 `crates/office-wasm`의 `xlsxSave.plan`으로 같은 코드를 부른다. `planCellEditsToXlsx`의 서명은 그대로이고, 본문은 `packages/xlsx-gateway/src/gateway/xlsx-save-engine.ts`의 `planWorkbookSave`다. TypeScript 계획기와 그것만 쓰던 코드는 지웠다.
3. TypeScript에 남는 경계는 다음이다. `EntrySource` 읽기(JSZip, 사이드카, 파일은 모두 비동기다)와 그 답의 기억, 엔진이 묻는 지역 시간의 달(피벗 날짜 묶음. wasm에는 시간대가 없다), 거부를 호출자가 잡는 오류 클래스로 바꾸는 표(`xlsx-save-errors.ts`), 조립(`assembleWithJsZip`, `saveWorkbookViaSidecar`)과 원자적 쓰기다.
4. 읽기 약속: 엔진은 비동기 읽기를 기다릴 수 없다. 읽기 콜백(칸 1)은 이미 가져온 것만 답한다. 없는 읽기는 빈 글로 이어 가면서 모자란 항목을 모아 `{ need }`로 돌려준다. 경계가 그것을 가져와 다시 부른다. 계획은 결정적이라 빠진 것 없이 끝난 회차가 계획이다. 거의 모든 계획이 읽는 세 파트(`xl/workbook.xml`, 그 관계, `[Content_Types].xml`)는 처음부터 가져가며, 보통 두 번 돈다.
5. 오류: 엔진은 거부를 계획 단계 이름과 문구로 돌려준다. 문구는 TypeScript가 던지던 것 그대로라 렌더러의 `SAVE_ERROR_PATTERNS`가 그대로 먹는다. 클래스는 문구 패턴으로 고르고, 같은 문구를 여러 클래스가 쓰면 단계로 가른다. `EntrySource`가 던진 오류는 그 오류 그대로 다시 던진다.
6. 엔진을 시작하지 않은 채 저장하면 저장이 실패한다. Electron 메인과 CLI는 원래 시작하고 있었고, 웹 저장(`apps/sheets/src/web/xlsx-save.ts`)과 기록 렌더러의 xlsx 재생(`byte-engine.mjs`)은 이 결정과 함께 시작하게 했다.

## 버린 대안

- **TypeScript를 정본으로 두고 셸의 Rust를 지운다.** 결정 0025·0026과 반대 방향이고, 셸이 자바스크립트를 다시 품어야 한다.
- **두 벌을 두고 비교 시험으로 맞춘다.** 표류를 늦출 뿐 막지 못한다. 고칠 때마다 두 번 고치는 일도 그대로다.
- **`EntrySource`를 동기로 바꾸거나 패키지 전체를 미리 넘긴다.** 사이드카 원본은 IPC 너머라 동기로 읽을 수 없고, 전체를 넘기면 큰 통합 문서(파트당 500 MiB까지 고칠 수 있다)에서 메모리 한도를 넘는다.
- **wasm 안에서 비동기로 기다린다(asyncify, JSPI).** asyncify는 엔진 전체의 크기와 속도를 해치고, JSPI는 모든 실행 환경에 있지 않다.

## 결과

- 바꾸기 전에 같은 저장마다 TypeScript와 Rust 계획을 나란히 돌려 바이트로 비교했다(게이트웨이 시험 1,217개, 시트 앱의 계획 시험 584개, `file-parse` 숨김 표시 시험 165개, 호출 942번). Rust 쪽에서 맞춘 차이: 정수인 실수로 기록된 숨김 표시 좌표를 거부하던 것(셸 판에도 있던 결함), 계산 필드의 `&apos;`, 시트를 더할 때 루트의 `xmlns:r`, 관계를 지운 뒤의 공백, 리치 데이터 콘텐츠 형식의 순서. TypeScript 쪽에서 맞춘 것은 첫머리 BOM(복호기가 지우던 것)이다.
- 남긴 차이: 속성 값에 `>`가 든 `<c:f data-x="…">`나 `<xdr:row …>`에서 TypeScript는 차트 참조와 앵커를 밀지 못하고 지나갔고, Rust는 민다. 그래서 그런 차트가 읽는 행을 지우는 저장을 Rust는 거부한다(TypeScript는 놓쳤다). `redaction-tag-mutations.test.ts`를 그에 맞췄다.
- 성능: 관계 13만 개 파트에 메모를 쓰는 저장은 계획기의 관계 읽기가 정규식 엔진이라 wasm에서 1.35초 걸렸다. 같은 규칙의 손 스캔으로 바꿔 0.23초가 됐다(네이티브 `parse_rels`는 419 ms에서 31 ms). 셸 판도 같은 코드라 함께 빨라졌다.
- 남은 일: 제품이 더는 부르지 않고 단위 시험만 부르는 옛 TypeScript 계획 함수가 `src/gateway/`에 약 1만 1천 7백 줄 남아 있다(`applyStructuralOps`, `applyCfRules`, `applyDvRules`, `StylesheetEditor`, `shift*` 등, 시험 파일 약 45개). 그 시험들을 `planCellEditsToXlsx`를 거치게 하거나 Rust 함수에 대한 얇은 wasm 묶음으로 옮기면서 지운다. 그 전까지 이 함수들의 시험은 제품 동작의 증거가 아니다.
- 남은 일 끝(2026-12-15): 그 시험 61개 파일을 `planCellEditsToXlsx`를 거치게 옮기고(`packages/xlsx-gateway/tests/helpers/save-harness.ts`) 옛 함수 약 1만 1천 1백 줄을 지웠다. 옮기면서 드러난 Rust 쪽 차이 넷을 고쳤다. 슬라이서를 지운 뒤 빈 `x14:slicerList`·`x14:slicerCaches`가 남던 것, 다른 시트로 가는 하이퍼링크 위치를 옮기지 않을 때도 `'`를 `&apos;`로 다시 쓰던 것, 표의 정렬 열을 지운 뒤 빈 `sortState`가 남던 것, 연달아 오는 행 속성 기록을 하나씩 써서 3,000개에 몇 초 걸리던 것(결정 0133의 묶어 쓰기를 옮겼다)이다. 제품 경로로 닿지 않던 옛 동작 둘은 그대로 옮기지 않았다. 스타일시트 없이 열 서식을 주면 조용히 버리던 것(저장은 스타일시트를 만들어 주고, 계획기 함수는 거부한다)과, 관계 id를 가장 큰 번호 다음으로 고르던 도움 함수(저장은 처음부터 빈 번호를 썼다)다.
