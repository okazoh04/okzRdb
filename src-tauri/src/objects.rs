//! テーブル以外のオブジェクト（ビュー・ルーチン・トリガー・イベント）の一覧と定義の表示。読み取り専用。

use std::collections::BTreeMap;

use serde::Serialize;
use sqlx::{MySqlPool, Row};

use crate::db::quote_ident;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Routine {
    pub name: String,
    /// "PROCEDURE" または "FUNCTION"
    pub kind: String,
}

/// 1 つのデータベースのオブジェクト一覧
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectList {
    pub views: Vec<String>,
    pub routines: Vec<Routine>,
    pub triggers: Vec<String>,
    pub events: Vec<String>,
}

/// DB ごとの件数（簡易モードの表示に使う）
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectCounts {
    pub views: u64,
    pub routines: u64,
    pub triggers: u64,
    pub events: u64,
}

fn es<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

pub async fn list_objects(pool: &MySqlPool, database: &str) -> Result<ObjectList, String> {
    let views: Vec<String> = sqlx::query_scalar(
        "SELECT CAST(TABLE_NAME AS CHAR) FROM information_schema.VIEWS WHERE TABLE_SCHEMA = ? ORDER BY TABLE_NAME",
    )
    .bind(database)
    .fetch_all(pool)
    .await
    .map_err(es)?;

    let routines: Vec<Routine> = sqlx::query_as::<_, (String, String)>(
        "SELECT CAST(ROUTINE_NAME AS CHAR), CAST(ROUTINE_TYPE AS CHAR) FROM information_schema.ROUTINES \
         WHERE ROUTINE_SCHEMA = ? ORDER BY ROUTINE_TYPE, ROUTINE_NAME",
    )
    .bind(database)
    .fetch_all(pool)
    .await
    .map_err(es)?
    .into_iter()
    .map(|(name, kind)| Routine { name, kind })
    .collect();

    let triggers: Vec<String> = sqlx::query_scalar(
        "SELECT CAST(TRIGGER_NAME AS CHAR) FROM information_schema.TRIGGERS WHERE TRIGGER_SCHEMA = ? ORDER BY TRIGGER_NAME",
    )
    .bind(database)
    .fetch_all(pool)
    .await
    .map_err(es)?;

    let events: Vec<String> = sqlx::query_scalar(
        "SELECT CAST(EVENT_NAME AS CHAR) FROM information_schema.EVENTS WHERE EVENT_SCHEMA = ? ORDER BY EVENT_NAME",
    )
    .bind(database)
    .fetch_all(pool)
    .await
    .map_err(es)?;

    Ok(ObjectList { views, routines, triggers, events })
}

/// 全 DB の件数を 4 回の集計で取る（DB を開く前から、簡易モードで件数を出すため）
pub async fn count_objects(pool: &MySqlPool) -> Result<BTreeMap<String, ObjectCounts>, String> {
    let mut out: BTreeMap<String, ObjectCounts> = BTreeMap::new();
    let sources = [
        ("SELECT CAST(TABLE_SCHEMA AS CHAR), COUNT(*) FROM information_schema.VIEWS GROUP BY TABLE_SCHEMA", 0),
        ("SELECT CAST(ROUTINE_SCHEMA AS CHAR), COUNT(*) FROM information_schema.ROUTINES GROUP BY ROUTINE_SCHEMA", 1),
        ("SELECT CAST(TRIGGER_SCHEMA AS CHAR), COUNT(*) FROM information_schema.TRIGGERS GROUP BY TRIGGER_SCHEMA", 2),
        ("SELECT CAST(EVENT_SCHEMA AS CHAR), COUNT(*) FROM information_schema.EVENTS GROUP BY EVENT_SCHEMA", 3),
    ];
    for (sql, which) in sources {
        let rows = sqlx::query_as::<_, (String, i64)>(sql)
            .fetch_all(pool)
            .await
            .map_err(es)?;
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
