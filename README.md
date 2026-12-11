# Rosemary Next

Windows에서 작품을 수집·검토하고 보관하는 데스크톱 앱입니다. Tauri 화면과 CLI가 Rust 코어와 SQLite 카탈로그를 공유합니다.

앱 소스와 빌드 설정은 [next/](next/)에 있습니다. Windows C++ 빌드 도구, Rust, WebView2, Node.js, pnpm이 필요합니다.

```powershell
cd next
pnpm install --frozen-lockfile
pnpm desktop:dev:ui
```

사용법, 독립 실행 파일 빌드, 카탈로그 이전 및 검증 명령은 [Rosemary Next 안내](next/README.md)를 참조하세요.
