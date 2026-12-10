//! テーブル以外のオブジェクト（ビュー・ルーチン・トリガー・イベント）の一覧と定義の表示。読み取り専用。

use std::collections::BTreeMap;

use sqlx::{MySqlPool, Row};

use super::query::quote_ident;
use crate::db::{ObjectCounts, ObjectList, Routine};

fn es<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// サーバーが返したエラーなら `errors` に足して空の一覧にする（接続の切断などはそのまま失敗にする）。
/// システムテーブルが古いサーバー（mariadb-upgrade をしていない）では、ルーチンだけが読めないことがあり、
/// その 1 種類のために、読める種類まで見られなくなるのを防ぐ
fn rows_or_note<T>(result: Result<Vec<T>, sqlx::Error>, errors: &mut Vec<String>) -> Result<Vec<T>, String> {
    match result {
        Ok(rows) => Ok(rows),
        Err(e @ sqlx::Error::Database(_)) => {
            errors.push(es(e));
            Ok(Vec::new())
        }
        Err(e) => Err(es(e)),
    }
}

pub async fn list_objects(pool: &MySqlPool, database: &str) -> Result<ObjectList, String> {
    let mut errors = Vec::new();

    let views: Vec<String> = rows_or_note(
        sqlx::query_scalar(
            "SELECT CAST(TABLE_NAME AS CHAR) FROM information_schema.VIEWS WHERE TABLE_SCHEMA = ? ORDER BY TABLE_NAME",
        )
        .bind(database)
        .fetch_all(pool)
        .await,
        &mut errors,
    )?;

    let routines: Vec<Routine> = rows_or_note(
        sqlx::query_as::<_, (String, String)>(
            "SELECT CAST(ROUTINE_NAME AS CHAR), CAST(ROUTINE_TYPE AS CHAR) FROM information_schema.ROUTINES \
             WHERE ROUTINE_SCHEMA = ? ORDER BY ROUTINE_TYPE, ROUTINE_NAME",
        )
        .bind(database)
        .fetch_all(pool)
        .await,
        &mut errors,
    )?
    .into_iter()
    .map(|(name, kind)| Routine { name, kind })
    .collect();

    let triggers: Vec<String> = rows_or_note(
        sqlx::query_scalar(
            "SELECT CAST(TRIGGER_NAME AS CHAR) FROM information_schema.TRIGGERS WHERE TRIGGER_SCHEMA = ? ORDER BY TRIGGER_NAME",
        )
        .bind(database)
        .fetch_all(pool)
        .await,
        &mut errors,
    )?;

    let events: Vec<String> = rows_or_note(
        sqlx::query_scalar(
            "SELECT CAST(EVENT_NAME AS CHAR) FROM information_schema.EVENTS WHERE EVENT_SCHEMA = ? ORDER BY EVENT_NAME",
        )
        .bind(database)
        .fetch_all(pool)
        .await,
        &mut errors,
    )?;

    Ok(ObjectList { views, routines, triggers, events, errors })
}

/// 全 DB の件数を 4 回の集計で取る（DB を開く前から、簡易モードで件数を出すため）。
/// 読めない種類は件数なしにする（理由は list_objects が返す）
pub async fn count_objects(pool: &MySqlPool) -> Result<BTreeMap<String, ObjectCounts>, String> {
    let mut out: BTreeMap<String, ObjectCounts> = BTreeMap::new();
    let sources = [
        ("SELECT CAST(TABLE_SCHEMA AS CHAR), COUNT(*) FROM information_schema.VIEWS GROUP BY TABLE_SCHEMA", 0),
        ("SELECT CAST(ROUTINE_SCHEMA AS CHAR), COUNT(*) FROM information_schema.ROUTINES GROUP BY ROUTINE_SCHEMA", 1),
        ("SELECT CAST(TRIGGER_SCHEMA AS CHAR), COUNT(*) FROM information_schema.TRIGGERS GROUP BY TRIGGER_SCHEMA", 2),
        ("SELECT CAST(EVENT_SCHEMA AS CHAR), COUNT(*) FROM information_schema.EVENTS GROUP BY EVENT_SCHEMA", 3),
    ];
    for (sql, which) in sources {
        let rows = rows_or_note(
            sqlx::query_as::<_, (String, i64)>(sql).fetch_all(pool).await,
            &mut Vec::new(),
        )?;
        for (db, n) in rows {
            let c = out.entry(db).or_default();
            let n = n.max(0) as u64;
            match which {
                0 => c.views = n,
                1 => c.routines = n,
                2 => c.triggers = n,
                _ => c.events = n,
            }
        }
    }
    Ok(out)
}

/// 定義を SHOW CREATE で読む。kind は "view" "procedure" "function" "trigger" "event" のいずれか
pub async fn show_definition(
    pool: &MySqlPool,
    database: &str,
    kind: &str,
    name: &str,
) -> Result<String, String> {
    let (keyword, column) = match kind {
        "view" => ("VIEW", 1),
        "procedure" => ("PROCEDURE", 2),
        "function" => ("FUNCTION", 2),
        "trigger" => ("TRIGGER", 2),
        "event" => ("EVENT", 3),
        _ => return Err(crate::errcode::coded("unknownKind", &[kind])),
    };
    let target = format!("{}.{}", quote_ident(database), quote_ident(name));
    let row = sqlx::query(&format!("SHOW CREATE {keyword} {target}"))
        .fetch_one(pool)
        .await
        .map_err(es)?;
    row.try_get::<String, _>(column).map_err(es)
}

/// オブジェクトを削除する。kind は show_definition と同じ。名前は DB を付けて指定する
pub async fn drop_object(
    pool: &MySqlPool,
    database: &str,
    kind: &str,
    name: &str,
) -> Result<(), String> {
    let keyword = match kind {
        "view" => "VIEW",
        "procedure" => "PROCEDURE",
        "function" => "FUNCTION",
        "trigger" => "TRIGGER",
        "event" => "EVENT",
        _ => return Err(crate::errcode::coded("unknownKind", &[kind])),
    };
    let target = format!("{}.{}", quote_ident(database), quote_ident(name));
    sqlx::query(&format!("DROP {keyword} {target}"))
        .execute(pool)
        .await
        .map_err(es)?;
    Ok(())
}
