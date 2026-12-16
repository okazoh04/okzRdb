# CLAUDE.md

このファイルは、このリポジトリで作業する Claude Code 向けの指針です。

## プロジェクト概要

**okzRdb** — Tauri v2 + React 19 + TypeScript + sqlx で作る MariaDB / PostgreSQL GUI クライアント（v0.20.0 で PostgreSQL を追加）。
姉妹アプリ okzMongo（`~/git/okzMongo`）と同じコンセプトを、RDB 向けに読み替えて作る。

**設計の軸（okzMongo から引き継ぐ）**
- **本番 DB を安全に触れること**: 接続先ごとに環境区分（本番 / 検証 / 開発）を持ち、環境 × 操作のポリシーで `許可` / `警告` / `禁止` を決める。
- **データを制限なく出し入れできること**: テーブル単位・DB 単位の全件インポート／エクスポート（表示のページ送りとは無関係に全行を対象にする）。
- **クエリパッド**: SQL を直接実行し、結果と影響行数を見る。履歴パネルで実行したクエリを残す（予定）。
- **SSH トンネル経由の接続**（予定）。
- **パスワードは暗号化して保存**（予定）。

**MongoDB との概念の読み替え**

| MongoDB | MariaDB |
|---|---|
| 接続 / DB / コレクション | 接続 / データベース / テーブル |
| ドキュメント | 行 |
| クエリパッド（mongosh 風 JS） | クエリパッド（SQL） |
| DB ダンプ（ZIP） | DB ダンプ（ZIP。`schema/<表>.sql` と `data/<表>.ndjson`） |

## コマンド

```bash
# 開発サーバー起動（Tauri + Vite 同時起動）
GDK_BACKEND=x11 cargo tauri dev   # Linux Wayland 環境では必須

# フロントエンドのみ（UI 確認用）
npm run dev

# 型チェック・ビルド
npx tsc --noEmit
cargo check --manifest-path src-tauri/Cargo.toml

# テスト（OKZRDB_TEST_DB・OKZRDB_TEST_PG・OKZRDB_TEST_SSH があれば、実際の MariaDB・PostgreSQL・SSH に当てる
# 結合テスト src-tauri/src/live_tests.rs・live_tests_pg.rs も走る。無ければその部分は何もせず通る）
cargo test --manifest-path src-tauri/Cargo.toml
OKZRDB_TEST_DB=127.0.0.1:3306 OKZRDB_TEST_PG=127.0.0.1:5432 OKZRDB_TEST_SSH=127.0.0.1:2222 cargo test --manifest-path src-tauri/Cargo.toml

# 本番ビルドとインストール
./build.sh
./install.sh

# 動作確認用の MariaDB・PostgreSQL と SSH サーバー（podman の pod。toolbox の中からはホストの podman を使う）
scripts/test-db.sh start    # MariaDB 127.0.0.1:3306 / root / okzrdb-test / DB okzrdb_test
                            # PostgreSQL 127.0.0.1:5432 / postgres / okzrdb-test / DB okzrdb_test
                            # SSH 127.0.0.1:2222 / okz / okzrdb-test、鍵 ~/.cache/okzrdb-test/id_ed25519
                            # SSH 経由の DB の接続先は 127.0.0.1:3306 / 5432（pod の中でネットワークを共有）
                            # PostgreSQL を足す前の pod は、start が作り直す（ボリュームと鍵は残る）
scripts/test-db.sh stop     # 停止（データは残る）
scripts/test-db.sh status | shell | psql | clean   # 状態 / mariadb で接続 / psql で接続 / pod とデータ・鍵を消す
```

> **Wayland の注意**: WebKit2GTK が Wayland で `Error 71 (EPROTO)` を出す既知バグがあるため、`GDK_BACKEND=x11` が必要。

## アーキテクチャ

### データフロー

```
React UI
  └─ invoke("コマンド名", { ... })  ─→  Tauri IPC
       └─ src-tauri/src/commands.rs  ─→  db::Session（db/mod.rs）  ─→  db/mariadb/*  ─→  MariaDB
                                                                    └→  db/postgres/* ─→  PostgreSQL
```

フロントからの通信は `@tauri-apps/api/core` の `invoke()` のみ。HTTP / WebSocket は使わない。

### Rust バックエンド（`src-tauri/src/`）

| ファイル | 役割 |
|---|---|
| `lib.rs` | `setup` で データフォルダ・暗号鍵・接続設定を読み込み `AppState` を登録。`generate_handler![]` でコマンド登録 |
| `state.rs` | `AppState`（接続 ID → `SharedSession`（開いている接続）、保存済みの接続設定、データフォルダ、暗号鍵） |
| `commands.rs` | フロントから呼ばれるコマンド。薄く保ち、ロジックは `db/` / `storage.rs` に置く。DB には `Session` トレイトだけで触る |
| `db/mod.rs` | DB の種類によらない窓口。`DbKind`・`ConnectionConfig`・共通の結果の型（`QueryResult`・`TablePage`・`RowKey`・`RowRef`・`TransferResult`・`ObjectList`・`UserAccount` など）・上限の定数、`Session` トレイト、種類で振り分ける `test_connection` / `open`、行キーの選び方 `choose_row_key` |
| `db/editable.rs` | クエリの結果を編集できるかの判定（`edit_target`）。SQL の形と、結果の列・テーブルのキーを調べる |
| `db/ndjson.rs` | NDJSON の入出力の DB によらない部分（1 行ずつの読み取りと列の検査 `Rows`、`$binary`、まとめる行数 `batch_limit`、途中のコミット `Commits`） |
| `db/mariadb/mod.rs` | MariaDB の `Session` 実装（`MariaDb`。中身は `MySqlPool`）。各メソッドは下の 4 つのファイルの関数を呼ぶだけ |
| `db/mariadb/query.rs` | 接続（`MySqlConnectOptions`）、接続テスト、一覧取得、SQL 実行、セル値の JSON 化、テーブルの表示と行の書き込み。接続先の host/port は引数で受ける（SSH 経由ならトンネルのローカルポート） |
| `db/postgres/*` | PostgreSQL の実装（`Postgres`。中身は `PgPool`）。`query`・`transfer`・`objects`・`users` の分け方は MariaDB と同じ。下の「PostgreSQL（v0.20.0）」を参照 |
| `connect.rs` | 接続の段階（SSH トンネル → サーバー到達確認 → DB 認証）を進め、`connect-progress` イベントで画面へ知らせる（`Progress`）。TCP の接続 `connect_tcp` は全アドレスへ並行に試す |
| `ssh.rs` | SSH トンネル（russh 0.46）。`127.0.0.1` の空きポート → サーバー側の DB へ転送。`Tunnel` は Drop で停止。ホストキーは TOFU（初回に記録、変われば拒否） |
| `storage.rs` | `connections.json` の読み書き。パスワードは暗号化して書き、読むときに復号する |
| `crypto.rs` | AES-256-GCM。暗号鍵は `key.bin`（0600）。暗号化済みは `enc:` で始まる Base64 |
| `policy.rs` | 環境別ポリシー（`policy.json`）の読み書き・既定値・不足項目の補完（`fill_missing`）、操作の判定 `enforce` |
| `db/mariadb/transfer.rs` | NDJSON の全件入出力、DB のダンプ（ZIP）・リストア。バイナリ列は `{"$binary": base64}`。インポートは 1 トランザクション、INSERT はまとめて送る |
| `db/mariadb/objects.rs` | テーブル以外のオブジェクト（ビュー・ルーチン・トリガー・イベント）の一覧・件数・定義（SHOW CREATE）・削除 |
| `db/mariadb/users.rs` | ユーザー一覧（mysql.user）、権限（SHOW GRANTS）、作成・削除・付与・取り消し。権限と対象は検証してから SQL にする |
| `errcode.rs` | Rust からユーザー向けのエラーを「種類と引数」で返す。文はフロントの辞書 `errors` |

**DB の抽象化（v0.19.1）**: 他の DB を足せるように、DB のライブラリ（sqlx）に触れるのは `db/<種類>/` の中だけにしている。
- コマンドは `state.sessions` から `SharedSession`（`Arc<dyn Session>`）を取り出し、トレイトのメソッドを呼ぶ。`sqlx` を `use` してよいのは `db/mariadb/` と `live_tests.rs` だけ。
- 接続設定の `kind`（`DbKind`。JSON では `"mariadb"`）で実装を選ぶ。`kind` の無い古い `connections.json` は MariaDB として読む（`#[serde(default)]`。テストあり）。
- **新しい DB を足す手順**: ① `DbKind` に値を足す（フロントの `types.ts` の `DbKind` も）② `db/<種類>/mod.rs` に `test_connection` と、`Session` を実装した型を返す `open` を作る ③ `db/mod.rs` の `test_connection` / `open` の `match` に足す（足し忘れはコンパイルエラー）④ 接続フォームに種類の選択と既定のポートを足す。
- 値の約束は `Session` のコメントにある（セルの JSON 化、行の値は文字列で受ける、エラーの形）。画面はこれを前提にしているので、どの DB でも守る。
- DB の種類で画面を出し分けるのは、接続設定の `kind` を見て行う（`ConnectionForm`・`UsersDialog`・クエリパッドの判定と初期の SQL）。`Session` の形は MariaDB に合わせたまま（`user@host` の host、イベント）で、PostgreSQL の実装は host を無視し、イベントを空で返す。

**PostgreSQL（v0.20.0）**
- **階層**: 1 つの接続は 1 つのデータベースに入る（`ConnectionConfig.database`。空なら `postgres`）。ツリーの 2 段目（画面の「データベース」、コマンドの引数 `database`）は**スキーマ**として扱う。MariaDB のデータベースに当たるのが PostgreSQL のスキーマで、コマンドと画面の形をそのまま使えるため（ユーザーが選んだ。4 段のツリーは採らない）。
- **値の読み書き**: 結果は `raw_sql`（シンプルクエリプロトコル。値はすべて文字列の形）で読み、型名で振り分ける（int2/4/8・float4/8 は数値、bool は真偽値、bytea は base64、NaN などそれ以外は文字列）。書き込みは文字列でバインドして `CAST($n AS 型)` で変える（PostgreSQL は文字列を暗黙に数値などへ変えないため）。型は `format_type(型, NULL)` で修飾を外す（`varchar(20)` への CAST は黙って切り詰めるため）。
- **表示**: キーのあるテーブルはキーの順に並べる（PostgreSQL は更新した行の物理的な位置が変わり、編集した行がページの間を動くため）。長い値は `::text` で先頭だけにする。
- **行のハッシュ**: `md5(concat_ws(',', coalesce(md5(列::text), '-'), …))`。UPDATE・DELETE に LIMIT が無いので、`ctid = (SELECT ctid … LIMIT 1)` で 1 行を指す。
- **インポート**: `OVERRIDING SYSTEM VALUE` で IDENTITY（ALWAYS）にも値を入れ、生成列は飛ばす。入れた後に SERIAL・IDENTITY のシーケンスを最大値の後へ進める（`sync_sequences`。MariaDB の AUTO_INCREMENT と違い自動では進まない）。1 回の INSERT は値の合計 64 MiB まで。
- **ダンプ**: 定義はカタログから組み立てる簡易な CREATE TABLE（列・型・NOT NULL・既定値・IDENTITY・SERIAL・生成列・主キー・一意・CHECK）。外部キー・その他のインデックス・トリガー・権限・パーティションは含まない（ユーザーが選んだ。pg_dump は使わない）。テーブル名はスキーマを付けずに書き、リストアは `SET LOCAL search_path` で戻し先のスキーマに作る。
- **オブジェクト**: ビュー（マテリアライズドビューを含む）・関数・プロシージャ・トリガー。拡張機能の関数は出さない。名前が同じもの（引数違いの関数、テーブル違いのトリガー）は一覧で 1 つにまとめ、定義はすべてを並べる。トリガーの削除は ON のテーブルを探し、複数あれば `objectAmbiguous` で止める。
- **ユーザー**: ロール（`pg_` で始まる組み込みは出さない）。権限の表示は ACL を展開して `GRANT … ON … TO …` の形にする。対象は `スキーマ`（USAGE・CREATE）／`スキーマ.*`（ALL TABLES IN SCHEMA）／`スキーマ.テーブル`。対象に合わない権限は `privNotForTarget`。
- **SQL の文の判定**: `policy::sql_operation(sql, kind)` とフロントの `sqlOperation(sql, kind)` は、DB の構文で文を分ける（PostgreSQL：`$タグ$`、標準の文字列は `\` でエスケープしない、`E'…'`、入れ子のコメント。MariaDB：`#`、「-- 」、実行されるコメント `/*! */`）。ずれると文字列やコメントに次の文が隠れ、判定をすり抜けるため。同じ例のテストを Rust 側に置き、TS 側も同じ結果になることを確かめた（v0.20.0）。
- 既定のポートは 5432。接続フォームで種類を変えると、ポートが前の種類の既定値のままなら新しい既定値にする。

**現在のコマンド**
- 接続: `list_connections` / `save_connection` / `remove_connection` / `test_connection` / `connect` / `disconnect`
- 一覧・表示: `list_databases` / `list_tables` / `list_columns` / `fetch_table_page` / `execute_query`
- 行: `insert_row` / `update_row` / `delete_row`
- 全件の入出力: `export_table` / `import_table` / `dump_database` / `restore_database`
- オブジェクト: `list_objects` / `count_objects` / `show_definition` / `drop_object`
- ユーザー: `list_users` / `show_grants` / `create_user` / `drop_user` / `grant_privileges` / `revoke_privileges`
- ポリシー: `get_policy` / `set_policy`

**接続の段階（v0.22.0。okzMongo v0.10.0 と同じ形）**: `connect` / `test_connection` は「SSH トンネル（設定があれば）→ サーバー到達確認 → DB 認証」の順に進め、段階ごとに `connect-progress`（`{ token, stage: ssh|tcp|db, status: start|ok|error }`）を出す。token は `connect` では接続 ID、テスト接続では画面が作る一時的な値。画面は `lib/connectProgress.ts` の `withConnectProgress` で受け、`components/ConnectSteps.tsx` で ✓ ✗ … ○ の行にする（サイドバーの接続行の下と接続フォーム。つながったら消す）。
- 失敗の原因は、okzMongo のような「原因の分類＋詳細の折りたたみ」ではなく、これまでのエラー（`errcode` の種類と引数。原因のエラー文を含む）をそのまま出す。okzRdb はエラーを種類で訳す仕組みが先にあり、文に原因が入っているため。
- **到達確認**: 直接接続では `connect_tcp` で DB サーバーに TCP でつなぎ、**届いたアドレス（IP）を DB の接続に渡す**（sqlx はアドレスを順に試すので、届かない IPv6 で止まるため。TLS はホスト名を検証しない設定なので IP でよい）。SSH 経由では `Tunnel::probe` で SSH サーバーから DB への経路（direct-tcpip）を 1 本開いて確かめる（受け付けループは経路を開けなくても黙って閉じるため。届かなければ `tunnelTargetFailed`）。
- **IPv6 の不具合（v0.22.0 で修正）**: 以前は SSH サーバーへの接続が `TcpStream::connect` で、名前解決の結果を順に試していた。IPv6 のアドレスが返るが届かないホスト（例：AAAA レコードはあるが経路の無いサーバー）では、IPv4 を試す前に 10 秒のタイムアウトで失敗していた。OpenSSH は `AddressFamily inet` などで避けているので、ssh コマンドではつながる。今は SSH サーバーにも DB にも、全アドレスへ並行に試す `connect_tcp` を使う。

**SSH の扱い**: `ConnectionConfig.ssh` が `Some` ならトンネル経由。`connect` で初めて見たホストキーを接続設定に記録する。記録済みと違えば `HOST_KEY_CHANGED` で接続を拒否する。ホストキーのリセットはフォームの「リセット」で行う。認証は鍵ファイル → パスワード → SSH エージェント（`SSH_AUTH_SOCK`）の順（okzMongo と同じ順番。v0.19.0）。エージェントは鍵を順に試し、秘密鍵はエージェントの外に出さない（署名だけを頼む）。`live_ssh_agent` がテスト用の ssh-agent を起動して確かめる。

**保存先**: `app_data_dir()`（Linux では `~/.local/share/info.okazoh.okzrdb/`）に `connections.json` と `key.bin`。鍵を失うと保存済みパスワードは復号できない。`key.bin` が壊れている場合は作り直さず起動を止める。

**値の変換（`db/mariadb/query.rs` の `decode_cell`）**: 型名で振り分けて JSON 値にする。整数（YEAR を含む）は数値（画面へ渡す `run_on` では、2^53 以上を `exact_for_js` で文字列にする。JavaScript の数値で丸まり、キーが別の行を指すため。v0.25.0）、浮動小数は数値、BIT は base64 文字列、それ以外（DECIMAL・DATETIME・JSON・TEXT など）は文字列。読めない型は `<型名>` と表示する。
- **テキストプロトコル（`sqlx::raw_sql`）で読んだ行が前提**。バイナリプロトコル（`sqlx::query`）では DATETIME などが文字列で届かない。エクスポート・ダンプも `raw_sql` で読む。
- sqlx の型の照合は YEAR・BIT・DECIMAL などを受け付けないため、`try_get_unchecked` で読む。
- **sqlx は照合順序が `_bin` の文字列列（JSON 型を含む）を BLOB・VARBINARY と名付ける**（文字セットを公開していないので見分けられない）。このため BLOB・BINARY 系は中身で決める：正しい UTF-8 で制御文字（タブ・改行を除く）がなければ文字列、そうでなければ base64（`bytes_as_text`）。接続は utf8mb4 なので、文字列で書き戻しても同じバイト列になる。エクスポートも同じ規則で、文字列にならない値だけ `{"$binary": ...}` にする。
- テーブル画面は `SHOW COLUMNS` で本当の型が分かるので、バイナリ列はサーバー側で `TO_BASE64` する（常に base64）。

**結果の上限**: `MAX_ROWS`（5000 行）と合計サイズ `MAX_RESULT_BYTES`（16 MiB）で打ち切り、`truncated` を立てる。上限に達したら残りは読まず、途中まで読んだ接続は `detach` して閉じる（未読の結果が残るためプールに戻さない）。全件の扱いはインポート／エクスポートの機能で行う。

**大量データのメモリ（v0.8.1 で確認）**
- エクスポート・ダンプは 1 行ずつ流す。メモリに溜めるのは 1 セル分だけ。インポートは `max(1, 60000 / 列数)` 行（最大 1000 行）ごと、かつ値の合計がサーバーの `max_allowed_packet` の半分を超える前に INSERT する（v0.15.2。以前は大きな BLOB の行が続くと 1 回の INSERT が上限を超えて失敗した）。リストアは ZIP の中身を流して読む。
- テーブル表示は `display_expr()` で、長い文字列（1000 文字超）・バイナリ（1000 バイト超）をサーバー側で先頭だけにする。主キーの列は切り詰めない。切り詰めた値の欄は、表の中の編集で編集できない（上書きを防ぐ）。
- クエリ履歴は SQL を先頭 2000 文字までだけ保存する（実行は全文）。
- **インポートのコミット間隔（v0.17.0）**: N 行ごとに COMMIT する（既定 1000 行。0 なら全体を 1 トランザクション）。設定画面（⚙）で既定値を変えられ（localStorage `okzrdb-import-commit-rows`、`lib/settings.ts`）、インポートの確認画面でその回だけ変えられる。途中で失敗したら、最後のコミットより後だけが戻り、コミット済みの行数を `importPartial` で返す（原因は `coded_with_cause` で U+001E の後ろに付け、フロントの `translateError` が訳して埋め込む）。インポートは、ファイルを選んだ後に必ず確認画面を出す（ポリシーの「警告」の確認も兼ねる）。DB のリストアは今も 1 トランザクション。

**接続の作り方**: 接続ごとに 1 つのプール（最大 4 接続）を持つ。**セッションの状態を変える処理は、使った接続をプールに戻さず閉じる**（`execute` と `restore_database`）。`USE` で切り替えた DB や、利用者の SQL の `SET`・`BEGIN`・一時テーブルが、次にその接続を使う処理へ漏れるのを防ぐため（v0.15.1 で修正。以前は、DB を選ばずに実行した文が、直前に別の処理が `USE` した DB に対して走っていた）。ほかの処理は `db.table` の形で修飾して書き、`USE` しない。

**識別子のエスケープ**: DB 名・テーブル名は必ず `quote_ident()` でバッククォートで囲む。SQL の文字列連結で値を組み立てない（値はバインドする）。

### React フロントエンド（`src/`）

| ファイル | 役割 |
|---|---|
| `types.ts` | `ConnectionConfig`・`EnvironmentTier`・`Selection`・`QueryResult` など。Rust 側の構造体と対応させる |
| `api.ts` | `invoke()` の薄いラッパー（`api.*`）、エラー文字列化 `errorText`、エラーの翻訳 `translateError` |
| `policy.ts` | 環境別ポリシーの型・初期値（`DEFAULT_POLICY`）・判定関数 `permissionFor`。正は Rust 側で、これは表示と事前確認用の写し |
| `PolicyGuard.tsx` | 書き込みの前の判定とダイアログ（okzMongo の `PolicyProvider` と同じ見た目）。各画面は `useGuard()` の `guard({ env, op, detail })` を呼ぶだけ。許可なら true、警告なら環境色の枠の確認（「実行する」は赤）、禁止なら知らせて false。`detail` はその操作の具体的な説明で、確認の下段に出す |
| `App.tsx` | レイアウト（タイトルバー・サイドバー・タブ帯・サブタブ・クエリ履歴・下の帯）。接続一覧・選択・開いているタブを持つ |
| `components/QueryPad.tsx` | SQL の入力と結果。ポリシーで判定してから実行し、履歴に記録する |
| `components/UsersDialog.tsx` | 「ユーザーと権限」画面（タイトルバーの人のアイコン）。接続中のサーバーを選び、ユーザーを選ぶと権限を表示 |
| `i18n.ts` / `I18nProvider.tsx` / `locales/*.ts` | 多言語。言語の一覧、辞書の選択、保存、ブラウザの言語の判定 |
| `components/TableView.tsx` | テーブルの中身（50 行ずつ）と、表の中での行の追加・編集・削除。判定は `guarded()` |
| `lib/useSqlAssist.tsx` / `lib/sqlAssist.ts` | SQL の入力補完（WHERE 欄とクエリパッドで共通）。前者が補完元の取得（30 秒キャッシュ）・キー操作・表示（okzMongo の `useContentAssist` と同じ操作）、後者が構文の読み取りと候補の生成（DB の種類で引用符・キーワード・関数を変える） |
| `components/RowCellEditor.tsx` | 表の中の入力欄（テーブル表示とクエリの結果で共通） |
| `lib/rowDraft.ts` | 表の中の編集で、変更された列の計算 |
| `components/PolicySettings.tsx` | ポリシー設定画面（タイトルバーの ⚙）。保存で `set_policy` に送る |
| `components/ConfirmDialog.tsx` | 「警告」の操作の確認ダイアログ |
| `components/ContextMenu.tsx` | サイドバーの右クリックメニュー |
| `components/TitleBar.tsx` | タイトルバー・窓の操作ボタン・掴みしろ（`ResizeHandles`） |
| `components/About.tsx` | About 画面 |
| `components/QueryLogPanel.tsx` | クエリ履歴（時刻・結果・所要時間・接続/DB・クエリ） |
| `lib/sqlOperation.ts` | 文の先頭キーワードから操作（読み取り／queryWrite／queryDdl）を判定。簡易判定で、DB の権限の代わりにはならない |
| `components/Sidebar.tsx` | 接続 → DB → テーブルのツリー。接続・切断・編集・削除。切断・保存時は一覧キャッシュを捨てる |
| `components/ConnectSteps.tsx` / `lib/connectProgress.ts` | 接続の段階の表示と、`connect-progress` の受け取り |
| `components/ConnectionForm.tsx` | 接続追加・編集のモーダル。テスト接続と保存。`ENV_LABEL`（環境名の表示） |
| `index.css` | 配色（Catppuccin Mocha の CSS 変数）と共通部品 |

**接続の状態**: 接続 ID の集合（`connectedIds`）で管理する。接続の保存・削除・切断は Rust 側でプールを閉じるため、フロントも同じ集合から外す。

**ポリシーの操作キー**: `insertRow` / `updateRow` / `deleteRow` / `dropTable` / `truncateTable` / `importTable` / `restoreDatabase` / `queryWrite` / `queryDdl` / `dropObject` / `accountChange`。
`dropTable` / `truncateTable` はサイドバーのテーブルの ✕・まとめて削除・右クリックの TRUNCATE で使う（v0.18.0）。既定は okzMongo のコレクション削除と同じく本番も「警告」。クエリパッドの `DROP TABLE` は `queryDdl` で判定する（入口が違うため）。
**確認の出し方（okzMongo と同じ）**: ポリシーの判定は `guard()`。削除（テーブル・オブジェクト）は、判定を通った後に許可でも必ず最終確認（`ConfirmDialog`）を出す。
`queryDdl` を分けているのは、MariaDB の DDL が暗黙コミットされ、取り消せないため（PostgreSQL も同じ区分で判定する）。

**ポリシーの操作を増やすとき**：`policy.rs` の `OpLevels` と `policy.ts` の `OperationKey` の両方に足す。古い `policy.json` に無い項目は、読み込み時に既定値で補う（`fill_missing`。テストあり）。

**ポリシーの強制（v0.9.0 で決定）**: 正は Rust 側の `policy.json`（`policy.rs`）。判定はバックエンドで行い、**「禁止」は必ず止める**。環境は接続 ID からバックエンドが引く（フロントの値は使わない）。対象は `insert_row` / `update_row` / `delete_row` / `import_table` / `restore_database` / `drop_object`、ユーザーの作成・削除・権限の付与と取り消し（`accountChange`）と、`execute_query` の SQL（`sql_operation` で文の種類を判定）。「警告」は確認ダイアログ（フロント）で扱う。フロントの `policy.ts` は表示と事前確認のための写しで、`loadPolicy()` で起動時に読み、設定画面の保存で `set_policy` に送る。

**行の書き込みの約束**: 値は文字列でバインドし、数値列への代入は MariaDB の暗黙変換に任せる。
- **行の特定（`db/mod.rs` の `RowKey`、選び方は `db/mariadb/query.rs`。v0.16.0）**: 主キー → 全列が NOT NULL の UNIQUE キー（列の少ないもの、同数なら名前順）→ 行の全列のハッシュ、の順にバックエンドが選ぶ。画面は `RowRef`（キーの値か、行のハッシュ）で行を指し、バックエンドはテーブルのキーと種類・列が合わなければ `rowKeyMismatch` で拒否する（一意でない列の組で指すと複数行が変わるため）。キーの列は表の中で編集できない。
- **行のハッシュ（試行中）**: `MD5(CONCAT_WS(',', IFNULL(HEX(CAST(列 AS BINARY)), '-'), …))`。格納されたバイト列から作るので、長い値の切り詰め・BLOB・浮動小数の誤差に左右されない。`fetch_table_page` が各行のハッシュを `rowHashes` で返し、更新・削除は `WHERE ハッシュ = ? LIMIT 1`。全列が同じ行が複数あれば 1 行だけが変わる（どれでも結果は同じ）。表示後にほかで変わった行は一致せず `rowNotFound` になる。欠点：毎回テーブル全体を読むので、巨大なテーブルでは遅い。
- 更新・削除で 0 行なら `rowNotFound`（接続は FOUND_ROWS 付きなので、値が変わらなくても一致すれば 1 行）。
- **バイナリ列（BLOB・BINARY・BIT 系。`SHOW COLUMNS` の型で判定）は表の中では書き込めない**（v0.15.3）。表示は base64 なので、そのまま書くと壊れるため。画面は入力欄を止め（`TablePage.binaryColumns`）、バックエンドも `binaryNotEditable` で止める。編集は SQL で行う。
- バイナリの主キー（UUID の `BINARY(16)` など）は base64 で表示し、更新・削除の条件では `FROM_BASE64(?)` で戻して比べる。列の型はバックエンドが自分で調べる。

## 設計ルール

### 多言語（okzMongo と同じ 18 言語）

- 辞書の基準は `src/locales/ja.ts`。型は `Messages = typeof ja`。他の 17 言語のファイルは `const xx: Messages = {...}` で書き、キーの漏れや余りは型で検出する。
- 画面の文字列は直書きしない。コンポーネントでは `const { t, tpl } = useI18n();` を使い、`{t.table.addRow}`、`tpl(t.table.rowsRange, { total, from, to })` の形で引く。
- サイドバーの中では、ファイル内の変数名 `t` と衝突するため、辞書を `dict` で受ける。
- ポリシーの表示名は `envLabel` / `opLabel` / `permLabel`（`policy.ts`）。モジュールの中で辞書を引くときは `t()`（`i18n.ts`）。
- エラーは「種類と引数」で返す。Rust 側は `errcode.rs` の `coded("種類", &[引数])`（引数は U+001F でつなぐ）。フロントの `translateError`（`api.ts`）が辞書 `errors` の文にする。DB や ssh の生のエラー文（英語）はそのまま出す。
- 言語は `localStorage` の `okzrdb-locale` に保存。初期値はブラウザの言語（対応しなければ英語）。`ar` は `dir="rtl"`。
- 新しい文字列を足すときは、`ja.ts` に足してから 17 言語すべてに足す（型が漏れを止める）。
- 残っている日本語は、Rust の開発者向けのログ（`eprintln!`）とコメントだけ。

### デザイン

**画面構成は okzMongo と双子にそろえる。** 新しい画面や部品は、作る前に okzMongo の同種の画面（`src/App.tsx`・`src/components/*.tsx`）を読み、構成・ボタンの置き場所・見た目を合わせる。違う場合は理由を CLAUDE.md に書く（例：DB の概念の違い）。

- 構成：タイトルバー（現在地・⚙設定・ⓘ About・窓の操作）／サイドバー（接続行と DB・テーブルの入れ子。テーブル行はチェックボックス・名前・✕。チェックすると「すべて選択」の行に「選択 N 件を削除」が出る。接続の ⋯ に編集・複製・削除）／メイン（上端 4px の環境色、タブ帯、サブタブ）／下の帯。
- 掴みしろは `components/TitleBar.tsx` の `ResizeHandles`。窓の外縁 `EDGE`（5px）に重ねる（okzMongo v0.22.1 と同じ。外側の余白は取らない）。角は 10px。右端に接する縦スクロール（テーブルの一覧など）は `EDGE` 分内側に寄せ、掴みしろに覆われないようにする。
- okzMongo にあって okzRdb に入れていないもの（v0.18.0 で判断）：DB 名の変更、テーブルのコピーと貼り付け、DB とテーブルの作成。MariaDB では SQL（`RENAME TABLE`・`CREATE TABLE ... LIKE`・`CREATE DATABASE`）で簡単にできるため後回し。
- ⚙ の画面は okzMongo では「ポリシー設定」だけだが、okzRdb では題名を「設定」にし、「ポリシー設定」と「インポート」の欄を並べる（インポートのコミット間隔を置く場所が要るため。v0.17.0）。
- 外側の余白（padding）を取ると、地色の違いで窓の周りに枠のような線が見える。このため余白は使わない。
- ダイアログの背景（`modal-overlay`）のクリックで閉じるときは `lib/overlayClose.ts` の `overlayClose(閉じる処理)` を使う。押した場所と離した場所の両方が背景のときだけ閉じる（入力欄の文字をドラッグで選んで外で離すと、背景の click が出て閉じてしまうため。v0.21.1）。

Linux デスクトップ（Tauri）の共通ルールに従う。`~/.claude/CLAUDE.md` の「デザインルール: Linux デスクトップアプリ（Tauri）」を参照。
- Catppuccin Mocha 系のダークテーマ。色は `src/index.css` の `:root` の変数だけを使う。
- タイトルバーは OS の枠を使わず（`decorations: false`）、自前で作る。掴みしろは窓の外縁に重ね、右端の縦スクロールだけ内側に寄せる（okzMongo v0.22.1 と同じ）。
- 外部 UI ライブラリは使わず、CSS Flexbox と CSS 変数で組む。

**アイコン**: 紫の背景に濃色パネル、モチーフは表（2 列 × 3 行）、アクセントは朱（`#fab387`）。元データは `src-tauri/icons/source.svg`。一式は `npx tauri icon src-tauri/icons/source.svg -o <一時フォルダ>` で作り、`src-tauri/icons/` 直下にもともとあるファイルだけを上書きする。

### 命名

`~/.claude/CLAUDE.md` の「ネーミング規則（okz シリーズ共通）」に従う。
- 表示名は `okzRdb`（画面・`productName`・`.desktop` の Name）。
- 小文字が必要な箇所は `okzrdb`（npm パッケージ名・Cargo パッケージ名・実行ファイル名・`.desktop` ファイル名・アイコン名）。
- Tauri identifier は `info.okazoh.okzrdb`。identifier はデータ保存場所を決めるので、変えるときはデータの移動が必要。

### バージョニング

`major.minor.patch`。不具合修正・内部整理は patch、小規模な機能追加は minor、大規模な改訂は major。`package.json`・`src-tauri/Cargo.toml`・`src-tauri/tauri.conf.json` の 3 か所を揃えて上げる。現在は `0.25.0`（クエリの結果を表の中で編集できる。2^53 以上の整数を丸めない）。

### Git

小さな変更（不具合修正・小規模な機能改善・ドキュメント更新）は作業ブランチを切らず、`master` に直接コミットして push する。大きめの変更で別ブランチが必要になったら、先にユーザーに確認する。

## 開発の進め方

- **全体の骨子を先に固め、影響の大きい共通部分から実装する。** 個別の機能から手を付けない。
- 着手前に `git log` で同じ領域の既存の作業を確認し、重複させない。
- 小さな修正を積み重ねて大きな機能を作らない。後で枠組みを入れると手戻りが増える。

## 現状と次の作業

**済んでいること**
- Tauri / React / TypeScript の土台、ビルド・インストールスクリプト
- MariaDB 接続（sqlx）、一覧取得、SQL 実行、セル値の JSON 化
- PostgreSQL（v0.20.0）。全機能を `Session` で実装し、PostgreSQL 17 に当てる結合テスト（`live_tests_pg.rs`。SSH 経由を含む）で確認。画面は接続フォームの種類の選択、ユーザー画面（ホストなし・権限と対象の形）、クエリパッドの判定を出し分ける
- 接続の追加・編集・削除、テスト接続、`connections.json` への保存（パスワードは AES-256-GCM で暗号化）
- SSH トンネル経由の接続（鍵ファイル・パスワード・SSH エージェント、ホストキーの TOFU）。鍵ファイルは手入力のほか「参照...」で選べる（v0.21.0。入力済みのパスか `~/.ssh` から開く）
- 接続の段階の表示（v0.22.0。SSH トンネル → サーバー到達確認 → DB 認証）。到達確認は全アドレスへ並行に試す（届かない IPv6 で止まらない）
- テーブルの中身の表示（50 行ずつ、前後のページ送り。`fetch_table_page` は `SHOW COLUMNS` で列名を取り、0 件でも見出しを出す）
- WHERE の条件での絞り込み（v0.23.0）。表の上の `WHERE` 欄に条件を書き、Enter か「検索」で効く（件数・ページ送りも従う）。`policy::where_clause` が 1 つの条件だけを受け付け（`;` で別の文をつなげたら `whereSingle`）、コメントを外して `WHERE (…)` にする。読み取りなのでポリシーの対象外。エクスポートは条件に関係なく全件。サブクエリのテーブルは `db.table` の形で書く（`USE` しないため）。okzMongo はサブタブの帯に欄を置くが、okzRdb は絞り込みの状態を `TableView` が持つので表の上に置く
- 行の追加・編集・削除。編集は表の中で行う（✎ でその行のセルが入力欄になり、✔ か Enter で保存、✕ か Esc で取り消し）。追加は表の先頭に入力行を出す。行は主キーで特定する。判定は `TableView.tsx` の `guarded()`。変更の計算は `lib/rowDraft.ts`
- テーブルの全件エクスポート・インポート（NDJSON。`db/mariadb/transfer.rs`。件数の上限なし。インポートはポリシーの「インポート」で判定）
- DB のダンプ・リストア（ZIP。`schema/<表>.sql`（SHOW CREATE TABLE）と `data/<表>.ndjson`。リストアは無いテーブルだけ作り、データを追加する。ポリシーの「DB リストア」で判定）
- ツリーの簡易／詳細モード（サイドバーヘッダーの切り替え。表示の好みなので localStorage `okzrdb-tree-mode` に保存、既定は簡易）。簡易はテーブルだけで、DB 行に件数を出す。詳細はテーブルの下にビュー・プロシージャ・関数・トリガー・イベントを並べ、クリックで定義を読み取り専用で表示する。サーバーが読めない種類（mariadb-upgrade をしていないサーバーのルーチンなど。エラー 1558）は空にして、エラー文を `ObjectList.errors` で返し、詳細モードの一覧の上に出す（v0.22.1）。オブジェクトの削除は、詳細モードの ✕ で行う（ポリシーの「オブジェクトの削除」で判定。警告は確認ダイアログ）。作成・変更は未実装（SQL エディタで行う方針）。
- ユーザーと権限（タイトルバーの人のアイコン）。作成・削除・権限の付与と取り消しは、ポリシー操作「アカウントの変更」（`accountChange`。既定：本番は禁止、検証は警告、開発は許可）で判定する。権限は一覧（`PRIVILEGES`）からだけ選べ、対象は `*.*` ／ `db.*` ／ `db.テーブル` のみ受け付ける。ユーザー名・パスワードは文字列リテラルとしてエスケープする（`literal`）。テストあり
- クエリの結果の編集（v0.25.0）。`SELECT 列 FROM 1 つのテーブル [WHERE・ORDER BY・LIMIT]` で、列をそのまま取り、キーの列（主キーか NOT NULL の UNIQUE。バイナリは不可）が結果に含まれるときだけ、`QueryResult.edit` に書き込み先が入り ✎ が出る。式・別名（AS）・JOIN・集計・行のハッシュしか無いテーブルは表示のみ。更新は `update_row` を通るので、ポリシーもデータタブと同じ。保存したら同じ SELECT で読み直す。行の追加・削除はデータタブで行う
- クエリパッドの入力補完（v0.24.0）。FROM・JOIN などの後ろはテーブル名、それ以外はその文で使われているテーブルの列名・キーワード・関数。「別名.」「テーブル名.」の後ろは列名、「DB名.」の後ろはテーブル名
- クエリパッド（タブの「クエリ」。`execute_query` で SQL を実行。文の先頭キーワードで読み取り／queryWrite／queryDdl を判定：`lib/sqlOperation.ts`）と、クエリ履歴パネル（下の帯の「クエリ履歴」。直近 500 件）
- 環境別ポリシー：設定画面、「警告」の確認ダイアログ、「禁止」のバックエンドでの強制（v0.9.0）
- 多言語（v0.15.0。okzMongo と同じ 18 言語）
- 4 段のレイアウトと掴みしろ（窓の外縁に重ねる。右端の縦スクロールは内側に寄せる）、サイドバー幅の変更（220〜600px、`okzrdb-sidebar-width` に保存）、配色

**まだのこと（優先順）**
1. 画面からの動作確認（`cargo tauri dev` で人が触って確かめる）。バックエンドの DB 処理と SSH トンネルは、MariaDB 11.8（v0.15.2、`live_tests.rs`）と PostgreSQL 17（v0.20.0、`live_tests_pg.rs`）に当てて確認した
2. PostgreSQL の画面の言葉：ツリーの 2 段目はスキーマだが、サイドバーの見出しやダンプの文言は「データベース」のまま
3. 多言語の実機での表示確認（特に RTL のアラビア語、長い訳語で崩れないか）
4. オブジェクト（ビュー・ルーチンなど）の作成・変更（SQL エディタで行う方針）
