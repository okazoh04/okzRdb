//! 実際の PostgreSQL に当てる結合テスト。
//!
//! 環境変数 OKZRDB_TEST_PG（例: `127.0.0.1:5432`）があるときだけ動く。無ければ何もせず通る。
//! ユーザーは postgres、パスワードは OKZRDB_TEST_PASSWORD（既定 `okzrdb-test`）、データベースは okzrdb_test。
//! サーバーは `scripts/test-db.sh start` で立てる。
//!
//!   OKZRDB_TEST_PG=127.0.0.1:5432 cargo test --manifest-path src-tauri/Cargo.toml live_pg_
//!
//! テストごとに専用のスキーマ（okzrdb_live_<名前>）を作り直すので、並列に走らせてよい。

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::{json, Value};
use sqlx::postgres::PgPool;

use crate::db::postgres::query as pg;
use crate::db::postgres::{objects, transfer, users};
use crate::db::{ConnectionConfig, DbKind, QueryResult, RowKey, RowRef};

fn target() -> Option<(String, u16)> {
    let v = std::env::var("OKZRDB_TEST_PG").ok()?;
    let (h, p) = v.rsplit_once(':')?;
    Some((h.to_string(), p.parse().ok()?))
}

fn password() -> String {
    std::env::var("OKZRDB_TEST_PASSWORD").unwrap_or_else(|_| "okzrdb-test".into())
}

fn config(password: &str) -> ConnectionConfig {
    ConnectionConfig {
        id: "live-pg".into(),
        name: "live-pg".into(),
        kind: DbKind::Postgres,
        environment: "development".into(),
        host: "unused".into(),
        port: 0,
        username: "postgres".into(),
        password: password.into(),
        database: Some("okzrdb_test".into()),
        tls: false,
        ssh: None,
    }
}

/// テスト用のスキーマを作り直してプールを返す。OKZRDB_TEST_PG が無ければ None
async fn setup(name: &str) -> Option<(PgPool, String)> {
    let (host, port) = target()?;
    let pool = pg::open_pool(&config(&password()), &host, port).await.expect("接続できない");
    let schema = format!("okzrdb_live_{name}");
    run(&pool, None, &format!("DROP SCHEMA IF EXISTS \"{schema}\" CASCADE; CREATE SCHEMA \"{schema}\"")).await;
    Some((pool, schema))
}

async fn run(pool: &PgPool, schema: Option<&str>, sql: &str) -> QueryResult {
    pg::execute(pool, schema, sql).await.unwrap_or_else(|e| panic!("{sql}\n  → {e}"))
}

async fn scalar(pool: &PgPool, schema: &str, sql: &str) -> Value {
    run(pool, Some(schema), sql).await.rows[0][0].clone()
}

fn tmp(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("okzrdb-live-pg-{}-{name}", std::process::id()))
}

fn map(pairs: &[(&str, Option<&str>)]) -> BTreeMap<String, Option<String>> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.map(|s| s.to_string()))).collect()
}

fn by_key(pairs: &[(&str, Option<&str>)]) -> RowRef {
    RowRef::Key { values: map(pairs) }
}

const TYPES_TABLE: &str = "CREATE TABLE types (
    id int PRIMARY KEY,
    i_neg int, big bigint, small smallint,
    f real, d double precision, nm numeric(10,3), b boolean,
    ts timestamp, dte date, tm time,
    vc varchar(50), txt text, js jsonb, arr int[], u uuid, by bytea, nul text
)";
const TYPES_ROW: &str = "INSERT INTO types VALUES (
    1, -5, 9223372036854775807, 32767,
    1.5, 2.25, 12.345, true,
    '2024-01-02 03:04:05', '2024-01-02', '12:34:56',
    '日本語 ''quote''', 'long', '{\"a\": [1, 2]}', '{1,2,3}', '00112233-4455-6677-8899-aabbccddeeff', '\\x00ff10', NULL
)";

#[tokio::test]
async fn live_pg_connection() {
    let Some((host, port)) = target() else { return };
    let version = crate::db::test_connection(&config(&password()), &host, port).await.unwrap();
    assert!(version.contains("PostgreSQL"), "{version}");
    let err = crate::db::test_connection(&config("wrong-password"), &host, port).await.unwrap_err();
    assert!(err.contains("password authentication failed"), "{err}");

    // 種類で振り分ける入口から、Session として使える
    let session = crate::db::open(&config(&password()), &host, port).await.unwrap();
    assert!(session.list_databases().await.unwrap().iter().any(|s| s == "public"));
    assert_eq!(session.execute(None, "SELECT 1 + 1").await.unwrap().rows, vec![vec![json!(2)]]);
    session.close().await;

    // database が空なら postgres に入る
    let mut cfg = config(&password());
    cfg.database = None;
    let pool = pg::open_pool(&cfg, &host, port).await.unwrap();
    assert_eq!(run(&pool, None, "SELECT current_database()").await.rows[0][0], json!("postgres"));
}

#[tokio::test]
async fn live_pg_lists_and_types() {
    let Some((pool, s)) = setup("types").await else { return };
    run(&pool, Some(&s), TYPES_TABLE).await;
    run(&pool, Some(&s), TYPES_ROW).await;
    run(&pool, Some(&s), "CREATE VIEW v AS SELECT id FROM types").await;

    assert!(pg::list_schemas(&pool).await.unwrap().contains(&s));
    assert!(!pg::list_schemas(&pool).await.unwrap().iter().any(|n| n.starts_with("pg_toast")));
    assert_eq!(pg::list_tables(&pool, &s).await.unwrap(), vec!["types", "v"]);
    assert_eq!(pg::list_columns(&pool, &s, "v").await.unwrap(), vec!["id"]);
    assert!(pg::list_columns(&pool, &s, "nope").await.is_err());

    let r = run(&pool, Some(&s), "SELECT * FROM types").await;
    let row: BTreeMap<_, _> = r.columns.iter().cloned().zip(r.rows[0].iter().cloned()).collect();
    let expect = [
        ("id", json!(1)),
        ("i_neg", json!(-5)),
        ("big", json!("9223372036854775807")),
        ("small", json!(32767)),
        ("f", json!(1.5)),
        ("d", json!(2.25)),
        ("nm", json!("12.345")),
        ("b", json!(true)),
        ("ts", json!("2024-01-02 03:04:05")),
        ("dte", json!("2024-01-02")),
        ("tm", json!("12:34:56")),
        ("vc", json!("日本語 'quote'")),
        ("txt", json!("long")),
        ("js", json!("{\"a\": [1, 2]}")),
        ("arr", json!("{1,2,3}")),
        ("u", json!("00112233-4455-6677-8899-aabbccddeeff")),
        ("by", json!("AP8Q")),
        ("nul", Value::Null),
    ];
    for (k, v) in expect {
        assert_eq!(row[k], v, "列 {k}");
    }
    // NaN は JSON の数値にできないので文字列
    assert_eq!(run(&pool, None, "SELECT 'NaN'::float8").await.rows[0][0], json!("NaN"));
}

#[tokio::test]
async fn live_pg_execute() {
    let Some((pool, s)) = setup("exec").await else { return };
    let r = run(&pool, Some(&s), "CREATE TABLE t (id serial PRIMARY KEY, v int)").await;
    assert_eq!(r.affected_rows, Some(0));
    let r = run(&pool, Some(&s), "INSERT INTO t (v) VALUES (1), (2), (3)").await;
    assert_eq!(r.affected_rows, Some(3));
    let r = run(&pool, Some(&s), "UPDATE t SET v = v + 1 WHERE v >= 2").await;
    assert_eq!(r.affected_rows, Some(2));
    // 最後の文が行を返せばその行、変更なら影響行数
    let r = run(&pool, Some(&s), "DELETE FROM t WHERE v = 1; SELECT v FROM t ORDER BY v").await;
    assert_eq!(r.rows, vec![vec![json!(3)], vec![json!(4)]]);
    let r = run(&pool, Some(&s), "SELECT 1; UPDATE t SET v = v + 10 WHERE v = 3").await;
    assert_eq!(r.affected_rows, Some(1));

    // スキーマを選ばない実行には、前の search_path が残らない（接続を閉じているため）
    let err = pg::execute(&pool, None, "SELECT * FROM t").await.unwrap_err();
    assert!(err.contains("does not exist"), "{err}");
    let r = run(&pool, None, &format!("SELECT count(*) FROM \"{s}\".t")).await;
    assert_eq!(r.rows[0][0], json!(2));

    // 行数の上限で打ち切る
    let r = run(&pool, None, "SELECT generate_series(1, 6000)").await;
    assert_eq!(r.rows.len(), crate::db::MAX_ROWS);
    assert!(r.truncated);
    // 打ち切った後も、プールは使える
    assert_eq!(run(&pool, None, "SELECT 1").await.rows[0][0], json!(1));
}

#[tokio::test]
async fn live_pg_table_page_and_rows() {
    let Some((pool, s)) = setup("rows").await else { return };
    run(&pool, Some(&s), "CREATE TABLE defaults_only (id int GENERATED ALWAYS AS IDENTITY PRIMARY KEY, n int DEFAULT 42)").await;
    assert_eq!(pg::insert_row(&pool, &s, "defaults_only", &map(&[])).await.unwrap(), 1);
    let defaults = run(&pool, Some(&s), "SELECT id, n FROM defaults_only").await;
    assert_eq!(defaults.rows[0], vec![json!(1), json!(42)]);

    run(&pool, Some(&s), "CREATE TABLE t (id int PRIMARY KEY, n int, flag boolean, at date, body text, bin bytea)").await;
    run(&pool, Some(&s), "INSERT INTO t (id, n) SELECT g, g * 10 FROM generate_series(1, 5) g").await;

    let p = pg::fetch_table_page(&pool, &s, "t", None, 0, 2).await.unwrap();
    assert_eq!(p.columns, vec!["id", "n", "flag", "at", "body", "bin"]);
    assert_eq!(p.total, 5);
    assert_eq!(p.rows.len(), 2);
    assert_eq!(p.row_key, RowKey::Primary { columns: vec!["id".into()] });
    assert_eq!(p.binary_columns, vec!["bin"]);

    // 絞り込み：件数もページ送りも条件に従う
    let p = pg::fetch_table_page(&pool, &s, "t", Some("where \"n\" >= 20 AND body IS NULL -- x"), 2, 50).await.unwrap();
    assert_eq!(p.total, 4);
    assert_eq!(p.rows.iter().map(|r| r[0].clone()).collect::<Vec<_>>(), vec![json!(4), json!(5)]);
    for bad in ["true; DELETE FROM t", "true); DELETE FROM t; --", "nope = 1", "n ="] {
        assert!(pg::fetch_table_page(&pool, &s, "t", Some(bad), 0, 50).await.is_err(), "{bad}");
    }

    // 値は文字列で送り、列の型に CAST する
    let added = pg::insert_row(&pool, &s, "t", &map(&[("id", Some("6")), ("n", Some("60")), ("flag", Some("true")), ("at", Some("2024-05-06"))]))
        .await
        .unwrap();
    assert_eq!(added, 1);
    let n = pg::update_row(&pool, &s, "t", &by_key(&[("id", Some("6"))]), &map(&[("n", Some("61")), ("flag", Some("false"))]))
        .await
        .unwrap();
    assert_eq!(n, 1);
    // 値が変わらなくても一致した行を数える
    let n = pg::update_row(&pool, &s, "t", &by_key(&[("id", Some("6"))]), &map(&[("n", Some("61"))])).await.unwrap();
    assert_eq!(n, 1);
    let r = run(&pool, Some(&s), "SELECT n, flag, at FROM t WHERE id = 6").await;
    assert_eq!(r.rows[0], vec![json!(61), json!(false), json!("2024-05-06")]);

    // 編集した行も、キーの順のページに残る
    let p = pg::fetch_table_page(&pool, &s, "t", None, 0, 50).await.unwrap();
    assert_eq!(p.rows.iter().map(|r| r[0].clone()).collect::<Vec<_>>(), (1..=6).map(|i| json!(i)).collect::<Vec<_>>());

    // 長い文字列は先頭だけ。varchar の長さは CAST で黙って切り詰めず、エラーにする
    let long = "あ".repeat(crate::db::DISPLAY_LIMIT + 5);
    pg::update_row(&pool, &s, "t", &by_key(&[("id", Some("1"))]), &map(&[("body", Some(&long))])).await.unwrap();
    let p = pg::fetch_table_page(&pool, &s, "t", None, 0, 1).await.unwrap();
    let body = p.rows[0][4].as_str().unwrap();
    assert_eq!(body.chars().count(), crate::db::DISPLAY_LIMIT + 1);
    run(&pool, Some(&s), "CREATE TABLE short (id int PRIMARY KEY, c varchar(3))").await;
    let err = pg::insert_row(&pool, &s, "short", &map(&[("id", Some("1")), ("c", Some("abcdef"))])).await.unwrap_err();
    assert!(err.contains("too long"), "{err}");

    // 数値に変えられない値はエラー。バイナリ列は書かせない
    assert!(pg::insert_row(&pool, &s, "t", &map(&[("id", Some("x"))])).await.is_err());
    let err = pg::update_row(&pool, &s, "t", &by_key(&[("id", Some("1"))]), &map(&[("bin", Some("AA=="))]))
        .await
        .unwrap_err();
    assert_eq!(err, crate::errcode::coded("binaryNotEditable", &["bin"]));

    // 削除。無い行は 0、キーと合わない指定は拒否
    assert_eq!(pg::delete_row(&pool, &s, "t", &by_key(&[("id", Some("6"))])).await.unwrap(), 1);
    assert_eq!(pg::delete_row(&pool, &s, "t", &by_key(&[("id", Some("6"))])).await.unwrap(), 0);
    let err = pg::delete_row(&pool, &s, "t", &by_key(&[("n", Some("10"))])).await.unwrap_err();
    assert_eq!(err, crate::errcode::coded("rowKeyMismatch", &[]));
}

#[tokio::test]
async fn live_pg_row_key_without_primary() {
    let Some((pool, s)) = setup("rowkey").await else { return };
    // NOT NULL の一意キー
    run(&pool, Some(&s), "CREATE TABLE u (code text NOT NULL UNIQUE, opt int UNIQUE, n int)").await;
    run(&pool, Some(&s), "INSERT INTO u VALUES ('a', NULL, 1), ('b', NULL, 2)").await;
    let p = pg::fetch_table_page(&pool, &s, "u", None, 0, 10).await.unwrap();
    assert!(matches!(&p.row_key, RowKey::Unique { columns, .. } if columns == &vec!["code".to_string()]));
    assert_eq!(pg::update_row(&pool, &s, "u", &by_key(&[("code", Some("b"))]), &map(&[("n", Some("20"))])).await.unwrap(), 1);

    // キーが無ければ行のハッシュ。全列が同じ行は 1 行だけが変わる
    run(&pool, Some(&s), "CREATE TABLE h (a int, b text, f float8, bin bytea)").await;
    run(&pool, Some(&s), "INSERT INTO h VALUES (1, 'x', 0.1, '\\x00'), (1, 'x', 0.1, '\\x00'), (2, NULL, NULL, NULL)").await;
    let p = pg::fetch_table_page(&pool, &s, "h", None, 0, 10).await.unwrap();
    assert_eq!(p.row_key, RowKey::RowHash);
    let hashes = p.row_hashes.unwrap();
    assert_eq!(hashes[0], hashes[1]);
    assert_ne!(hashes[0], hashes[2]);
    let row = RowRef::Hash { hash: hashes[0].clone() };
    assert_eq!(pg::update_row(&pool, &s, "h", &row, &map(&[("a", Some("9"))])).await.unwrap(), 1);
    assert_eq!(scalar(&pool, &s, "SELECT count(*) FROM h WHERE a = 9").await, json!(1));
    // NULL の行もハッシュで指せる
    let row = RowRef::Hash { hash: hashes[2].clone() };
    assert_eq!(pg::delete_row(&pool, &s, "h", &row).await.unwrap(), 1);
    assert_eq!(pg::delete_row(&pool, &s, "h", &row).await.unwrap(), 0);

    // bytea の主キーは base64 で表示し、条件で decode する
    run(&pool, Some(&s), "CREATE TABLE b (id bytea PRIMARY KEY, note text)").await;
    run(&pool, Some(&s), "INSERT INTO b VALUES ('\\x00112233445566778899aabbccddeeff', 'a')").await;
    let p = pg::fetch_table_page(&pool, &s, "b", None, 0, 10).await.unwrap();
    let id = p.rows[0][0].as_str().unwrap().to_string();
    assert_eq!(id, "ABEiM0RVZneImaq7zN3u/w==");
    assert_eq!(pg::update_row(&pool, &s, "b", &by_key(&[("id", Some(&id))]), &map(&[("note", Some("z"))])).await.unwrap(), 1);
}

#[tokio::test]
async fn live_pg_export_import() {
    let Some((pool, s)) = setup("transfer").await else { return };
    run(&pool, Some(&s), TYPES_TABLE).await;
    run(&pool, Some(&s), TYPES_ROW).await;
    run(&pool, Some(&s), "INSERT INTO types (id, by, b) VALUES (2, '\\x', false), (3, NULL, NULL)").await;

    let file = tmp("types.ndjson");
    let r = transfer::export_table(&pool, &s, "types", &file).await.unwrap();
    assert_eq!(r.rows, 3);
    let first: Value = serde_json::from_str(std::fs::read_to_string(&file).unwrap().lines().next().unwrap()).unwrap();
    assert_eq!(first["by"], json!({"$binary": "AP8Q"}));
    assert_eq!(first["b"], json!(true));

    run(&pool, Some(&s), "CREATE TABLE copy (LIKE types INCLUDING ALL)").await;
    let r = transfer::import_table(&pool, &s, "copy", &file, None).await.unwrap();
    assert_eq!(r.rows, 3);
    let diff = scalar(&pool, &s, "SELECT count(*) FROM (SELECT * FROM types EXCEPT SELECT * FROM copy) x").await;
    assert_eq!(diff, json!(0));

    // 途中でコミット：2 行目で失敗したら 1 行目は残り、件数を伝える
    std::fs::write(&file, "{\"id\": 10}\n{\"id\": \"not a number\"}\n").unwrap();
    let err = transfer::import_table(&pool, &s, "copy", &file, Some(1)).await.unwrap_err();
    assert!(err.starts_with("@@importPartial\u{1f}1\u{1e}"), "{err}");
    assert_eq!(scalar(&pool, &s, "SELECT count(*) FROM copy WHERE id = 10").await, json!(1));
    // 全体を 1 トランザクションなら何も残らない
    std::fs::write(&file, "{\"id\": 11}\n{\"id\": \"x\"}\n").unwrap();
    assert!(transfer::import_table(&pool, &s, "copy", &file, None).await.is_err());
    assert_eq!(scalar(&pool, &s, "SELECT count(*) FROM copy WHERE id = 11").await, json!(0));

    // IDENTITY（ALWAYS）にも値を入れられ、シーケンスは最大値の後へ進む。生成列は飛ばす
    run(&pool, Some(&s), "CREATE TABLE ident (id int GENERATED ALWAYS AS IDENTITY PRIMARY KEY, n int, twice int GENERATED ALWAYS AS (n * 2) STORED)").await;
    std::fs::write(&file, "{\"id\": 5, \"n\": 1, \"twice\": 999}\n{\"id\": 7, \"n\": 2, \"twice\": 999}\n").unwrap();
    transfer::import_table(&pool, &s, "ident", &file, None).await.unwrap();
    run(&pool, Some(&s), "INSERT INTO ident (n) VALUES (3)").await;
    let r = run(&pool, Some(&s), "SELECT id, twice FROM ident ORDER BY id").await;
    assert_eq!(r.rows, vec![vec![json!(5), json!(2)], vec![json!(7), json!(4)], vec![json!(8), json!(6)]]);
    let _ = std::fs::remove_file(&file);
}

#[tokio::test]
async fn live_pg_dump_restore() {
    let Some((pool, s)) = setup("dump").await else { return };
    run(&pool, Some(&s), "CREATE TABLE parent (id serial PRIMARY KEY, name varchar(20) NOT NULL DEFAULT 'x', code text UNIQUE)").await;
    run(
        &pool,
        Some(&s),
        "CREATE TABLE child (id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, parent_id int REFERENCES parent(id), \
         price numeric(8,2) CHECK (price >= 0), total numeric GENERATED ALWAYS AS (price * 2) STORED, bin bytea)",
    )
    .await;
    run(&pool, Some(&s), "INSERT INTO parent (name, code) VALUES ('親', 'a'), ('b', NULL)").await;
    run(&pool, Some(&s), "INSERT INTO child (parent_id, price, bin) VALUES (1, 1.5, '\\x0001'), (2, 0, NULL)").await;
    run(&pool, Some(&s), "CREATE VIEW v AS SELECT * FROM parent").await;

    let file = tmp("dump.zip");
    let r = transfer::dump_schema(&pool, &s, &file).await.unwrap();
    assert_eq!((r.tables, r.rows), (2, 4));

    let to = format!("{s}_to");
    run(&pool, None, &format!("DROP SCHEMA IF EXISTS \"{to}\" CASCADE; CREATE SCHEMA \"{to}\"")).await;
    let r = transfer::restore_schema(&pool, &to, &file).await.unwrap();
    assert_eq!((r.tables, r.rows), (2, 4));
    let a = run(&pool, Some(&s), "SELECT * FROM child ORDER BY id").await;
    let b = run(&pool, Some(&to), "SELECT * FROM child ORDER BY id").await;
    assert_eq!(a.rows, b.rows);
    // 既定値・SERIAL（シーケンスは進んでいる）・一意・CHECK が戻っている
    run(&pool, Some(&to), "INSERT INTO parent (code) VALUES ('c')").await;
    assert_eq!(run(&pool, Some(&to), "SELECT id, name FROM parent WHERE code = 'c'").await.rows[0], vec![json!(3), json!("x")]);
    assert!(pg::execute(&pool, Some(&to), "INSERT INTO parent (code) VALUES ('a')").await.is_err());
    assert!(pg::execute(&pool, Some(&to), "INSERT INTO child (price) VALUES (-1)").await.is_err());
    run(&pool, Some(&to), "INSERT INTO child (price) VALUES (3)").await;
    // 生成列は戻し先で計算される（CHECK で失敗した INSERT もシーケンスを 1 つ使うので、id では探さない）
    assert_eq!(scalar(&pool, &to, "SELECT total FROM child WHERE price = 3").await, json!("6.00"));

    // 既にあるテーブルは作らず、データを足す（主キーが重なれば全体が戻る）
    let err = transfer::restore_schema(&pool, &to, &file).await.unwrap_err();
    assert!(err.contains("duplicate key"), "{err}");
    assert_eq!(scalar(&pool, &to, "SELECT count(*) FROM parent").await, json!(3));
    run(&pool, None, &format!("DROP SCHEMA \"{to}\" CASCADE")).await;
    let _ = std::fs::remove_file(&file);
}

#[tokio::test]
async fn live_pg_objects() {
    let Some((pool, s)) = setup("objects").await else { return };
    run(&pool, Some(&s), "CREATE TABLE t (id int PRIMARY KEY, n int); CREATE TABLE t2 (id int)").await;
    run(&pool, Some(&s), "CREATE VIEW v AS SELECT id FROM t").await;
    run(&pool, Some(&s), "CREATE MATERIALIZED VIEW mv AS SELECT id FROM t").await;
    run(&pool, Some(&s), "CREATE FUNCTION f() RETURNS int LANGUAGE sql AS $$ SELECT 1 $$").await;
    run(&pool, Some(&s), "CREATE FUNCTION f(x int) RETURNS int LANGUAGE sql AS $$ SELECT x $$").await;
    run(&pool, Some(&s), "CREATE PROCEDURE p() LANGUAGE sql AS $$ SELECT 1 $$").await;
    run(&pool, Some(&s), "CREATE FUNCTION tf() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN NEW.n := 1; RETURN NEW; END $$").await;
    run(&pool, Some(&s), "CREATE TRIGGER tr BEFORE INSERT ON t FOR EACH ROW EXECUTE FUNCTION tf()").await;
    run(&pool, Some(&s), "CREATE TRIGGER dup BEFORE INSERT ON t FOR EACH ROW EXECUTE FUNCTION tf()").await;
    run(&pool, Some(&s), "CREATE TRIGGER dup BEFORE INSERT ON t2 FOR EACH ROW EXECUTE FUNCTION tf()").await;

    let l = objects::list_objects(&pool, &s).await.unwrap();
    assert_eq!(l.views, vec!["mv", "v"]);
    let routines: Vec<_> = l.routines.iter().map(|r| (r.kind.as_str(), r.name.as_str())).collect();
    assert_eq!(routines, vec![("FUNCTION", "f"), ("FUNCTION", "tf"), ("PROCEDURE", "p")]);
    assert_eq!(l.triggers, vec!["dup", "tr"]);
    assert!(l.events.is_empty());
    let c = objects::count_objects(&pool).await.unwrap();
    let c = &c[&s];
    assert_eq!((c.views, c.routines, c.triggers, c.events), (2, 3, 2, 0));

    let def = objects::show_definition(&pool, &s, "view", "v").await.unwrap();
    assert!(def.starts_with("CREATE OR REPLACE VIEW \"v\" AS"), "{def}");
    assert!(objects::show_definition(&pool, &s, "view", "mv").await.unwrap().starts_with("CREATE MATERIALIZED VIEW"));
    // 引数違いの関数は両方を並べる
    let def = objects::show_definition(&pool, &s, "function", "f").await.unwrap();
    assert_eq!(def.matches("CREATE OR REPLACE FUNCTION").count(), 2, "{def}");
    assert!(objects::show_definition(&pool, &s, "procedure", "p").await.unwrap().contains("PROCEDURE"));
    assert!(objects::show_definition(&pool, &s, "trigger", "tr").await.unwrap().contains("CREATE TRIGGER tr"));
    assert_eq!(
        objects::show_definition(&pool, &s, "event", "x").await.unwrap_err(),
        crate::errcode::coded("unknownKind", &["event"])
    );
    assert_eq!(
        objects::show_definition(&pool, &s, "view", "nope").await.unwrap_err(),
        crate::errcode::coded("objectNotFound", &["nope"])
    );

    // トリガーは ON を補って消す。同じ名前が複数のテーブルにあれば止める
    objects::drop_object(&pool, &s, "trigger", "tr").await.unwrap();
    assert_eq!(
        objects::drop_object(&pool, &s, "trigger", "dup").await.unwrap_err(),
        crate::errcode::coded("objectAmbiguous", &["dup"])
    );
    objects::drop_object(&pool, &s, "view", "mv").await.unwrap();
    objects::drop_object(&pool, &s, "view", "v").await.unwrap();
    objects::drop_object(&pool, &s, "procedure", "p").await.unwrap();
    // 引数違いがあると、名前だけでは消せない（PostgreSQL のエラー）
    assert!(objects::drop_object(&pool, &s, "function", "f").await.is_err());
    let l = objects::list_objects(&pool, &s).await.unwrap();
    assert!(l.views.is_empty());
    assert_eq!(l.triggers, vec!["dup"]);
}

#[tokio::test]
async fn live_pg_users() {
    let Some((pool, s)) = setup("users").await else { return };
    run(&pool, Some(&s), "CREATE TABLE t (id int)").await;
    let role = "okzrdb_live_role";
    let _ = users::drop_user(&pool, role).await;

    users::create_user(&pool, role, Some("p'w\\d")).await.unwrap();
    assert!(users::list_users(&pool).await.unwrap().iter().any(|u| u.user == role && u.host.is_empty()));
    assert!(!users::list_users(&pool).await.unwrap().iter().any(|u| u.user.starts_with("pg_")));

    users::grant(&pool, role, &["USAGE".into()], &s, false).await.unwrap();
    users::grant(&pool, role, &["SELECT".into(), "INSERT".into()], &format!("{s}.*"), true).await.unwrap();
    let g = users::show_grants(&pool, role).await.unwrap();
    assert!(g.contains(&format!("ALTER ROLE \"{role}\" WITH LOGIN")), "{g:?}");
    assert!(g.contains(&format!("GRANT USAGE ON SCHEMA {s} TO \"{role}\"")), "{g:?}");
    assert!(g.contains(&format!("GRANT INSERT, SELECT ON TABLE {s}.t TO \"{role}\" WITH GRANT OPTION")), "{g:?}");

    users::revoke(&pool, role, &["INSERT".into()], &format!("{s}.t")).await.unwrap();
    let g = users::show_grants(&pool, role).await.unwrap();
    assert!(g.contains(&format!("GRANT SELECT ON TABLE {s}.t TO \"{role}\" WITH GRANT OPTION")), "{g:?}");
    // スキーマにテーブルの権限は付けられない
    assert_eq!(
        users::grant(&pool, role, &["SELECT".into()], &s, false).await.unwrap_err(),
        crate::errcode::coded("privNotForTarget", &["SELECT"])
    );

    run(&pool, None, &format!("DROP OWNED BY \"{role}\"")).await;
    users::drop_user(&pool, role).await.unwrap();
    assert!(!users::list_users(&pool).await.unwrap().iter().any(|u| u.user == role));
}

#[tokio::test]
async fn live_pg_policy_dollar_quote() {
    // $$ の中の ; で文を分けない。DO は書き込みとして扱う（判定は Rust 側の policy）
    use crate::policy::{sql_operation, Op};
    let Some((pool, s)) = setup("dollar").await else { return };
    let sql = "DO $$ BEGIN PERFORM 1; END $$; SELECT 'a\\'";
    assert_eq!(sql_operation(sql, DbKind::Postgres), Some(Op::QueryWrite));
    // 実際にこの通りに解釈される（標準の文字列は \ でエスケープしない）
    let r = run(&pool, Some(&s), sql).await;
    assert_eq!(r.rows[0][0], json!("a\\"));
}

// ---- SSH トンネル経由（OKZRDB_TEST_SSH もあるとき）。SSH サーバーから見た DB は 127.0.0.1:5432 ----

#[tokio::test]
async fn live_pg_ssh() {
    let (Some(_), Ok(ssh)) = (target(), std::env::var("OKZRDB_TEST_SSH")) else { return };
    let (ssh_host, ssh_port) = ssh.rsplit_once(':').unwrap();
    let key = std::env::var("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(std::env::var("HOME").unwrap()).join(".cache"))
        .join("okzrdb-test/id_ed25519");
    let mut cfg = config(&password());
    cfg.host = "127.0.0.1".into();
    cfg.port = 5432;
    cfg.ssh = Some(crate::ssh::SshConfig {
        host: ssh_host.into(),
        port: ssh_port.parse().unwrap(),
        username: "okz".into(),
        password: String::new(),
        key_file: key.display().to_string(),
        host_key_fingerprint: None,
    });
    let (host, port, tunnel) = crate::ssh::open_route(&cfg).await.unwrap();
    let _tunnel = tunnel.expect("トンネルが張られていない");
    let session = crate::db::open(&cfg, &host, port).await.unwrap();
    let r = session.execute(None, "SELECT current_database(), length(repeat('x', 3000000))").await.unwrap();
    assert_eq!(r.rows[0], vec![json!("okzrdb_test"), json!(3000000)]);
    session.close().await;
}

/// クエリの結果の編集：書き込み先が決まり、その指し方で行を更新できる（大きな整数のキーも丸めない）
#[tokio::test]
async fn live_pg_query_result_edit() {
    let Some((pool, d)) = setup("edit").await else { return };
    run(&pool, Some(&d), "CREATE TABLE t (id BIGINT PRIMARY KEY, name VARCHAR(20))").await;
    run(&pool, Some(&d), "INSERT INTO t VALUES (9007199254740992, 'a'), (9007199254740993, 'b')").await;
    run(&pool, Some(&d), "CREATE VIEW v AS SELECT * FROM t").await;
    let (host, port) = target().unwrap();
    let session = crate::db::open(&config(&password()), &host, port).await.unwrap();
    let kind = DbKind::Postgres;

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
