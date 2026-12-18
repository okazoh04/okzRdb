//! 実際の MariaDB に当てる結合テスト。
//!
//! 環境変数 OKZRDB_TEST_DB（例: `127.0.0.1:3306`）があるときだけ動く。無ければ何もせず通る。
//! ユーザーは root、パスワードは OKZRDB_TEST_PASSWORD（既定 `okzrdb-test`）。
//! サーバーは `scripts/test-db.sh start` で立てる。
//!
//!   OKZRDB_TEST_DB=127.0.0.1:3306 cargo test --manifest-path src-tauri/Cargo.toml live_
//!
//! テストごとに専用の DB（okzrdb_live_<名前>）を作り直すので、並列に走らせてよい。

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::{json, Value};
use sqlx::MySqlPool;

use crate::db::mariadb::query as db;
use crate::db::mariadb::{objects, transfer, users};
use crate::db::{ConnectionConfig, DbKind};

fn target() -> Option<(String, u16)> {
    let v = std::env::var("OKZRDB_TEST_DB").ok()?;
    let (h, p) = v.rsplit_once(':')?;
    Some((h.to_string(), p.parse().ok()?))
}

fn config(password: &str) -> ConnectionConfig {
    ConnectionConfig {
        id: "live".into(),
        name: "live".into(),
        kind: DbKind::Mariadb,
        environment: "development".into(),
        host: "unused".into(),
        port: 0,
        username: "root".into(),
        password: password.into(),
        database: None,
        tls: false,
        ssh: None,
    }
}

fn password() -> String {
    std::env::var("OKZRDB_TEST_PASSWORD").unwrap_or_else(|_| "okzrdb-test".into())
}

/// テスト用の DB を作り直してプールを返す。OKZRDB_TEST_DB が無ければ None
async fn setup(name: &str) -> Option<(MySqlPool, String)> {
    let (host, port) = target()?;
    let pool = db::open_pool(&config(&password()), &host, port).await.expect("接続できない");
    let database = format!("okzrdb_live_{name}");
    run(&pool, None, &format!("DROP DATABASE IF EXISTS `{database}`")).await;
    run(&pool, None, &format!("CREATE DATABASE `{database}` CHARACTER SET utf8mb4")).await;
    Some((pool, database))
}

async fn run(pool: &MySqlPool, database: Option<&str>, sql: &str) -> db::QueryResult {
    db::execute(pool, database, sql)
        .await
        .unwrap_or_else(|e| panic!("{sql}\n  → {e}"))
}

fn tmp(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("okzrdb-live-{}-{name}", std::process::id()))
}

fn map(pairs: &[(&str, Option<&str>)]) -> BTreeMap<String, Option<String>> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.map(|s| s.to_string())))
        .collect()
}

fn by_key(pairs: &[(&str, Option<&str>)]) -> db::RowRef {
    db::RowRef::Key { values: map(pairs) }
}

/// 型の確認用テーブル
const TYPES_TABLE: &str = "CREATE TABLE types (
    id INT PRIMARY KEY,
    i_neg INT, u_big BIGINT UNSIGNED, tiny TINYINT, yr YEAR,
    f FLOAT, d DOUBLE, dc DECIMAL(10,3),
    dt DATETIME, ts TIMESTAMP NULL, dte DATE, tm TIME,
    vc VARCHAR(50), txt TEXT, js JSON, en ENUM('a','b'), st SET('x','y'),
    bl BLOB, vb VARBINARY(8), bt BIT(8), nul VARCHAR(5)
)";
const TYPES_ROW: &str = "INSERT INTO types VALUES (
    1, -5, 18446744073709551615, 127, 2024,
    1.5, 2.25, 12.345,
    '2024-01-02 03:04:05', NULL, '2024-01-02', '12:34:56',
    '日本語 \\'quote\\'', 'long', '{\"a\": [1, 2]}', 'b', 'x,y',
    0x00FF10, 0xABCD, b'10100101', NULL
)";

#[tokio::test]
async fn live_connection() {
    let Some((host, port)) = target() else { return };
    let version = db::test_connection(&config(&password()), &host, port).await.unwrap();
    assert!(version.contains("MariaDB"), "{version}");
    let err = db::test_connection(&config("wrong-password"), &host, port).await.unwrap_err();
    assert!(err.contains("Access denied"), "{err}");
}

/// コマンドと同じ入口（種類で振り分ける crate::db::open と Session）から使える
#[tokio::test]
async fn live_session_dispatch() {
    let Some((host, port)) = target() else { return };
    let cfg = config(&password());
    let version = crate::db::test_connection(&cfg, &host, port).await.unwrap();
    assert!(version.contains("MariaDB"), "{version}");
    let session = crate::db::open(&cfg, &host, port).await.expect("接続できない");
    assert!(session.list_databases().await.unwrap().iter().any(|d| d == "information_schema"));
    let r = session.execute(None, "SELECT 1 + 1").await.unwrap();
    assert_eq!(r.rows, vec![vec![json!(2)]]);
    session.close().await;
}

#[tokio::test]
async fn live_lists_and_types() {
    let Some((pool, d)) = setup("types").await else { return };
    run(&pool, Some(&d), TYPES_TABLE).await;
    run(&pool, Some(&d), TYPES_ROW).await;
    run(&pool, Some(&d), "CREATE VIEW v AS SELECT id FROM types").await;

    assert!(db::list_databases(&pool).await.unwrap().contains(&d));
    let mut tables = db::list_tables(&pool, &d).await.unwrap();
    tables.sort();
    assert_eq!(tables, vec!["types", "v"]);

    let r = run(&pool, Some(&d), "SELECT * FROM types").await;
    let row: BTreeMap<_, _> = r.columns.iter().cloned().zip(r.rows[0].iter().cloned()).collect();
    let expect = [
        ("id", json!(1)),
        ("i_neg", json!(-5)),
        ("u_big", json!("18446744073709551615")),
        ("tiny", json!(127)),
        ("yr", json!(2024)),
        ("f", json!(1.5)),
        ("d", json!(2.25)),
        ("dc", json!("12.345")),
        ("dt", json!("2024-01-02 03:04:05")),
        ("ts", Value::Null),
        ("dte", json!("2024-01-02")),
        ("tm", json!("12:34:56")),
        ("vc", json!("日本語 'quote'")),
        ("txt", json!("long")),
        ("js", json!("{\"a\": [1, 2]}")),
        ("en", json!("b")),
        ("st", json!("x,y")),
        ("bl", json!("AP8Q")),
        ("vb", json!("q80=")),
        ("bt", json!("pQ==")),
        ("nul", Value::Null),
    ];
    for (col, want) in expect {
        assert_eq!(row[col], want, "列 {col}");
    }
    assert!(!r.truncated);
    assert_eq!(r.affected_rows, None);
}

#[tokio::test]
async fn live_execute() {
    let Some((pool, d)) = setup("exec").await else { return };
    let r = run(&pool, Some(&d), "CREATE TABLE t (id INT PRIMARY KEY AUTO_INCREMENT, v INT)").await;
    assert!(r.columns.is_empty());

    let r = run(&pool, Some(&d), "INSERT INTO t (v) VALUES (1), (2), (3)").await;
    assert_eq!(r.affected_rows, Some(3));
    let r = run(&pool, Some(&d), "UPDATE t SET v = v + 1 WHERE v >= 2").await;
    assert_eq!(r.affected_rows, Some(2));

    // 複数文：最後が SELECT なら行を返す
    let r = run(&pool, Some(&d), "DELETE FROM t WHERE v = 1; SELECT v FROM t ORDER BY v").await;
    assert_eq!(r.rows, vec![vec![json!(3)], vec![json!(4)]]);
    assert_eq!(r.affected_rows, None);
    // 最後が変更系なら、その影響行数
    let r = run(&pool, Some(&d), "SELECT 1; UPDATE t SET v = v + 10 WHERE v = 3").await;
    assert_eq!(r.affected_rows, Some(1));
    run(&pool, Some(&d), "UPDATE t SET v = 3 WHERE v = 13").await;

    // DB を指定しないと、既定 DB が無いのでテーブルが見つからない
    assert!(db::execute(&pool, None, "SELECT * FROM t").await.is_err());
    // 構文エラーは DB のエラー文が返る
    let err = db::execute(&pool, Some(&d), "SELEC 1").await.unwrap_err();
    assert!(err.contains("syntax"), "{err}");

    // 上限（5000 行）を超えると打ち切る。打ち切った後もプールは使える
    let r = run(&pool, Some(&d), "SELECT seq FROM seq_1_to_6000").await;
    assert_eq!(r.rows.len(), db::MAX_ROWS);
    assert!(r.truncated);
    for _ in 0..6 {
        let r = run(&pool, Some(&d), "SELECT COUNT(*) FROM t").await;
        assert_eq!(r.rows[0][0], json!(2));
    }
}

#[tokio::test]
async fn live_table_page_and_rows() {
    let Some((pool, d)) = setup("rows").await else { return };
    run(&pool, Some(&d), "CREATE TABLE defaults_only (id INT AUTO_INCREMENT PRIMARY KEY, n int DEFAULT 42)").await;
    assert_eq!(db::insert_row(&pool, &d, "defaults_only", &map(&[])).await.unwrap(), 1);
    let defaults = run(&pool, Some(&d), "SELECT id, n FROM defaults_only").await;
    assert_eq!(defaults.rows[0], vec![json!(1), json!(42)]);

    run(
        &pool,
        Some(&d),
        "CREATE TABLE t (a INT, b VARCHAR(10), body TEXT, bin BLOB, n INT, PRIMARY KEY (b, a))",
    )
    .await;

    // 0 件でも列名が出る。主キーは順序どおり
    let p = db::fetch_table_page(&pool, &d, "t", None, 0, 50).await.unwrap();
    assert_eq!(p.columns, vec!["a", "b", "body", "bin", "n"]);
    assert_eq!(p.row_key, db::RowKey::Primary { columns: vec!["b".into(), "a".into()] });
    assert_eq!(p.row_hashes, None);
    assert_eq!(p.total, 0);
    assert!(p.rows.is_empty());

    // 追加（値は文字列でバインドし、数値列は暗黙変換）。NULL も入る
    for i in 0..120 {
        let n = i.to_string();
        let added = db::insert_row(&pool, &d, "t", &map(&[("a", Some(&n)), ("b", Some("k")), ("n", None)]))
            .await
            .unwrap();
        assert_eq!(added, 1);
    }
    let long = "あ".repeat(db::DISPLAY_LIMIT + 5);
    run(
        &pool,
        Some(&d),
        &format!("UPDATE t SET body = '{long}', bin = REPEAT('x', 2000) WHERE a = 0"),
    )
    .await;

    // ページ送り
    let p = db::fetch_table_page(&pool, &d, "t", None, 100, 50).await.unwrap();
    assert_eq!(p.total, 120);
    assert_eq!(p.rows.len(), 20);

    // 絞り込み：件数もページ送りも条件に従う。引用符・コメント・先頭の WHERE も書ける
    let p = db::fetch_table_page(&pool, &d, "t", Some("WHERE a >= 100 AND b LIKE 'k%' OR a = 3 -- x"), 20, 50).await.unwrap();
    assert_eq!((p.total, p.rows.len()), (21, 1));
    let p = db::fetch_table_page(&pool, &d, "t", Some("`a` < 0"), 0, 50).await.unwrap();
    assert_eq!((p.total, p.columns.len()), (0, 5));
    // 別の文はつなげない。SQL の誤りは DB のエラーで返り、プールはその後も使える
    for bad in ["1=1; DELETE FROM t", "1=1); DELETE FROM t; -- ", "nope = 1", "a ="] {
        assert!(db::fetch_table_page(&pool, &d, "t", Some(bad), 0, 50).await.is_err(), "{bad}");
    }

    // 長い値は表示用に切り詰める
    let p = db::fetch_table_page(&pool, &d, "t", None, 0, 1).await.unwrap();
    let body = p.rows[0][2].as_str().unwrap();
    assert_eq!(body.chars().count(), db::DISPLAY_LIMIT + 1);
    assert!(body.ends_with('…'));
    assert_eq!(p.rows[0][3], json!("<2000 bytes>"));
    assert_eq!(p.rows[0][4], Value::Null);

    // 更新・削除は主キーで特定する
    let key = by_key(&[("a", Some("5")), ("b", Some("k"))]);
    let n = db::update_row(&pool, &d, "t", &key, &map(&[("n", Some("42")), ("body", Some("x"))]))
        .await
        .unwrap();
    assert_eq!(n, 1);
    let r = run(&pool, Some(&d), "SELECT n, body FROM t WHERE a = 5").await;
    assert_eq!(r.rows[0], vec![json!(42), json!("x")]);

    // 一致しなければ 0 行
    let none = by_key(&[("a", Some("999")), ("b", Some("k"))]);
    assert_eq!(db::delete_row(&pool, &d, "t", &none).await.unwrap(), 0);
    assert_eq!(db::delete_row(&pool, &d, "t", &key).await.unwrap(), 1);
    assert_eq!(db::fetch_table_page(&pool, &d, "t", None, 0, 1).await.unwrap().total, 119);

    // 主キーの重複は DB のエラー
    let dup = map(&[("a", Some("1")), ("b", Some("k"))]);
    assert!(db::insert_row(&pool, &d, "t", &dup).await.is_err());
    // 数値列に数値でない文字列（厳格モードならエラー）
    let bad = map(&[("a", Some("abc")), ("b", Some("z"))]);
    assert!(db::insert_row(&pool, &d, "t", &bad).await.is_err());
}

#[tokio::test]
async fn live_export_import() {
    let Some((pool, d)) = setup("transfer").await else { return };
    run(&pool, Some(&d), TYPES_TABLE).await;
    run(&pool, Some(&d), TYPES_ROW).await;
    // まとめて INSERT する単位（1000 行）を超える件数
    run(
        &pool,
        Some(&d),
        "INSERT INTO types (id, vc, bl) SELECT seq, CONCAT('row', seq), UNHEX(HEX(seq)) FROM seq_2_to_2600",
    )
    .await;

    let file = tmp("types.ndjson");
    let r = transfer::export_table(&pool, &d, "types", &file).await.unwrap();
    assert_eq!(r.rows, 2600);

    run(&pool, Some(&d), "CREATE TABLE copy LIKE types").await;
    let r = transfer::import_table(&pool, &d, "copy", &file, Some(1000)).await.unwrap();
    assert_eq!(r.rows, 2600);

    // 元と写しが同じ内容（全列）
    let diff = run(
        &pool,
        Some(&d),
        "SELECT COUNT(*) FROM (SELECT * FROM types EXCEPT SELECT * FROM copy) x",
    )
    .await;
    assert_eq!(diff.rows[0][0], json!(0));
    let a = run(&pool, Some(&d), "SELECT * FROM types WHERE id = 1").await;
    let b = run(&pool, Some(&d), "SELECT * FROM copy WHERE id = 1").await;
    assert_eq!(a.rows, b.rows);

    // 途中で失敗したとき：0（分けない）なら全体が戻る
    let bad = tmp("bad.ndjson");
    let mut lines: String = (1..=25).map(|i| format!("{{\"id\": {i}, \"vc\": \"a\"}}\n")).collect();
    lines.push_str("{\"id\": 26}\n");
    std::fs::write(&bad, lines).unwrap();
    run(&pool, Some(&d), "CREATE TABLE empty LIKE types").await;
    let err = transfer::import_table(&pool, &d, "empty", &bad, Some(0)).await.unwrap_err();
    assert!(err.contains("columnMismatch") && !err.contains("importPartial"), "{err}");
    let n = run(&pool, Some(&d), "SELECT COUNT(*) FROM empty").await;
    assert_eq!(n.rows[0][0], json!(0));
    // 10 行ごとにコミットするなら、20 行までは残り、残りは戻る。コミット済みの数と原因を返す
    let err = transfer::import_table(&pool, &d, "empty", &bad, Some(10)).await.unwrap_err();
    assert!(err.starts_with("@@importPartial\u{1f}20\u{1e}@@columnMismatch"), "{err:?}");
    let n = run(&pool, Some(&d), "SELECT COUNT(*) FROM empty").await;
    assert_eq!(n.rows[0][0], json!(20));
    // ちょうど割り切れる件数でも全件入る
    run(&pool, Some(&d), "TRUNCATE empty").await;
    let good = tmp("good.ndjson");
    std::fs::write(&good, (1..=30).map(|i| format!("{{\"id\": {i}}}\n")).collect::<String>()).unwrap();
    assert_eq!(transfer::import_table(&pool, &d, "empty", &good, Some(10)).await.unwrap().rows, 30);
    let n = run(&pool, Some(&d), "SELECT COUNT(*) FROM empty").await;
    assert_eq!(n.rows[0][0], json!(30));
    let _ = std::fs::remove_file(good);

    let _ = std::fs::remove_file(file);
    let _ = std::fs::remove_file(bad);
}

#[tokio::test]
async fn live_dump_restore() {
    let Some((pool, d)) = setup("dump").await else { return };
    run(&pool, Some(&d), "CREATE TABLE parent (id INT PRIMARY KEY, name VARCHAR(20))").await;
    run(
        &pool,
        Some(&d),
        "CREATE TABLE child (id INT PRIMARY KEY, parent_id INT, bin VARBINARY(4), \
         FOREIGN KEY (parent_id) REFERENCES parent(id))",
    )
    .await;
    run(&pool, Some(&d), "INSERT INTO parent VALUES (1, '親'), (2, 'b')").await;
    run(&pool, Some(&d), "INSERT INTO child VALUES (10, 1, 0x0001), (11, 2, NULL)").await;
    run(&pool, Some(&d), "CREATE VIEW v AS SELECT * FROM parent").await;

    let file = tmp("dump.zip");
    let r = transfer::dump_database(&pool, &d, &file).await.unwrap();
    assert_eq!((r.tables, r.rows), (2, 4));

    // 別の空の DB へ戻す（子が親より先に入っても外部キーで止まらない）
    let Some((_, to)) = setup("dump_to").await else { return };
    let r = transfer::restore_database(&pool, &to, &file).await.unwrap();
    assert_eq!((r.tables, r.rows), (2, 4));
    let a = run(&pool, Some(&d), "SELECT * FROM child ORDER BY id").await;
    let b = run(&pool, Some(&to), "SELECT * FROM child ORDER BY id").await;
    assert_eq!(a.rows, b.rows);
    let p = run(&pool, Some(&to), "SELECT name FROM parent WHERE id = 1").await;
    assert_eq!(p.rows[0][0], json!("親"));

    // 既にテーブルがあれば作らず、データを足す（主キーが重なれば失敗し、全体が戻る）
    let err = transfer::restore_database(&pool, &to, &file).await;
    assert!(err.is_err());
    let n = run(&pool, Some(&to), "SELECT COUNT(*) FROM parent").await;
    assert_eq!(n.rows[0][0], json!(2));

    let _ = std::fs::remove_file(file);
    run(&pool, None, &format!("DROP DATABASE `{to}`")).await;
}

#[tokio::test]
async fn live_objects() {
    let Some((pool, d)) = setup("objects").await else { return };
    run(&pool, Some(&d), "CREATE TABLE t (id INT PRIMARY KEY, n INT)").await;
    run(&pool, Some(&d), "CREATE VIEW v AS SELECT id FROM t").await;
    run(&pool, Some(&d), "CREATE PROCEDURE p() SELECT 1").await;
    run(&pool, Some(&d), "CREATE FUNCTION f() RETURNS INT DETERMINISTIC RETURN 1").await;
    run(&pool, Some(&d), "CREATE TRIGGER tr BEFORE INSERT ON t FOR EACH ROW SET NEW.n = 1").await;
    run(&pool, Some(&d), "CREATE EVENT ev ON SCHEDULE EVERY 1 DAY DISABLE DO SELECT 1").await;

    let l = objects::list_objects(&pool, &d).await.unwrap();
    assert_eq!(l.views, vec!["v"]);
    let routines: Vec<_> = l.routines.iter().map(|r| (r.name.as_str(), r.kind.as_str())).collect();
    assert_eq!(routines, vec![("f", "FUNCTION"), ("p", "PROCEDURE")]);
    assert_eq!(l.triggers, vec!["tr"]);
    assert_eq!(l.events, vec!["ev"]);
    assert!(l.errors.is_empty(), "{:?}", l.errors);

    let c = objects::count_objects(&pool).await.unwrap();
    let c = &c[&d];
    assert_eq!((c.views, c.routines, c.triggers, c.events), (1, 2, 1, 1));

    for (kind, name, needle) in [
        ("view", "v", "VIEW"),
        ("procedure", "p", "PROCEDURE"),
        ("function", "f", "FUNCTION"),
        ("trigger", "tr", "TRIGGER"),
        ("event", "ev", "EVENT"),
    ] {
        let def = objects::show_definition(&pool, &d, kind, name).await.unwrap();
        assert!(def.contains(needle), "{kind}: {def}");
        objects::drop_object(&pool, &d, kind, name).await.unwrap();
    }
    let l = objects::list_objects(&pool, &d).await.unwrap();
    assert!(l.views.is_empty() && l.routines.is_empty() && l.triggers.is_empty() && l.events.is_empty());
    assert!(objects::show_definition(&pool, &d, "table", "t").await.is_err());
}

/// mysql.proc が古い形のサーバー（mariadb-upgrade をしていない）でも、ルーチン以外は読める。
/// サーバー全体のシステムテーブルを壊すので、普段は走らせない。使い捨てのサーバーに対して
/// `cargo test live_objects_old_proc -- --ignored` で走らせる
#[tokio::test]
#[ignore = "mysql.proc を壊すので、使い捨てのサーバーでだけ走らせる"]
async fn live_objects_old_proc() {
    let Some((pool, d)) = setup("old_proc").await else { return };
    run(&pool, Some(&d), "CREATE TABLE t (id INT PRIMARY KEY, n INT)").await;
    run(&pool, Some(&d), "CREATE VIEW v AS SELECT id FROM t").await;
    run(&pool, Some(&d), "CREATE TRIGGER tr BEFORE INSERT ON t FOR EACH ROW SET NEW.n = 1").await;
    run(&pool, None, "ALTER TABLE mysql.proc DROP COLUMN aggregate").await;

    assert_eq!(db::list_tables(&pool, &d).await.unwrap(), vec!["t", "v"]);
    assert!(!db::list_columns(&pool, &d, "v").await.unwrap().is_empty());
    assert!(db::list_columns(&pool, &d, "nope").await.is_err());
    let l = objects::list_objects(&pool, &d).await.unwrap();
    assert_eq!((l.views, l.triggers), (vec!["v".to_string()], vec!["tr".to_string()]));
    assert!(l.routines.is_empty());
    assert_eq!(l.errors.len(), 1, "{:?}", l.errors);
    assert!(l.errors[0].contains("mysql.proc"), "{:?}", l.errors);

    let c = objects::count_objects(&pool).await.unwrap();
    assert_eq!((c[&d].views, c[&d].routines, c[&d].triggers), (1, 0, 1));
}

#[tokio::test]
async fn live_users() {
    let Some((pool, d)) = setup("users").await else { return };
    run(&pool, Some(&d), "CREATE TABLE t (id INT)").await;
    let user = "okz'live";
    let host = "%";
    let _ = users::drop_user(&pool, user, host).await;

    users::create_user(&pool, user, host, Some("p'w\\d")).await.unwrap();
    assert!(users::list_users(&pool)
        .await
        .unwrap()
        .iter()
        .any(|u| u.user == user && u.host == host));

    let privs = vec!["select".to_string(), "INSERT".to_string()];
    users::grant(&pool, user, host, &privs, &format!("{d}.*"), false).await.unwrap();
    users::grant(&pool, user, host, &["UPDATE".to_string()], &format!("{d}.t"), true)
        .await
        .unwrap();
    let g = users::show_grants(&pool, user, host).await.unwrap().join("\n");
    assert!(g.contains(&format!("GRANT SELECT, INSERT ON `{d}`.*")), "{g}");
    assert!(g.contains(&format!("GRANT UPDATE ON `{d}`.`t`")) && g.contains("WITH GRANT OPTION"), "{g}");

    users::revoke(&pool, user, host, &["INSERT".to_string()], &format!("{d}.*")).await.unwrap();
    let g = users::show_grants(&pool, user, host).await.unwrap().join("\n");
    assert!(g.contains(&format!("GRANT SELECT ON `{d}`.*")), "{g}");

    // 作ったユーザーでパスワード（引用符・バックスラッシュ入り）でログインできる
    let (h, p) = target().unwrap();
    let mut cfg = config("p'w\\d");
    cfg.username = user.into();
    db::test_connection(&cfg, &h, p).await.unwrap();

    users::drop_user(&pool, user, host).await.unwrap();
    assert!(!users::list_users(&pool).await.unwrap().iter().any(|u| u.user == user));
}

/// 照合順序が _bin の文字列列と JSON 列は、sqlx が BLOB・VARBINARY と名付けるが、文字列として扱う
#[tokio::test]
async fn live_binary_collation_text() {
    let Some((pool, d)) = setup("bincoll").await else { return };
    run(
        &pool,
        Some(&d),
        "CREATE TABLE p (id INT PRIMARY KEY, js JSON, vb VARCHAR(10) COLLATE utf8mb4_bin, \
         tb TEXT COLLATE utf8mb4_bin, bl BLOB, ctl VARBINARY(4))",
    )
    .await;
    run(&pool, Some(&d), "INSERT INTO p VALUES (1, '[1]', 'Ab', '日本', 'utf8', 0x410042)").await;

    // クエリパッド：型が分からないので、中身が文字列として読めれば文字列
    let want = vec![json!(1), json!("[1]"), json!("Ab"), json!("日本"), json!("utf8"), json!("QQBC")];
    assert_eq!(run(&pool, Some(&d), "SELECT * FROM p").await.rows[0], want);
    // テーブル画面：SHOW COLUMNS で型が分かるので、本当のバイナリ列は常に base64
    let page = vec![json!(1), json!("[1]"), json!("Ab"), json!("日本"), json!("dXRmOA=="), json!("QQBC")];
    assert_eq!(db::fetch_table_page(&pool, &d, "p", None, 0, 10).await.unwrap().rows[0], page);

    // 表の中の編集：表示した文字列を書き戻しても変わらない
    let key = by_key(&[("id", Some("1"))]);
    db::update_row(&pool, &d, "p", &key, &map(&[("vb", Some("Ab")), ("js", Some("[1]"))]))
        .await
        .unwrap();
    assert_eq!(run(&pool, Some(&d), "SELECT * FROM p").await.rows[0], want);

    // エクスポート → インポートで同じバイト列に戻る
    let file = tmp("bincoll.ndjson");
    transfer::export_table(&pool, &d, "p", &file).await.unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("\"vb\":\"Ab\"") && text.contains("\"ctl\":{\"$binary\":\"QQBC\"}"), "{text}");
    run(&pool, Some(&d), "CREATE TABLE q LIKE p").await;
    transfer::import_table(&pool, &d, "q", &file, None).await.unwrap();
    let diff = run(&pool, Some(&d), "SELECT COUNT(*) FROM (SELECT * FROM p EXCEPT SELECT * FROM q) x").await;
    assert_eq!(diff.rows[0][0], json!(0));
    let _ = std::fs::remove_file(file);
}

#[tokio::test]
async fn live_drop_and_truncate_table() {
    let Some((pool, d)) = setup("droptable").await else { return };
    run(&pool, Some(&d), "CREATE TABLE `a``b` (id INT PRIMARY KEY)").await;
    run(&pool, Some(&d), "INSERT INTO `a``b` VALUES (1), (2)").await;
    db::truncate_table(&pool, &d, "a`b").await.unwrap();
    assert_eq!(db::fetch_table_page(&pool, &d, "a`b", None, 0, 10).await.unwrap().total, 0);
    db::drop_table(&pool, &d, "a`b").await.unwrap();
    assert!(db::list_tables(&pool, &d).await.unwrap().is_empty());
    assert!(db::drop_table(&pool, &d, "a`b").await.is_err());
}

// ---- SSH トンネル（OKZRDB_TEST_SSH=127.0.0.1:2222 があるときだけ） ----

fn ssh_target() -> Option<(String, u16)> {
    let v = std::env::var("OKZRDB_TEST_SSH").ok()?;
    let (h, p) = v.rsplit_once(':')?;
    Some((h.to_string(), p.parse().ok()?))
}

/// SSH 経由の接続設定。DB は SSH サーバーから見た 127.0.0.1:3306（test-db.sh の pod）
fn ssh_config(password: &str, key_file: &str, fingerprint: Option<String>) -> Option<ConnectionConfig> {
    let (host, port) = ssh_target()?;
    let mut cfg = config(&self::password());
    cfg.host = "127.0.0.1".into();
    cfg.port = 3306;
    cfg.ssh = Some(crate::ssh::SshConfig {
        host,
        port,
        username: "okz".into(),
        password: password.into(),
        key_file: key_file.into(),
        host_key_fingerprint: fingerprint,
    });
    Some(cfg)
}

fn test_key() -> String {
    let base = std::env::var("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(std::env::var("HOME").unwrap()).join(".cache"));
    base.join("okzrdb-test/id_ed25519").display().to_string()
}

#[tokio::test]
async fn live_ssh_password_and_tofu() {
    let Some(cfg) = ssh_config("okzrdb-test", "", None) else { return };
    let (host, port, tunnel) = crate::ssh::open_route(&cfg).await.unwrap();
    let tunnel = tunnel.expect("トンネルが張られていない");
    assert_eq!(host, "127.0.0.1");
    assert!(tunnel.host_key_fingerprint.len() > 10);
    let version = db::test_connection(&cfg, &host, port).await.unwrap();
    assert!(version.contains("MariaDB"));
    let fingerprint = tunnel.host_key_fingerprint.clone();
    drop(tunnel);

    // 記録済みと同じホストキーなら通る
    let same = ssh_config("okzrdb-test", "", Some(fingerprint)).unwrap();
    assert!(crate::ssh::open_route(&same).await.is_ok());

    // 記録と違えば拒否する
    let changed = ssh_config("okzrdb-test", "", Some("SHA256:different".into())).unwrap();
    let err = crate::ssh::open_route(&changed).await.err().unwrap();
    assert_eq!(err, crate::ssh::HOST_KEY_CHANGED);

    // パスワードの誤り・認証情報なし
    let wrong = ssh_config("wrong", "", None).unwrap();
    assert!(crate::ssh::open_route(&wrong).await.is_err());
    // 鍵ファイルもパスワードも空のとき（SSH エージェント）は live_ssh_agent で確かめる
}

/// SSH はつながるが、SSH サーバーから DB（転送先）に届かないときは、到達確認の段階で原因を返す
#[tokio::test]
async fn live_ssh_target_unreachable() {
    let Some(mut cfg) = ssh_config("okzrdb-test", "", None) else { return };
    cfg.port = 1; // 何も待ち受けていないポート
    let err = crate::ssh::open_route(&cfg).await.err().unwrap();
    assert!(err.starts_with("@@tunnelTargetFailed\u{1f}127.0.0.1:1\u{1f}"), "{err}");
}

/// 直接接続でも、到達確認の段階で届かないことを返す
#[tokio::test]
async fn live_direct_unreachable() {
    let Some(mut cfg) = ssh_config("okzrdb-test", "", None) else { return };
    cfg.ssh = None;
    cfg.port = 1;
    let err = crate::ssh::open_route(&cfg).await.err().unwrap();
    assert!(err.starts_with("@@tcpFailed\u{1f}127.0.0.1:1\u{1f}"), "{err}");
}

#[tokio::test]
async fn live_ssh_key_and_traffic() {
    let Some(cfg) = ssh_config("", &test_key(), None) else { return };
    let (host, port, tunnel) = crate::ssh::open_route(&cfg).await.unwrap();
    let _tunnel = tunnel.unwrap();
    let pool = db::open_pool(&cfg, &host, port).await.unwrap();

    let d = "okzrdb_live_ssh";
    run(&pool, None, &format!("DROP DATABASE IF EXISTS `{d}`")).await;
    run(&pool, None, &format!("CREATE DATABASE `{d}`")).await;
    run(&pool, Some(d), "CREATE TABLE big (id INT PRIMARY KEY, body LONGBLOB)").await;
    // 1 行 4 MiB を数行。トンネルの中継でバイト列が壊れないこと
    run(&pool, Some(d), "INSERT INTO big SELECT seq, RANDOM_BYTES(1024) FROM seq_1_to_4").await;
    run(&pool, Some(d), "UPDATE big SET body = REPEAT(body, 4096)").await;
    let r = run(&pool, Some(d), "SELECT SUM(LENGTH(body)), MD5(GROUP_CONCAT(MD5(body) ORDER BY id)) FROM big").await;
    assert_eq!(r.rows[0][0], json!("16777216"));
    let checksum = r.rows[0][1].clone();

    // エクスポート（全体がトンネルを通る）→ 別テーブルへインポート → 同じ中身
    let file = tmp("ssh-big.ndjson");
    transfer::export_table(&pool, d, "big", &file).await.unwrap();
    run(&pool, Some(d), "CREATE TABLE copy LIKE big").await;
    transfer::import_table(&pool, d, "copy", &file, None).await.unwrap();
    let r = run(&pool, Some(d), "SELECT MD5(GROUP_CONCAT(MD5(body) ORDER BY id)) FROM copy").await;
    assert_eq!(r.rows[0][0], checksum);
    let _ = std::fs::remove_file(file);

    // プールの上限（4）を超える同時実行
    let jobs: Vec<_> = (0..8)
        .map(|i| {
            let pool = pool.clone();
            tokio::spawn(async move { db::execute(&pool, None, &format!("SELECT {i}, SLEEP(0.2)")).await })
        })
        .collect();
    for (i, j) in jobs.into_iter().enumerate() {
        assert_eq!(j.await.unwrap().unwrap().rows[0][0], json!(i));
    }
    run(&pool, None, &format!("DROP DATABASE `{d}`")).await;
}

/// バイナリ列：表の中では書き込めない。バイナリの主キーでも行を指して更新・削除できる
#[tokio::test]
async fn live_binary_columns_in_table() {
    let Some((pool, d)) = setup("binedit").await else { return };
    run(&pool, Some(&d), "CREATE TABLE u (id BINARY(16) PRIMARY KEY, body BLOB, flag BIT(1), note VARCHAR(10))").await;
    run(&pool, Some(&d), "INSERT INTO u VALUES (UNHEX('00112233445566778899AABBCCDDEEFF'), 0x00, b'1', 'a'), (0x41, NULL, b'0', 'b')").await;

    let p = db::fetch_table_page(&pool, &d, "u", None, 0, 10).await.unwrap();
    assert_eq!(p.binary_columns, vec!["id", "body", "flag"]);
    let ids: Vec<_> = p.rows.iter().map(|r| r[0].clone()).collect();
    // 主キーのバイナリも base64（中身が文字列として読める 0x41... でも base64）
    assert!(ids.contains(&json!("ABEiM0RVZneImaq7zN3u/w==")), "{ids:?}");
    assert!(ids.contains(&json!("QQAAAAAAAAAAAAAAAAAAAA==")), "{ids:?}");

    // 主キーが base64 でも行を指せる
    let key = by_key(&[("id", Some("ABEiM0RVZneImaq7zN3u/w=="))]);
    assert_eq!(db::update_row(&pool, &d, "u", &key, &map(&[("note", Some("z"))])).await.unwrap(), 1);
    let r = run(&pool, Some(&d), "SELECT note FROM u WHERE id = UNHEX('00112233445566778899AABBCCDDEEFF')").await;
    assert_eq!(r.rows[0][0], json!("z"));

    // バイナリ列への書き込みは止める（追加・更新とも）
    let err = db::update_row(&pool, &d, "u", &key, &map(&[("body", Some("AA=="))])).await.unwrap_err();
    assert!(err.contains("binaryNotEditable"), "{err}");
    let err = db::insert_row(&pool, &d, "u", &map(&[("id", Some("x")), ("note", Some("c"))])).await.unwrap_err();
    assert!(err.contains("binaryNotEditable"), "{err}");

    let key2 = by_key(&[("id", Some("QQAAAAAAAAAAAAAAAAAAAA=="))]);
    assert_eq!(db::delete_row(&pool, &d, "u", &key2).await.unwrap(), 1);
    assert_eq!(db::fetch_table_page(&pool, &d, "u", None, 0, 10).await.unwrap().total, 1);
}

/// 主キーがないとき：NOT NULL の UNIQUE キー、それもなければ行のハッシュで行を指す
#[tokio::test]
async fn live_row_key_without_primary() {
    let Some((pool, d)) = setup("rowkey").await else { return };

    // NULL を入れられる UNIQUE（maybe）は使わず、NOT NULL の UNIQUE（code）を使う
    run(&pool, Some(&d), "CREATE TABLE u (code VARCHAR(10) NOT NULL, maybe INT, v INT, UNIQUE KEY uk_maybe (maybe), UNIQUE KEY uk_code (code))").await;
    run(&pool, Some(&d), "INSERT INTO u VALUES ('a', NULL, 1), ('b', NULL, 2)").await;
    let p = db::fetch_table_page(&pool, &d, "u", None, 0, 10).await.unwrap();
    assert_eq!(p.row_key, db::RowKey::Unique { name: "uk_code".into(), columns: vec!["code".into()] });
    assert_eq!(db::update_row(&pool, &d, "u", &by_key(&[("code", Some("b"))]), &map(&[("v", Some("9"))])).await.unwrap(), 1);
    let r = run(&pool, Some(&d), "SELECT v FROM u ORDER BY code").await;
    assert_eq!(r.rows, vec![vec![json!(1)], vec![json!(9)]]);
    // キーでない列の組では指せない
    let err = db::delete_row(&pool, &d, "u", &by_key(&[("v", Some("1"))])).await.unwrap_err();
    assert!(err.contains("rowKeyMismatch"), "{err}");
    assert!(db::delete_row(&pool, &d, "u", &db::RowRef::Hash { hash: "x".into() }).await.is_err());

    // キーがまったくない：行のハッシュ。長い値・BLOB・浮動小数・NULL を含んでも指せる
    run(&pool, Some(&d), "CREATE TABLE h (f FLOAT, body TEXT, bin BLOB, n INT)").await;
    let long = "x".repeat(db::DISPLAY_LIMIT + 10);
    run(
        &pool,
        Some(&d),
        &format!("INSERT INTO h VALUES (1.1, '{long}', 0x00FF, NULL), (1.1, '{long}', 0x00FF, NULL), (2.5, 'b', NULL, 7)"),
    )
    .await;
    let p = db::fetch_table_page(&pool, &d, "h", None, 0, 10).await.unwrap();
    assert_eq!(p.row_key, db::RowKey::RowHash);
    assert_eq!(p.columns.len(), 4);
    assert!(p.rows.iter().all(|r| r.len() == 4), "ハッシュの列が行に残っている");
    let hashes = p.row_hashes.clone().unwrap();
    assert_eq!(hashes.len(), 3);
    // 全列が同じ 2 行は同じハッシュ
    assert_eq!(hashes[0], hashes[1]);
    assert_ne!(hashes[0], hashes[2]);

    // 同じ値の 2 行のうち 1 行だけが変わる
    let first = db::RowRef::Hash { hash: hashes[0].clone() };
    assert_eq!(db::update_row(&pool, &d, "h", &first, &map(&[("n", Some("1"))])).await.unwrap(), 1);
    let r = run(&pool, Some(&d), "SELECT COUNT(*) FROM h WHERE n = 1").await;
    assert_eq!(r.rows[0][0], json!(1));
    // 変わった後の古いハッシュで、もう 1 行（まだ同じ値）が指せる。3 回目はもう無い
    assert_eq!(db::delete_row(&pool, &d, "h", &first).await.unwrap(), 1);
    assert_eq!(db::delete_row(&pool, &d, "h", &first).await.unwrap(), 0);
    // キーで指そうとしても拒否する
    assert!(db::delete_row(&pool, &d, "h", &by_key(&[("n", Some("7"))])).await.is_err());
    let r = run(&pool, Some(&d), "SELECT COUNT(*) FROM h").await;
    assert_eq!(r.rows[0][0], json!(2));
}

/// 鍵ファイルもパスワードも空なら SSH エージェントを使う。テスト専用のエージェントを起動して確かめる。
/// SSH_AUTH_SOCK を書き換えるので、エージェントを使うテストはこれ 1 つにする
#[tokio::test]
async fn live_ssh_agent() {
    use std::process::Command;
    let Some(cfg) = ssh_config("", "", None) else { return };
    let dir = PathBuf::from("/tmp").join(format!("okzrdb-agent-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let sock = dir.join("sock");
    let out = Command::new("ssh-agent").arg("-s").arg("-a").arg(&sock).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let pid = text
        .split("SSH_AGENT_PID=")
        .nth(1)
        .and_then(|r| r.split(';').next())
        .expect("ssh-agent の PID が読めない")
        .to_string();

    // SAFETY 相当：環境変数を変えるのはこのテストだけ
    std::env::set_var("SSH_AUTH_SOCK", &sock);

    // 鍵の無いエージェント
    let err = crate::ssh::open_route(&cfg).await.err().unwrap();
    assert!(err.contains("sshAgentNoKeys"), "{err}");

    // テスト用の鍵を入れると、それで認証できる（秘密鍵はエージェントの中だけ）
    let added = Command::new("ssh-add").arg(test_key()).env("SSH_AUTH_SOCK", &sock).output().unwrap();
    assert!(added.status.success(), "{}", String::from_utf8_lossy(&added.stderr));
    let (host, port, tunnel) = crate::ssh::open_route(&cfg).await.unwrap();
    assert!(tunnel.is_some());
    assert!(db::test_connection(&cfg, &host, port).await.unwrap().contains("MariaDB"));

    // 別のユーザーでは、エージェントの鍵が受け付けられず失敗する
    let mut other = cfg.clone();
    other.ssh.as_mut().unwrap().username = "nobody".into();
    assert!(crate::ssh::open_route(&other).await.is_err());

    // エージェントが無い
    let _ = Command::new("kill").arg(&pid).status();
    std::env::set_var("SSH_AUTH_SOCK", dir.join("missing"));
    let err = crate::ssh::open_route(&cfg).await.err().unwrap();
    assert!(err.contains("sshAgentUnavailable"), "{err}");
    let _ = std::fs::remove_dir_all(dir);
}

/// クエリの結果の編集：書き込み先が決まり、その指し方で行を更新できる（大きな整数のキーも丸めない）
#[tokio::test]
async fn live_query_result_edit() {
    let Some((pool, d)) = setup("edit").await else { return };
    run(&pool, Some(&d), "CREATE TABLE t (id BIGINT PRIMARY KEY, name VARCHAR(20))").await;
    run(&pool, Some(&d), "INSERT INTO t VALUES (9007199254740992, 'a'), (9007199254740993, 'b')").await;
    run(&pool, Some(&d), "CREATE VIEW v AS SELECT * FROM t").await;
    let (host, port) = target().unwrap();
    let session = crate::db::open(&config(&password()), &host, port).await.unwrap();
    let kind = DbKind::Mariadb;

    let sql = "SELECT name, id FROM t WHERE name = 'b'";
    let r = session.execute(Some(&d), sql).await.unwrap();
    assert_eq!(r.rows, vec![vec![json!("b"), json!("9007199254740993")]]);
    let e = crate::db::editable::edit_target(&*session, kind, Some(&d), sql, &r).await.unwrap();
    assert_eq!((e.database.as_str(), e.table.as_str(), e.columns.join(",")), (d.as_str(), "t", "name,id".to_string()));
    let key = by_key(&[("id", r.rows[0][1].as_str())]);
    assert_eq!(session.update_row(&e.database, &e.table, &key, &map(&[("name", Some("c"))])).await.unwrap(), 1);
    let r = session.execute(Some(&d), "SELECT name FROM t ORDER BY id").await.unwrap();
    assert_eq!(r.rows, vec![vec![json!("a")], vec![json!("c")]]);

    // キーが無い・ビュー（キーを持たない）・DB を選んでいないときは編集できない
    for (db, sql) in [(Some(d.as_str()), "SELECT name FROM t"), (Some(d.as_str()), "SELECT * FROM v"), (None, sql)] {
        let r = session.execute(Some(&d), sql).await.unwrap();
        assert_eq!(crate::db::editable::edit_target(&*session, kind, db, sql, &r).await, None, "{sql}");
    }
    session.close().await;
}
