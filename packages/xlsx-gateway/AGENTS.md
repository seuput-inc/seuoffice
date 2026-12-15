# xlsx-gateway

## 맡은 범위

xlsx 파일에 대한 쓰기 관문과 통합 문서 도메인 로직을 맡는다.

- `src/gateway/`: 저장의 자바스크립트 쪽 경계, 조립과 원자적 쓰기, CSV·HTML 표의 입력과 진행 상태 처리. 파일 파트 읽기는 `gateway-wasm.ts`를 통해 Rust `crates/xlsx-save-planner`를 부른다. 편집 내용을 zip 항목 단위의 변경 계획(`MutationPlan`)으로 바꾸는 계획기 자체(셀 값과 수식, 행·열 삽입·삭제와 그에 따른 참조 이동, 시트 추가·삭제·이름 변경, 스타일, 조건부 서식, 유효성 검사, 표, 피벗, 차트·도형·그림, 메모, 하이퍼링크, 보호, 페이지 설정)는 Rust `crates/xlsx-save-planner`이고, 데스크톱 셸과 같은 코드를 wasm 엔진으로 부른다(결정 0044).
- `src/domain/`: AI와 명령줄 도구가 쓰는 통합 문서 명령 언어(`workbook-dsl`)와 그 실행 모델, 차트 추천, 수식 참조 이동. 피벗 정의 읽기와 계산, CSV·HTML 표 파싱, 통합 문서 명령 실행과 차트 추천·수식 이동·정렬·빠른 채우기는 Rust `crates/xlsx-pivot`이 맡고 `pivot-*.ts`는 그 얇은 어댑터, `pivot-wasm.ts`는 JSON 경계다(결정 0046). 렌더러는 시작할 때 `setPivotEngineHost`와 `setGatewayHost`로 `sheet-ops` 반응기를 등록하고, 나머지 호스트는 wasm 엔진을 쓴다.
- `src/shared/`: 렌더러와 함께 쓰는 편집 스키마(zod)와 격자 한계.

Sheets 앱(메인과 렌더러)과 명령줄 도구(`packages/cli`)가 쓴다.

## 맡지 않는 것 (경계)

- 통합 문서를 읽어 격자에 올리는 일과 큰 파일의 zip 재조립은 Rust 사이드카(`apps/sheets/native/xlsx-engine`)가 한다. 이 패키지는 사이드카를 띄우지 않고 `ArchiveClient` 인터페이스로만 만난다. 테스트는 그 자리에 대역을 끼운다.
- 격자 UI, 수식 계산 엔진(Univer), IPC, 저장 시점 결정은 `apps/sheets`다. 이 패키지는 Univer와 Electron을 import하지 않는다.
- AI 도구 정의와 모델 호출은 `apps/sheets`와 `packages/agent-core`다. 여기 있는 것은 명령 스키마와 그 실행 규칙까지다.
- 첨부용 평문 추출은 `packages/file-parse`다. PDF에서 새 통합 문서를 만드는 일은 `packages/pdf2docx`가 이 패키지 없이 직접 한다.
- 압축 폭탄 판정의 구현은 `packages/zip-gate`다.

## 항상 지켜야 하는 것

- 계획에 없는 항목은 바이트가 바뀌면 안 된다. 저장 뒤에 `assertOnlyTouchedEntriesChanged`(메모리 경로)나 `assertManifestPreserved`(사이드카 경로)가 항목별 해시·CRC를 전후로 비교하고, 뜻하지 않은 수정·삭제·생성이 하나라도 있으면 저장을 중단한다. 새 패치 단계는 고친 항목을 `touchedEntries`에, 만든 항목을 `addedEntries`에, 지운 항목을 `removedEntries`에 빠짐없이 올린다.
- 패치는 XML 문자열에 대한 좁은 치환이다. 파트를 파싱해 통째로 다시 쓰지 않는다. 손대지 않은 셀과 행의 바이트가 남아야 한다.
- 이해하지 못하는 구조 위에서는 추측해서 쓰지 않고 거부한다. x14 확장 조건부 서식, 새 피벗과 시트 관리 변경의 동시 저장이 그런 경우다. 반쯤 맞는 파일을 쓰느니 저장을 실패시킨다. x14 확장 유효성 검사는 읽고 쓴다(Rust `validation.rs`). 다른 시트를 가리키는 수식이 든 규칙만 x14 묶음에 쓰고, 나머지는 예전 구역에 그대로 둔다.
- 오류 문구는 계약의 일부다. Sheets 렌더러가 부분 문자열로 찾아 번역한다(`apps/sheets/src/renderer/save-actions.ts`의 `SAVE_ERROR_PATTERNS`). 문구를 다듬으면 그 표와 함께 고친다. 표에 없는 문구는 영어 그대로 사용자에게 보인다.
- 열 때의 한도는 docx·pptx보다 좁다. 항목 10,000개, 파트당 256 MiB, 합계 256 MiB(`XLSX_ZIP_LIMITS`)다. `loadSafeZip`은 파트를 실제로 풀어 보는 검사 → CRC32 검증을 켠 로드 → 항목 이름 정규화 순으로 돈다. 루트를 벗어나는 `..`과 NUL이 든 이름은 거부하고, 역슬래시·맨 앞 `/`·빈 마디는 접는다.
- 사이드카 경로에서 한 항목을 메모리에 올려 고칠 수 있는 크기는 500 MiB(`MAX_PATCH_ENTRY_BYTES`)다. 더 큰 항목은 보존은 되지만 고칠 수 없다. V8의 문자열 최대 길이보다 일부러 작게 잡은 값이다.
- 셀 주소는 격자 범위(1,048,576행 × 16,384열) 안이어야 한다. 범위를 넘는 주소는 쓰기에 성공한 것처럼 보이고 다시 열면 값이 없다. 주소 문자열로 정규식을 만들기 전에 `isGridCellAddress`로 거른다.
- 사용자 파일을 제자리에서 고치지 않는다. 같은 폴더의 임시 파일에 쓰고 바꿔치기한다. Windows에서는 백신·색인·동기화 프로그램이 잠깐 잡고 있으면 rename이 EPERM/EACCES/EBUSY로 실패하므로 재시도하고, 그래도 안 되면 대상을 백업한 뒤 덮어쓰고 도중에 실패하면 복원한다. fsync가 거부되는 것은 저장 실패로 치지 않는다.
- 저장 전에 원본이 그사이 바뀌지 않았는지 확인한다. `mutateXlsxFile`은 파일 전체의 SHA-256, `applyPlanToXlsx`는 셀마다의 이전 값, 사이드카 경로는 계획 전후의 매니페스트를 본다.
- 엔진 동작은 원본(GenOffice)의 수정이 병합될 때만 바뀐다. 예외는 사람이 정해 아래 "원본과 다른 점"에 적은 수정뿐이다. 파일 이동, 재포맷, 이름 변경을 하지 않는다.

## 이 모듈의 방식

- 계획기는 Rust 하나다(결정 0044). `planCellEditsToXlsx`는 서명만 TypeScript이고 본문은 `gateway/xlsx-save-engine.ts`의 `planWorkbookSave`가 wasm 엔진(`crates/office-wasm`의 `xlsxSave.plan`)에 넘긴다. 계획 규칙을 바꾸거나 결함을 고칠 때는 `crates/xlsx-save-planner`를 고친다. TypeScript에 같은 규칙을 다시 쓰지 않는다. TypeScript에 남는 것은 `EntrySource` 읽기와 그 답의 기억, 엔진이 묻는 지역 시간의 달, 엔진의 거부를 호출자가 아는 오류 형식으로 바꾸는 표(`gateway/xlsx-save-errors.ts`), 조립과 쓰기다.
- 엔진은 비동기 읽기를 기다릴 수 없다. 읽기 콜백(칸 1)은 이미 가져온 것만 답하고, 없는 것은 모아 `{ need }`로 돌려준다. 경계가 그것을 가져와 다시 부르고, 빠진 것 없이 끝난 회차가 계획이다. 보통 두 번 돈다. 저장 전에 호스트가 엔진을 시작해야 한다(Electron 메인과 CLI의 `engine-init.ts`, 웹 `apps/sheets/src/web/xlsx-save.ts`, 기록 렌더러 `byte-engine.mjs`). 시작하지 않았으면 저장이 실패한다.
- 엔진의 거부는 단계 이름과 문구로 온다. 문구는 예전 TypeScript가 던지던 그대로라 `SAVE_ERROR_PATTERNS`가 그대로 먹는다. 오류 클래스는 `xlsx-save-errors.ts`가 문구 패턴으로 고르고, 같은 문구를 여러 클래스가 쓰면 단계로 가른다. 새 거부 문구를 Rust에 더하면 이 표에도 더한다. `EntrySource`가 던진 오류는 그 오류 그대로 다시 던진다.
- 계획과 조립이 나뉘어 있다. `planCellEditsToXlsx(EntrySource, …)`는 항목을 어떻게 읽는지 모르는 채로 `MutationPlan`을 만든다. 조립은 둘 중 하나다. `assembleWithJsZip`은 메모리에서 모든 항목을 다시 압축하므로 전체 크기 한도에 묶인다. `saveWorkbookViaSidecar`는 고친 항목만 임시 파일로 넘기고 나머지는 사이드카가 압축된 바이트 그대로 복사한다. 큰 파일은 이 경로로 간다.
- 계획 단계들은 `PackageEditor`를 통해 읽는다. 원본 위에 대기 중인 수정을 덧씌운 뷰라서 뒤 단계가 앞 단계의 결과를 본다. 원본 `EntrySource`를 직접 읽으면 앞선 수정을 잃는다.
- 사이드카 원본에서 500 MiB를 넘는 항목은 읽을 수 없다. 그런 항목을 고쳐야 하는 단계는 `canPatch`로 먼저 묻고, 건너뛰어도 되는지는 `containsText`로 참조 여부를 확인한 뒤 정한다. 참조가 있으면 실패시킨다.
- 일부 생성기는 spreadsheetml 이름공간에 접두사를 붙인다(`<x:workbook>`). 접두사 없는 요소 패턴이 먹도록 읽을 때 `normalizeOoxmlPartPrefix`로 벗긴다. 계획이 다시 쓰는 파트만 파일에 닿으므로 손대지 않은 항목은 원래 바이트다.
- Excel 2007 이후에 생긴 함수는 파일 안에서 `_xlfn.`(일부 동적 배열 함수는 `_xlfn._xlws.`) 표지를 달고 저장된다. 사이드카가 읽을 때 떼어 내므로, 수식을 시트 XML로 쓸 때 다시 붙인다. 빠지면 Excel이 `#NAME?`로 고친다.
- 행·열을 밀 때는 같은 묶음 안에서 그 시트에 걸린 도형 앵커, 표 범위, VML 앵커, 차트 참조, 다른 시트의 수식, 정의된 이름도 함께 민다.
- 숨김 표시는 구조 연산과 함께 원본 파일 좌표·원본 시트 이름으로 이동한 뒤 출력 시트 이름으로 바꾼다. 같은 저장의 이름 변경·이름 맞바꿈으로 연산 대상을 다시 찾지 않는다. 공동 편집 저장도 기초 파일 표시와 구조 일지를 함께 넘긴다.
- CSV 가져오기는 값만 옮긴다. 숫자처럼 보이는 칸만 숫자가 되고 앞자리 0은 살며, 수식처럼 보이는 글자는 수식이 아니라 글자로 남는다. 예외는 `="0123"`처럼 따옴표 글 하나뿐인 칸이다: 시스템이 앞자리 0과 긴 번호를 지키려고 쓰는 꼴이라 Excel은 열 때 계산해 그 글을 보여 주므로, 계산 없이 그 글(글자 칸)로 옮긴다(`quotedTextFormula`, CSV와 HTML 표 가져오기 모두). Excel은 CSV를 시스템의 옛 문자셋으로 쓰므로, UTF-8로 읽히지 않으면 후보 문자셋(gb18030, shift_jis, big5, euc-kr, windows-1252)을 점수로 고른다.
- HTML 표 가져오기(`gateway/html-import.ts`)도 값만 옮긴다. 웹 시스템이 `.xls` 이름으로 내려 주는 HTML 표를 사이드카 앞에서 읽으며, `colspan`·`rowspan`은 병합으로, `<br>`은 줄바꿈으로 남기고 `<x:Name>`이 있으면 시트 이름으로 쓴다. 스크립트·스타일은 읽지 않고, 숫자로 확정되는 칸만 숫자가 된다. 파일 내용을 보고 HTML인지 판단하는 일과 읽기 크기 한도는 `apps/sheets`의 `legacy-import.ts`가 맡는다.
- 진입점 묶음 파일이 없다. `exports`가 `./*`를 `./src/*.ts`로 풀어서 `@seuoffice/xlsx-gateway/gateway/xlsx-gateway`처럼 파일 경로로 import한다. 렌더러가 `domain/`·`shared/`와 `gateway/`의 일부 파일을 골라 가져가므로, `node:*` import는 지금처럼 `gateway/xlsx-gateway.ts`와 `gateway/xlsx-package-io.ts`에만 둔다.
- 이 패키지만 문서 주석을 `///`로 쓰고, 저장소 공통 설정을 상속하지 않는 자체 `tsconfig.json`(`noUncheckedIndexedAccess`, `exactOptionalPropertyTypes`)을 쓴다. 주변 방식을 따른다.
- 명령 언어의 범위 연산은 2,000칸(`MAX_EXPANDED_CELL_OPS`)까지만 셀 단위로 펼치고, 그보다 크면 범위 연산 그대로 넘긴다. 범위 연산의 상한은 200,000칸이다.

## 원본과 다른 점

원본의 개선을 받아온 뒤 아래 시험이 모두 통과해야 한다. 충돌을 풀 때 이 동작이 사라지지 않게 한다. 원본이 같은 수정을 받아들였으면 그 항목을 지운다.

- **`styles.xml`의 호환 블록(결정 0112).** 한셀은 서식 항목을 `mc:AlternateContent`로 감싸고 `xmlns:hs`를 `mc:Choice`에만 둔다. 구역의 직계 자식(일반 항목이나 블록 하나)을 한 칸으로 세고, 블록은 바이트 그대로 다시 쓴다. 번호를 읽을 때와 새 서식의 바탕을 찾을 때만 Fallback(없으면 첫 Choice)으로 푼다. 엔진의 `mc_children`과 같은 규칙이다. 구역 시작 태그는 `count`만 고친다. 읽기 전용 `xlsx-style-read.ts`와 `dateStyleIndexes`도 같은 칸 규칙을 쓴다. 쓰기는 Rust `style_entries.rs`·`styles.rs`, 읽기는 `gateway/xlsx-style-entries.ts`. 시험 `tests/style-alternate-content.test.ts`, `apps/sheets/tests/xlsx-hancom-styles-reopen.test.ts`.
- **구조 변경을 묶어 쓰기(결정 0133).** 계획기는 연달아 오는 행 속성 기록(높이·숨기기·윤곽)을 한 번에 쓴다(Rust `structure.rs`의 `apply_row_attribute_run`). 기록마다 시트 전체를 다시 쓰면 수천 개에서 몇 초 걸린다. 결과 바이트는 하나씩 쓸 때(`apply_row_attributes`)와 같고, 파일의 행 번호가 오름차순이 아니면 하나씩 쓴다. 병합 넣기·풀기는 아직 하나씩 쓴다(옛 TypeScript는 묶었다). 하나씩 쓰는 규칙을 고치면 묶어 쓰는 쪽도 함께 고친다. 시험 `tests/structural-op-runs.test.ts`와 Rust `a_run_of_row_attribute_ops_writes_what_they_write_one_at_a_time`.
- **숨김 표시의 구조 연산은 원본 시트 이름으로 찾는다.** 이름 변경을 먼저 적용해 연산을 찾으면 같은 저장의 행·열 이동이 빠지고, 다음 열기에서 가린 값이 AI에 드러난다. 이름 변경과 구조 연산을 함께 저장해도 표시가 값을 따라간다. `gateway/xlsx-redaction.ts`. 시험: `tests/xlsx-redaction.test.ts`, `apps/sheets/tests/collab-redaction-save.test.ts`.
- **복제한 시트는 원본 시트의 숨김 표시를 가져간다.** `additions`의 `sourceSheetName`이 있으면 원본의 표시를 새 이름으로 복사한다. 원본은 파일에 있던 이름으로 찾으므로 같은 저장에서 원본의 이름을 바꾸거나 원본을 지워도 복사된다. 좌표는 원본의 파일 좌표에 복제본 이름으로 온 구조 연산만 적용한다(원본에 온 연산은 복제 뒤의 일이다). 표시 없이 복제되면 가린 값이 새 시트에서 AI와 파일 읽기에 드러난다. `gateway/xlsx-redaction.ts`의 `rekeyRedactionStates`. 시험: `tests/redaction-save.test.ts`, `packages/file-parse/tests/redaction.test.ts`.
- **표시를 모르는 저장도 표시를 옮긴다.** `redactionStates`가 null이어도 저장이 행·열을 밀거나 시트의 이름·목록·순서를 바꾸면, 게이트웨이가 패키지의 기록(부분, 없거나 깨졌으면 정의된 이름 사본)을 `PackageEditor`로 직접 읽어 호출자가 넘긴 것과 똑같이 옮긴다. 두 기록 모두 읽을 수 없으면 저장을 거부한다(문구 `cells hidden from AI cannot be read`, `SAVE_ERROR_PATTERNS`에 있다). 셀 값·크기·서식만 바꾸는 null 저장은 기록을 읽지도 쓰지도 않아 부분이 바이트 그대로 남는다. `applyPlanToXlsx`의 시트 이름 변경도 같은 규칙이다. 호출자가 표시를 몰라서 표시가 값과 어긋나는 길을 다시 만들지 않는다. `gateway/xlsx-redaction.ts`의 `saveMovesRedactions`·`recordedRedactionStates`. 시험: `tests/redaction-save.test.ts`, `packages/file-parse/tests/redaction.test.ts`, `apps/sheets/tests/save-error-hidden-cells.test.ts`.
- **가린 셀을 읽는 수식의 판정은 `gateway/formula-reads.ts` 한 곳이다.** 시트 편집기의 AI 색인과 `file-parse`의 `xlsxToText`가 같은 함수(`cellsDerivedFromWithheld`)로 "가린 셀에서 계산된 수식 셀"을 구한다. 수식이 읽는 셀을 다 적을 수 없으면 가린다. 적을 수 없는 경우(`INDIRECT`·`OFFSET`·`GETPIVOTDATA`·`CELL`, 계산된 끝을 `:`로 이은 범위, 넘침 범위 `A1#`, 표 구조 참조, 다른 통합 문서·여러 시트(3D) 참조, 정의를 모르는 이름, 목록에 없는 함수, `LET`·`LAMBDA`의 지역 이름, 읽지 못한 글자)는 그 파일 머리 주석의 표가 기준이다. 함수 목록(`CLASSIC_FUNCTIONS`와 `future-functions.ts`)에 없는 함수는 매크로일 수 있어 가린다. 새 함수를 엔진이 지원하게 되면 목록에 넣는다(빠지면 더 가릴 뿐이다). 표시가 없는 통합 문서에서는 아무것도 가리지 않는다. 추적은 가린 셀에서 앞으로 나아가고, 비교 횟수가 `DERIVED_CHECK_BUDGET`(2천만)을 넘으면 모든 수식 셀을 가린다. 시험: `tests/formula-reads.test.ts`.
- **관계 id는 `relationshipIdOf`(`gateway/xlsx-namespace.ts`) 한 곳에서 읽는다.** 피벗 캐시의 `<worksheetSource>`에 관계 id가 있으면 원본은 다른 통합 문서의 범위다. 그 속성을 `r:id="…"` 글자로 찾지 않는다. 따옴표 종류와 `=` 둘레 공백에 상관없이 속성 하나씩 읽고, 접두사는 파트가 관계 이름공간(일반·strict)에 묶은 이름으로 가린다(`rel:id`도 관계이고 `xr:id`는 아니다). 선언이 없는 `r`과, 범위 안 어디서든 관계 이름공간에 묶인 접두사는 관계로 친다(모르면 "이 통합 문서의 자료가 아니다" 쪽이다). 놓치면 같은 이름의 이 통합 문서 시트를 원본으로 읽어 엉뚱한 자료로 새로 고치고, 가린 셀 추적이 다른 범위를 따라간다. `parsePivotDefinition`과 `file-parse`의 `pivotSourceFormula`가 같은 함수를 쓴다. 시험: `tests/pivot-external-source.test.ts`, `packages/file-parse/tests/redaction.test.ts`.

## 테스트

- `npm run test -w @seuoffice/xlsx-gateway`, 또는 패키지 폴더에서 `npx vitest run`. 타임아웃은 20초다. 테스트는 통합 문서를 코드로 만들어 쓴다. 저장 계획을 거치는 테스트는 wasm 엔진 빌드(`crates/target/wasm32-wasip1/release/office_wasm.wasm`, `npm run build:wasm`, 또는 `SEUOFFICE_WASM`)가 있어야 하고, 러너에서는 CI가 만든 것을 받는다. 사이드카 바이너리와 `npm run fixtures`는 필요 없다.
- 저장 동작은 `planCellEditsToXlsx`나 `applyCellEditsToXlsx`를 거치는 시험으로 보인다. 작은 패키지를 만들어 이름 붙은 요청 필드로 저장하고 쓴 파트를 읽는 도구가 `tests/helpers/save-harness.ts`(`book`, `save`)다. Sheets 앱의 시험도 이것을 쓴다. 계획 함수 하나만 따로 부르는 시험은 TypeScript에 두지 않는다. 저장으로 드러나지 않는 규칙은 `crates/xlsx-save-planner`의 Rust 단위 시험으로 둔다.
- 저장 경로를 건드리면 왕복으로 증명한다. 아무것도 바꾸지 않은 저장에서 손대지 않은 항목이 바이트 동일한지(`tests/csv-roundtrip.test.ts`에 그 형태가 있다), 편집한 저장에서 신고한 항목만 달라지는지를 본다.
- HTML 표 가져오기는 `tests/html-import.test.ts`가 값·병합·줄바꿈·숫자·시트 이름·charset을 덮는다. 여러 시트를 쓰는 최소 통합 문서(`xlsxBufferFromSheets`)를 고치면 CSV 가져오기 시험도 함께 본다.
- 패치 정규식을 바꾸면 생성기마다 다른 표기를 사례로 넣는다. 자기 닫힘 `<c/>`·`<row/>`, 속성 순서가 다른 요소, 접두사가 붙은 이름공간이 실제로 문제를 일으켰던 것들이다.
- 사이드카를 실제로 거치는 검증은 `apps/sheets`의 테스트 몫이다.
- Windows에서 원본 코드 그대로도 실패하는 테스트는 없다.
