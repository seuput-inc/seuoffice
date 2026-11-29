# 0042 Tauri 판도 기존 `seuput-inc/seuoffice` 릴리스에 직접 낸다

- 날짜: 2026-11-29
- 상태: 확정. [0039](0039-Tauri-배포-저장소.md)를 대체한다.

## 맥락

[결정 0039](0039-Tauri-배포-저장소.md)는 마지막 Electron 중간판을 기존 저장소에 두고, 첫 Tauri 판부터는 별도 공개 저장소(`seuput-inc/seuoffice-tauri-releases`)에 내는 2단계 배포를 정했다. 그러나 별도 릴리스 저장소를 새로 만들어 관리하면 배포·릴리스 노트·웹 묶음·사용자 안내가 두 저장소로 갈라지고, 첫 Tauri 판을 내기 전에 빈 외부 저장소 확보와 중간판 승격까지 거쳐야 한다.

## 결정

별도 저장소 `seuput-inc/seuoffice-tauri-releases`를 만들지 않는다. Tauri 판도 기존 `seuput-inc/seuoffice`의 GitHub 릴리스에 직접 게시하고, 설치본의 `app-update.yml`도 `owner: seuput-inc`, `repo: seuoffice`, `provider: github`을 그대로 가리킨다.

- 기존 Electron 설치본은 별도 중간 저장소 없이 기존 `seuput-inc/seuoffice` 릴리스 피드에서 Tauri 판을 바로 받는다.
- [결정 0013](0013-제품-이름과-업데이트-채널.md)의 일반(`latest`)·안정(`stable`) 채널 구분, 파일 이름 규칙, 미리보기 게시 뒤 안정 승격 절차는 그대로 유지한다.
- `AGENTS.md` 경계 6에 따라 옛 주소 `SeuPut0705/seuoffice`에 저장소나 포크를 만들지 않고 GitHub 리다이렉트 호환을 유지한다.

## 버린 대안

- **별도 저장소(`seuput-inc/seuoffice-tauri-releases`) 유지([0039](0039-Tauri-배포-저장소.md)).** 저장소와 릴리스 피드가 둘로 나뉘어 운영과 사용자 다운로드 경로가 복잡해지고, 첫 Tauri 전환이 외부 저장소 생성에 막힌다.

## 결과

- G5 묶음(`crates/shell/bundle/release-feed.mjs`, `.github/workflows/seuoffice-rust-bundle.yml`)과 G6 검증 도구는 외부 별도 저장소 없이 `seuput-inc/seuoffice`를 직접 대상으로 동작한다.
- macOS 구판 Electron에서 Tauri로 바로 넘어가는 첫 교체에는 구판의 교체 스크립트가 쓰이므로, 첫 교체 전 G6 검증과 릴리스 노트로 이를 확인·안내한다. Tauri 판이 깔린 뒤 다음 업데이트부터는 새 복귀 처리가 적용된다.
- 공유 설정 파일(`apps/shell/update-repository.json`)과 이를 읽는 `apps/shell/`·`crates/main-core/src/shell/updater.rs`·안내 문서도 `seuput-inc/seuoffice`로 함께 맞춘다.
