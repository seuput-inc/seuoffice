# 0048 EPUB 엔진은 Rust 하나로 두고 TypeScript는 wasm 바인딩만 둔다

- 날짜 2026-12-15
- 상태 확정

## 맥락

`crates/epub-engine`은 이미 `packages/epub-engine`의 열기, 블록 지도, 표기, 편집, 저장, 책 번역을 옮겨 두었다. 그런데 앱과 CLI는 여전히 TypeScript 엔진을 불렀고, 그 엔진은 `jszip`, `saxes`, `parse5`를 직접 썼다. Rust 엔진은 `tools/epub-diff` 관문이 `epubCall`로 비교할 때만 돌았다. 같은 규칙을 두 언어로 지키는 셈이라 결정 0025, 0026과 Rust 우선 원칙에 맞지 않는다.

## 결정

- `@seuoffice/epub-engine`는 `office-wasm`의 `epub.*` 함수를 부르는 얇은 바인딩이다. 공개 이름과 형은 그대로 두고 `EpubBook.close()` 하나를 더한다. 규칙은 모두 `crates/epub-engine`에 있다.
- 연 책은 wasm 메모리의 핸들 표에 남는다. 엔진 하나에 동시에 64권까지 열 수 있다. 표가 가득 차거나 핸들 번호를 모두 쓰면 열기 요청에 오류를 돌려주고, 닫은 책의 번호는 다시 쓰지 않는다. 책 객체는 핸들만 들고, `close()`가 놓는다. 놓지 않은 책은 `FinalizationRegistry`가 놓는다. 놓은 핸들은 오류로 답하고 다른 책으로 답하지 않는다. 놓은 책이나 `openEpub`이 열지 않은 책을 `saveEpub`에 넘기면 `not-opened`로 거절하고, 번역 단위·목차 함수는 던진다. `apps/epub`의 책 세션은 저장 뒤 옛 책과 세션을 버릴 때의 책을 놓고, CLI는 단위를 읽은 뒤 `try/finally`로 놓는다.
- `parse5`는 호스트 단계(`@seuoffice/epub-engine/host-steps`의 `EPUB_HOST_STEPS`)로만 남는다. XML이 아닌 쪽의 HTML 나무, 문자 참조 한 개의 글, XML이 아닌 장의 글 나무다. 옛 TypeScript의 줄을 그대로 옮겼고 `@seuoffice/file-parse`도 같은 단계를 넘겨 쓴다. `jszip`과 `saxes`는 제품 코드에서 부르지 않는다. `jszip`은 시험 책을 만드는 개발 의존성으로만 남는다.
- 엔진 시작은 다른 바인딩과 같다. 화면은 첫 호출 전에 `initEpubEngine(engineUrl)`을 기다리고(`apps/epub/src/renderer/engine-init.ts`), Node는 `node` 내보내기 조건이 시작한다. Electron 메인과 CLI는 원래 공용 엔진을 시작한다.
- 모델 호출 반복은 비동기라 TypeScript에 남는다. 요청을 만들고 답을 읽어 검사하는 일은 Rust가 한다(`buildEpubTranslationRequest`, `readTranslationAnswer`).
- 바인딩으로 바뀌기 직전의 TypeScript 엔진을 `tools/epub-diff/reference`에 고정해 둔다. `tools/epub-diff` 관문과 결함 심기, `tools/fileparse-diff`의 EPUB 기준이 그 사본과 Rust를 비교한다. 결정 0025의 파일 읽기(D3)와 같은 방식이다.

## 버린 대안

- 두 엔진을 함께 두기: 규칙을 두 번 고쳐야 한다.
- 핸들 없이 부를 때마다 바이트를 넘기기: 읽기마다 zip 관문을 다시 지나고 책을 다시 연다.
- 넘긴 버퍼를 복사하지 않고 읽기(`takeOwnership`의 옛 뜻): wasm은 자기 메모리 밖의 버퍼를 가리킬 수 없다.
- HTML 읽기를 지금 Rust 파서로 옮기기: XML이 아닌 쪽의 나무가 달라진다. `parse5`와 같은 결과를 내는 Rust 파서가 생기면 다시 본다.
- `tools/epub-diff`를 지우기: Rust EPUB 엔진의 비교 관문과 결함 심기를 잃는다.

## 결과

- `packages/epub-engine/src`가 5,878줄에서 2,420줄로 줄었다. `package.ts`, `toc.ts`, `xml.ts`, `translate/output-markup.ts`를 지웠고, 나머지는 바인딩과 형, 문서 주석이다. `office-wasm`에 `epub_api*.rs` 1,557줄을 더했다.
- 저장과 번역본의 deflate가 pako에서 Rust(zlib-rs)로 바뀌어 압축 바이트가 다르다. zip 레코드의 순서·이름·방식·날짜·CRC·크기·덧붙임 필드·속성과 풀어낸 내용은 같다. 결과 책을 바이트 해시로 고정하던 시험은 레코드와 내용의 해시로 고정한다.
- `takeOwnership`은 받기만 한다. 엔진이 늘 자기 사본을 두므로 메인 프로세스는 책 한 권을 JS 버퍼와 wasm 메모리에 두 벌 둔다. 책 세션은 문서 해시와 번역본 만들기 때문에 바이트를 계속 든다.
- 짝 없는 대리 코드(lone surrogate)가 든 글은 wasm 경계를 지나며 U+FFFD가 된다. 기존 시험에는 그런 입력이 없다.
- 교체 전에 기존 시험이 부르는 모든 호출을 옛 TypeScript와 wasm 양쪽에 건네 비교했다. 반환값과 던진 오류(종류와 글)를 재귀적으로 비교하고, 책·장 지도·블록은 양쪽 객체를 짝지어 이어지는 호출에 넘겼다. 책의 `has`·`read`·`readText`·`readForRendering`과 모델 호출의 요청도 비교했다. zip 바이트는 위의 레코드와 내용으로, 관문 오류의 "cannot be inflated:" 뒤 호스트 글은 기존 관문처럼 빼고, `now`·`uuid`는 양쪽에 같은 값을 주었다.
  - `packages/epub-engine` 시험 22개 파일, 384개: 공개 함수·상수 74개를 1,777번 비교해 불일치 0건이다.
  - `apps/epub` 시험 304개: 1,085번 비교해 3건이 달랐다. 셋 다 새로 더한 `close()` 시험에서 닫은 책을 읽은 것이다. 옛 엔진에는 `close`가 없어 계속 답한다.
  - 이 결과는 시험 입력에 한정된다.
- 핸들 생명주기를 시험한다(`tests/book-lifecycle.test.ts`, `apps/epub/tests/book-session.test.ts`). 닫으면 놓고, 두 번 닫아도 다른 책을 놓지 않고, 닫은 책은 읽기·저장·번역을 거절하고, 거절된 열기와 바이트에서의 저장·번역본 만들기는 책을 남기지 않는다.
