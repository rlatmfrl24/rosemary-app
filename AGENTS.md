# AGENTS.md

## 프로젝트 구성

- Windows 데스크톱 앱의 소스와 명령은 `next/`에 있다.
- `next/crates/core`는 카탈로그와 수집·비교·보관 로직을 담당한다. `next/crates/cli`와 `next/src-tauri`는 같은 Rust 코어를 호출한다.
- `next/src`는 React, Astryx, Tailwind를 사용한다. Tauri 명령 호출과 응답 타입은 기존 `next/src/lib` 패턴을 따른다.
- 파일 및 OS 작업은 Rust에서 처리한다. Tauri 명령을 변경할 때는 발신 창·URL과 입력 검증, 응답 타입, 한국어 오류 처리를 함께 확인한다. 파일·셸·SQL 범용 권한을 화면에 부여하지 않는다.
- 사용자 문구는 한국어로 작성한다. 새 화면은 기존 컴포넌트, 키보드 탐색, 포커스 처리와 접근성 패턴을 따른다.

## 개발과 검사

```powershell
cd next
pnpm install --frozen-lockfile
pnpm check
pnpm typecheck
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
pnpm test
pnpm smoke:desktop
```

- 화면을 띄우지 않는 개발은 `pnpm desktop:dev`를 사용한다. 실제 창을 띄우는 `pnpm desktop:dev:ui`는 사용자가 화면 표시를 요청한 경우에 사용한다.
- 신작 검토는 전체 검수에서 시작한다. Del은 목록에서 숨기고, Shift+Del은 확인 뒤 영구삭제한다. 나머지 단계의 파일 이동·정리는 최종 승인 계획에 따라 실행한다.
- 작업 중 생성되는 `dist/`, `target/`과 `node_modules/`는 소스 변경에 포함하지 않는다. 빌드와 독립 실행 파일 생성은 [개발 안내](next/README.md#개발)를 따른다.

## 데스크톱 검증 자료

- 데스크톱 검증은 `pnpm smoke:desktop` 또는 WebView2 테스트 드라이버로 실제 Tauri 창을 숨겨 실행한다.
- 테스트용 카탈로그, 압축 파일과 WebView 프로필은 해당 실행의 `next/.verification/<실행 폴더>/scratch/`에 둔다. 로그와 결과는 `scratch/` 밖에 저장한다. 프로세스 종료 뒤 해당 실행의 임시 사본을 정리한다.

## 브랜치와 버전

- 장기 브랜치는 `master`다. 원격 상태와 열린 PR을 확인하고 최신 `origin/master`에서 `codex/<task-slug>`로 분기한다.
- 한 브랜치에 한 작업을 담고 검증 후 승인된 PR을 squash merge한다. 병합을 확인한 작업 브랜치는 로컬·원격에서 정리한다.
- 사용자가 승인한 범위에서 커밋, push, PR 생성, 병합을 진행한다. 사용자의 미커밋 변경을 보존하며 `master` 직접 커밋과 force push는 명시적으로 승인된 저장소 관리 작업에 한한다.
- 버전은 `x.y.z`를 사용한다. 수정·보완은 기본적으로 패치이며, 의미 있는 사용성 개선은 마이너, 릴리스 단위의 큰 워크플로 변경은 메이저를 검토한다. 이미 같은 작업 묶음에서 올린 버전은 유지한다. 버전 변경 여부와 이유를 보고한다.
