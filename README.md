# HEVC 플레이어 V1.0

Windows 10·11 64비트에서 동영상을 재생하고 컷 편집할 수 있습니다. HEVC 재생 코덱은 플레이어에 포함되어 있습니다.

[V1.0 설치 파일 다운로드](https://github.com/hois56/HEVC-Player/releases/download/v1.0/HEVCPlayer-Setup-1.0-x64.exe) · [무설치 ZIP 다운로드](https://github.com/hois56/HEVC-Player/releases/download/v1.0/HEVCPlayer-1.0-x64.zip)

`HEVCPlayer-Setup-1.0-x64.exe`로 설치한 뒤 시작 메뉴에서 **HEVC 플레이어**를 여세요. 설치 마지막 화면에서 **기본 동영상 앱으로 설정 (설정 열기)**을 선택하면 Windows 기본 앱 설정이 열립니다. 무설치판은 `HEVCPlayer-1.0-x64.zip`의 압축을 풀고 `HEVCPlayer.exe`를 실행하세요.

**파일 열기** 또는 파일 드롭으로 영상을 재생합니다. Space로 재생·일시정지, F11로 전체화면을 전환합니다. 영상 위 휠은 음량을 5%씩 조절합니다. 하단 속도와 이동 값은 클릭해서 입력하거나 휠로 0.1씩 조절할 수 있습니다. 좌우 화살표는 기본 5초, Ctrl과 함께 누르면 1초씩 이동합니다.

**컷 편집**에서 눈금이나 영상 띠를 클릭하면 그 위치에 재생선이 놓입니다. 좌우로 끌면 재생선과 미리보기가 함께 이동합니다. 두 프레임 사이를 클릭해도 Space를 누르면 재생선이 가리키는 시각부터 타임라인 순서대로 재생합니다. 다시 누르면 현재 장면에서 멈추고, 한 번 더 누르면 그 자리에서 이어집니다.

프레임 시각은 백그라운드에서 읽습니다. 분석 중에도 재생과 탐색이 가능하고, 분석이 끝나면 좌우 화살표로 한 프레임씩 이동하거나 I/O로 선택 클립의 시작·끝을 정할 수 있습니다. 일부 영상은 프레임 시각을 확인하기 위해 전체 디코딩이 필요합니다.

클립 가장자리를 끌어 길이를 조절하고, 클립 하단의 이름을 끌어 순서를 바꿉니다. **분할** 또는 S를 누르면 재생선에 가장 가까운 클립 내부의 프레임 경계에서 나뉩니다. 기존 경계에서는 추가 분할이 비활성화됩니다. Delete로 삭제, Ctrl+D로 복제합니다. Ctrl+Z/Y는 실행 취소·다시 실행입니다. 타임라인의 +/− 또는 Ctrl+휠로 확대하면 해당 시간대의 프레임을 새로 읽습니다. **내보내기**로 현재 편집을 H.264/AAC MP4로 저장합니다.

## 빌드와 검증

Windows x64에서 Rust 도구 체인과 Windows 리소스 컴파일러가 필요합니다. MSVC 도구 체인은 Visual Studio의 x64 개발자 PowerShell에서 빌드할 수 있습니다.

저장소를 처음 복제했다면 위의 V1.0 무설치 ZIP을 풀고, 그 안의 `HEVCPlayer/libvlc`와 `HEVCPlayer/ffmpeg` 폴더를 프로젝트 루트의 `runtime` 아래에 복사하세요. 복사 후 `runtime/libvlc/win-x64/libvlc.dll`과 `runtime/ffmpeg/ffmpeg.exe`가 있어야 합니다. 이후 다음 명령을 프로젝트 루트에서 실행하세요.

- `./build.ps1 -Zip`으로 실행 파일과 휴대용 ZIP을 만듭니다.
- `./verify.ps1`은 테스트 영상을 준비하고 재생·편집·내보내기를 검증합니다.
- `./build-installer.ps1`으로 설치 파일을 만듭니다. 실행 파일을 이미 빌드했다면 `-SkipPublish`를 사용할 수 있습니다.
- `./verify-installer.ps1 -Isolated`로 별도 테스트 설치의 재생, 파일 연결 등록, 제거를 검증합니다.

배포 파일과 SHA-256 체크섬은 `artifacts`에 생성됩니다. 빌드 중간 파일은 `target`, 설치 검사 결과는 `test-results`에 생성됩니다.
