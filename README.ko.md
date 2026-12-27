# drylite

**SQLite에서 SQL 한 줄로 몇 개의 행이 바뀔지 미리 확인하세요.** drylite는 원본을 읽기 전용으로 열어 메모리에 복사하고, 복사본에서 SQL을 실행합니다. 직접 바뀐 행과 트리거·외래 키로 바뀐 행을 구분해 보여 주는 Rust 명령줄 도구입니다.

[v0.1.0 다운로드](https://github.com/ChangkeunJ/drylite/releases/tag/v0.1.0) · [설치 없이 볼 수 있는 HTML 데모](https://github.com/ChangkeunJ/drylite/releases/download/v0.1.0/drylite-demo.html) · [English](README.md) · [MIT](LICENSE)

```sh
drylite --demo
```

**워크스페이스 하나를 지우면 행 쓰기가 36번 발생합니다.** 예제에서는 프로젝트 3개, 배포 기록 24개, 멤버십 5개가 연쇄 삭제됩니다. 청구서 2개의 워크스페이스 ID가 `NULL`로 바뀌고, 트리거가 감사 기록 1개를 추가합니다.

[![워크스페이스 삭제 시 직접 변경 1건과 간접 변경 35건을 보여 주는 drylite 보고서](docs/preview.png)](https://github.com/ChangkeunJ/drylite/releases/download/v0.1.0/drylite-demo.html)

SQLite의 [`changes()`](https://sqlite.org/c3ref/changes.html)는 이 예제에서 1을 반환합니다. drylite는 [SQLite의 행 변경 직전 훅](https://sqlite.org/c3ref/preupdate_blobwrite.html)을 사용해 나머지 35건이 어느 테이블에서 발생했는지 보여 줍니다.

## 설치

운영체제에 맞는 파일을 받아 압축을 풉니다. 실행 파일이 있는 폴더에서 `./drylite --demo`를 실행하세요. Windows PowerShell에서는 `.\drylite.exe --demo`를 사용합니다. SQLite는 실행 파일에 포함돼 있습니다.

| 운영체제 | x86-64 | ARM64 |
| --- | --- | --- |
| Linux | [정적 빌드](https://github.com/ChangkeunJ/drylite/releases/download/v0.1.0/drylite-v0.1.0-linux-x86_64.tar.gz) | [정적 빌드](https://github.com/ChangkeunJ/drylite/releases/download/v0.1.0/drylite-v0.1.0-linux-aarch64.tar.gz) |
| macOS 13 이상 | [Intel](https://github.com/ChangkeunJ/drylite/releases/download/v0.1.0/drylite-v0.1.0-macos-x86_64.tar.gz) | [Apple Silicon](https://github.com/ChangkeunJ/drylite/releases/download/v0.1.0/drylite-v0.1.0-macos-aarch64.tar.gz) |
| Windows 10 이상 | [ZIP](https://github.com/ChangkeunJ/drylite/releases/download/v0.1.0/drylite-v0.1.0-windows-x86_64.zip) | — |

[SHA-256 체크섬](https://github.com/ChangkeunJ/drylite/releases/download/v0.1.0/SHA256SUMS) · macOS와 Windows 파일에는 배포자 인증서가 없습니다. macOS 파일은 교차 컴파일했으며 실제 Mac에서 실행 검증을 거치지 않았습니다.

직접 빌드하려면 Rust 1.89 이상, C 컴파일러, Clang과 libclang 개발 파일이 필요합니다. Ubuntu에서는 `build-essential clang libclang-dev` 패키지를 사용합니다.

```sh
cargo install --locked --git https://github.com/ChangkeunJ/drylite --tag v0.1.0
```

## 사용 예시

```sh
# 내장 예제로 오프라인에서 열 수 있는 보고서 만들기
drylite --demo --sample 3 --format html > preview.html

# 기존 DB에서 한 문장 또는 SQL 파일 미리 보기
drylite app.db 'DELETE FROM workspaces WHERE id = 7'
drylite app.db -f cleanup.sql --format json > preview.json
echo 'UPDATE invoices SET cents = 0 WHERE id = 901' | drylite app.db --sample 1
```

출력은 항상 **새 파일**로 보내세요. 셸은 프로그램을 시작하기 전에 `>` 뒤에 적힌 기존 파일의 내용을 지웁니다.

저장소를 내려받았다면 `demo.db`가 없는 상태에서 `sqlite3 demo.db < examples/workspaces.sql`을 실행하세요. 이어서 `drylite demo.db -f examples/remove.sql`을 실행하고, `--no-foreign-keys`를 추가했을 때 어떤 변경이 남는지 비교할 수 있습니다.

## CI에서 변경 범위 제한하기

```sh
drylite app.db -f cleanup.sql --max-writes 100 --deny-table invoices --fail-on indirect
```

| 옵션 | 종료 코드 1이 되는 조건 |
| --- | --- |
| `--max-writes N` | 직접·간접 변경의 합이 N을 초과함 |
| `--deny-table NAME` | 해당 테이블에 쓰기가 발생함. 여러 번 지정할 수 있고 영문 대소문자를 구분하지 않음 |
| `--fail-on indirect,delete` | 나열한 조건 중 하나라도 발생함. `indirect`, `insert`, `update`, `delete` 지원 |

종료 코드 **0**은 통과, **1**은 규칙 위반입니다. 둘 다 전체 보고서를 출력합니다. 입력 또는 실행 오류는 **2**를 반환하며 부분 보고서를 출력하지 않습니다. GitHub Actions 작업 요약에는 `--format markdown`을 사용하세요.

## 수치 읽기

- 깊이 0은 SQL이 직접 수행한 쓰기입니다. 트리거나 외래 키 동작이 중첩될 때마다 깊이가 1씩 늘어납니다. SQLite는 어느 트리거가 원인인지 이름까지 알려 주지는 않습니다.
- 같은 행을 두 번 갱신하면 2건입니다. 이전과 같은 값으로 갱신해도 쓰기로 집계될 수 있고, `REPLACE` 한 번이 삭제와 삽입으로 집계될 수 있습니다.
- JSON 보고서의 `version`은 1입니다. `summary`는 전체 집계, `groups`는 문장 번호·깊이·테이블·동작별 집계, `violations`는 위반 목록입니다. 문장 번호는 1부터 시작하며 쓰기가 없는 문장은 그룹을 만들지 않습니다.
- 행 값은 기본적으로 생략합니다. `--sample N`은 그룹마다 처음 N건을 최대 10건까지 표시합니다. 갱신에는 기존 기본 키가 있으면 함께 표시하며 변경된 저장 열을 보여 줍니다. 표본마다 셀은 최대 16개, 텍스트는 80자까지 표시하고 BLOB은 길이만 기록합니다. JSON 표본에서 SQL의 NULL은 문자열 `"NULL"`이며, 변경 전이나 후의 값 자체가 없는 쪽은 JSON `null`입니다.

## 동작 범위와 주의 사항

읽기 트랜잭션을 고정하고 [SQLite 백업 API](https://sqlite.org/backup.html)로 WAL에 커밋된 변경까지 복사한 다음 원본을 닫습니다. 이때 SQLite가 읽기 잠금을 사용하거나 WAL 관련 보조 파일에 접근할 수 있습니다. 복사본에서 전체 스크립트를 한 트랜잭션으로 실행하고 커밋 시 지연된 제약 조건까지 검사한 뒤 복사본을 버립니다. 원본에 적용하는 명령은 없습니다.

`INSERT`, `UPDATE`, `DELETE`, `REPLACE`, CTE, UPSERT, `RETURNING`을 지원합니다. 매개변수에는 실제 값을 넣어야 합니다. 스키마 변경, 트랜잭션 제어, PRAGMA, 외부 DB 연결, 가상 테이블과 섀도 테이블 쓰기는 지원하지 않습니다. 앱 전용 함수·확장 모듈·사용자 정의 정렬 규칙도 사용할 수 없습니다.

외래 키 검사는 기본적으로 켜져 있고 재귀 트리거는 꺼져 있습니다. 앱과 맞추려면 `--no-foreign-keys`나 `--recursive-triggers`를 사용하세요. 동시 변경, SQLite 버전, 연결 상태, 시간과 난수에 따라 실제 실행 결과가 달라질 수 있습니다.

DB 이미지 크기 제한은 기본 256 MiB(`--max-mib`), SQL 입력은 UTF-8 최대 4 MiB입니다. SQL 실행 시간은 기본 10초(`--timeout-ms`)로 주기적으로 검사합니다. 총 메모리 사용량까지 제한되지는 않습니다. 신뢰하는 DB와 SQL만 사용하고 보고서나 오류를 공유하기 전에 테이블 이름과 표본을 확인하세요.

[MIT 라이선스](LICENSE) © 2026 ChangkeunJ
