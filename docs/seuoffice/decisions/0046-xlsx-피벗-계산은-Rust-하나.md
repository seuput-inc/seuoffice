# 0046 xlsx 피벗 계산은 Rust 하나로 둔다

- 날짜: 2026-12-15
- 상태: 확정

## 맥락

피벗 표의 계산(만들 때의 배치와 출력 격자, 새로 고침의 데이터 영역 재계산, 새 항목이 생겼을 때의 배치 늘리기, 슬라이서·시간 표시 막대, 레이블·값 필터, 날짜·숫자 묶음, 계산 필드 수식, 피벗 차트 자료)은 `packages/xlsx-gateway/src/domain/pivot-*.ts`의 TypeScript 약 2천 5백 줄이었다. 결정 0025·0026은 계산 코어를 Rust로 두기로 했고, 저장 계획기는 결정 0044로 먼저 옮겼다. 피벗 계산은 렌더러(슬라이서, 새로 고침, 피벗 만들기), Electron 메인(파일 피벗 정의 읽기), CLI(`add_pivot`)가 모두 부른다. 렌더러의 처리기는 동기이고, 렌더러의 wasm 엔진(`office_wasm.wasm`)은 필요할 때 늦게 시작한다.

## 결정

1. 계산은 `crates/xlsx-pivot` 하나다. 입구는 `call(fn, request) -> reply` 하나로, 요청과 답은 JSON 글이다. `fn`은 옮기기 전 TypeScript 함수의 이름 그대로다(`recomputePivotData`, `growPivotDefinition`, `applyPivotSlicer`, `buildPivotLayout`, `buildPivotChartData`, `parsePivotFormula` 등).
2. 두 호스트가 같은 crate를 부른다. 기본은 wasm 엔진(`crates/office-wasm`의 `xlsxPivot.call`)이다. Electron 메인, CLI, Node 도구와 시험은 원래 엔진을 시작하고 있다. 렌더러는 처리기가 동기이므로 같은 crate를 이미 내장해 둔 작은 반응기 `apps/sheets/native/sheet-ops`(연산 `pivot`)에 넣고, 시작할 때 `setPivotEngineHost`로 그것을 등록한다(`renderer/pivot-engine-host.ts`). 웹도 같은 렌더러 진입점을 쓴다.
3. TypeScript에 남는 것은 경계다. `domain/pivot-wasm.ts`가 인자를 JSON으로 쓰고 답을 읽고, 오류를 원래 클래스(`PivotRefreshError`, `PivotFormulaError`, `PivotLayoutError`의 `code`·`params`·문구, `RangeError`, `TypeError`)로 되돌린다. `pivot-*.ts`는 서명과 타입을 그대로 둔 얇은 어댑터다. 새 정의 객체를 짓는 일(늘린 공유 항목 붙이기, 바뀐 항목 목록 바꾸기)과 "바뀐 것이 없으면 받은 객체 그대로"라는 약속도 어댑터가 지킨다. 계산 필드의 수식 트리는 TypeScript에서 들여다보지 않는 값(`{ formula, names, text, fields }`)이 되었다. 어휘 목록(`pivot-value-modes.ts`: zod 스키마, 화면, DSL이 쓰는 집계·표시 방식 목록)과 원본 한도 상수는 TypeScript에 둔다.
4. JSON에 없는 값: 배열의 `undefined`(빈 자리 포함)는 `{"$u":1}`, NaN·무한대·-0은 `{"$num":…}`로 건넌다. 답도 같다. 속성의 `undefined`는 빠진다.
5. 지역 시간: 시간대를 적은 날짜 글(`Date.parse`가 읽는 형식)의 달은 호스트의 지역 시간으로 정한다. wasm에는 시간대가 없으므로 엔진은 모르는 순간을 `{ need: [ms…] }`로 묻고, 경계가 `new Date(ms)`의 연·월을 답해 다시 부른다(결정 0044의 지역 달 물음과 같은 방식).
6. 수식 파서는 재귀 하강을 반복으로 바꿨다. 같은 트리와 같은 오류 문구를 내면서 깊이와 상관없이 스택이 넘치지 않는다.

## 버린 대안

- **렌더러도 `office_wasm.wasm`을 동기로 부른다.** 27 MB 엔진을 렌더러 시작에 동기로 올려야 한다. `sheet-ops`는 이미 동기 반응기로 내장되어 있어 피벗 crate만 더하면 된다.
- **함수마다 wasm 내보내기를 따로 둔다.** 호스트 둘에 묶음을 두 벌 써야 한다. 이름으로 고르는 입구 하나면 두 호스트가 같은 글을 주고받는다.
- **파일 피벗 정의 파서(`gateway/xlsx-pivot.ts`)까지 함께 옮긴다.** 계산이 아니라 OOXML 읽기이고, 셸에 Rust 판이 따로 있다. 둘을 합치는 일은 따로 한다.

## 결과

- 바꾸기 전에 모든 피벗 내보내기를 Rust와 옮기기 전 TypeScript로 나란히 돌려 답(값, 오류 클래스·문구·코드, "받은 객체 그대로" 여부, 계산 필드가 값을 묻는 순서)을 비교했다. 기존 시험: 게이트웨이 피벗 시험 16개 파일 698개(호출 116번), 시트 앱의 피벗·슬라이서·시간 표시 막대 시험 63개 파일 1,014개(호출 197번, wasm 엔진과 `sheet-ops` 두 호스트로 각각. 로컬에 없는 xlsx 사이드카가 필요한 시험 하나는 이 비교에서 돌지 못했다). 무작위 시험: 임의의 격자·배치·묶음·필터·계산 필드·보고서 필터로 배치를 만들고 OOXML로 쓰고 다시 읽은 정의로 재계산·늘리기·슬라이서·시간 표시 막대·차트를 돌렸다. Node 22(CI)와 Node 26 × UTC·서울·뉴욕 × 씨앗 셋, 회당 약 7만 5천 번, 모두 1,350,112번이다.
- 불일치: Node 22에서는 0이다. Node 26에서는 `allowedByValueFilter`에 NaN 합계를 직접 넣은 159번이 다르다. 비교 함수가 NaN을 내면 결과가 정렬 알고리즘에 따라 갈리는데, V8이 판마다 짧은 배열 정렬을 바꿨다(V8 12.4는 TimSort 그대로, 14.6은 8개 미만, Electron 43의 15.0은 16개 미만을 실행 탐지 없는 이진 삽입 정렬로 한다). 그래서 TypeScript 자체가 실행 환경마다 다른 답을 냈다. Rust는 `jscompat::sort_by_number`(V8 12.4의 TimSort)를 따른다. 실제 피벗의 합계는 유한한 셀 값에서 오므로 NaN 합계는 무한대끼리 빼는 경우에만 생긴다. 재계산·배치·늘리기·슬라이서·차트 호출에서는 어느 실행 환경에서도 차이가 없었다.
- 의도한 차이: 10만 겹 괄호 수식을 TypeScript는 스택이 넘쳐 `RangeError`로 실패했고 Rust는 계산한다. 형식이 틀린 인자(타입이 막는 값, 예를 들어 `{}` 정의)는 양쪽 다 `TypeError`이지만 문구가 다르다.
- 지운 TypeScript: `pivot-engine`·`pivot-layout`·`pivot-formula`·`pivot-grouping`·`pivot-chart`·`pivot-filters`·`pivot-timeline` 2,130줄을 지우고, 어댑터 150줄과 경계 `pivot-wasm.ts` 141줄을 더했다.
- 시험: `crates/xlsx-pivot`의 단위 시험, `packages/xlsx-gateway/tests/pivot-wasm-boundary.test.ts`(빈 자리, -0·NaN·무한대, 오류 클래스와 필드, 깊은 수식, 지역 달), `apps/sheets/tests/pivot-engine-host.test.ts`(두 호스트가 같은 답을 내는지).
- 남은 일: 파일 피벗 정의 파서(`gateway/xlsx-pivot.ts`)와 단위 시험만 부르는 옛 피벗 쓰기(`gateway/xlsx-pivot-add.ts`, 결정 0044의 남은 일)는 TypeScript다.
