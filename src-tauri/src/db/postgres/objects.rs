//! PostgreSQL のテーブル以外のオブジェクト（ビュー・マテリアライズドビュー・関数・プロシージャ・トリガー）。
//! イベントは PostgreSQL に無いので、常に空にする。
//! 拡張機能（CREATE EXTENSION）が作った関数は、利用者が作ったものではないので出さない。

use std::collections::BTreeMap;

use sqlx::postgres::PgPool;

use super::query::{es, quote_ident, target_of};
use crate::db::{ObjectCounts, ObjectList, Routine};

/// 拡張機能のものでない関数・プロシージャ（集約関数・ウィンドウ関数は除く）
const ROUTINES: &str = "FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace \
    WHERE p.prokind IN ('f', 'p') \
      AND NOT EXISTS (SELECT 1 FROM pg_depend d WHERE d.classid = 'pg_proc'::regclass AND d.objid = p.oid AND d.deptype = 'e')";
const VIEWS: &str = "FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace WHERE c.relkind IN ('v', 'm')";
const TRIGGERS: &str = "FROM pg_trigger t JOIN pg_class c ON c.oid = t.tgrelid \
    JOIN pg_namespace n ON n.oid = c.relnamespace WHERE NOT t.tgisinternal";

pub async fn list_objects(pool: &PgPool, schema: &str) -> Result<ObjectList, String> {
    let views: Vec<String> =
        sqlx::query_scalar(&format!("SELECT c.relname::text {VIEWS} AND n.nspname = $1 ORDER BY 1"))
            .bind(schema)
            .fetch_all(pool)
            .await
            .map_err(es)?;
    // 名前が同じ関数（引数違い）は 1 つにまとめる
    let routines: Vec<Routine> = sqlx::query_as::<_, (String, String)>(&format!(
        "SELECT DISTINCT p.proname::text, CASE p.prokind WHEN 'p' THEN 'PROCEDURE' ELSE 'FUNCTION' END \
         {ROUTINES} AND n.nspname = $1 ORDER BY 2, 1"
    ))
    .bind(schema)
    .fetch_all(pool)
    .await
    .map_err(es)?
    .into_iter()
    .map(|(name, kind)| Routine { name, kind })
    .collect();
    let triggers: Vec<String> =
        sqlx::query_scalar(&format!("SELECT DISTINCT t.tgname::text {TRIGGERS} AND n.nspname = $1 ORDER BY 1"))
            .bind(schema)
            .fetch_all(pool)
            .await
            .map_err(es)?;
    Ok(ObjectList { views, routines, triggers, events: Vec::new(), errors: Vec::new() })
}

/// 全スキーマの件数（一覧と同じ数え方。引数違いの関数・テーブル違いのトリガーは名前で 1 つ）
pub async fn count_objects(pool: &PgPool) -> Result<BTreeMap<String, ObjectCounts>, String> {
    let mut out: BTreeMap<String, ObjectCounts> = BTreeMap::new();
    let sources = [
        (format!("SELECT n.nspname::text, count(*) {VIEWS} GROUP BY 1"), 0),
        (format!("SELECT n.nspname::text, count(DISTINCT p.proname) {ROUTINES} GROUP BY 1"), 1),
        (format!("SELECT n.nspname::text, count(DISTINCT t.tgname) {TRIGGERS} GROUP BY 1"), 2),
    ];
    for (sql, which) in sources {
        let rows = sqlx::query_as::<_, (String, i64)>(&sql).fetch_all(pool).await.map_err(es)?;
        for (schema, n) in rows {
            let c = out.entry(schema).or_default();
            let n = n.max(0) as u64;
            match which {
                0 => c.views = n,
                1 => c.routines = n,
                _ => c.triggers = n,
            }
        }
    }
    Ok(out)
}

/// 定義を読む。kind は "view" "procedure" "function" "trigger"。
/// 名前が同じものが複数あれば（引数違いの関数、テーブル違いのトリガー）、すべてを並べる
pub async fn show_definition(pool: &PgPool, schema: &str, kind: &str, name: &str) -> Result<String, String> {
    let defs: Vec<String> = match kind {
        "view" => {
            let row: Option<(String, String)> = sqlx::query_as(
                "SELECT c.relkind::text, pg_get_viewdef(c.oid, true) FROM pg_class c WHERE c.oid = to_regclass($1)",
            )
            .bind(target_of(schema, name))
            .fetch_optional(pool)
            .await
            .map_err(es)?;
            row.map(|(relkind, body)| {
                let head = if relkind == "m" { "CREATE MATERIALIZED VIEW" } else { "CREATE OR REPLACE VIEW" };
                format!("{head} {} AS\n{}", quote_ident(name), body.trim_end())
            })
            .into_iter()
            .collect()
        }
        "procedure" | "function" => sqlx::query_scalar(&format!(
            "SELECT pg_get_functiondef(p.oid) {ROUTINES} AND n.nspname = $1 AND p.proname = $2 \
               AND p.prokind = $3 ORDER BY p.oid"
        ))
        .bind(schema)
        .bind(name)
        .bind(if kind == "procedure" { "p" } else { "f" })
        .fetch_all(pool)
        .await
        .map_err(es)?,
        "trigger" => sqlx::query_scalar(&format!(
            "SELECT pg_get_triggerdef(t.oid, true) || ';' {TRIGGERS} AND n.nspname = $1 AND t.tgname = $2 ORDER BY c.relname"
        ))
        .bind(schema)
        .bind(name)
        .fetch_all(pool)
        .await
        .map_err(es)?,
        _ => return Err(crate::errcode::coded("unknownKind", &[kind])),
    };
    if defs.is_empty() {
        return Err(crate::errcode::coded("objectNotFound", &[name]));
    }
    Ok(defs.join("\n\n"))
}

/// オブジェクトを削除する。トリガーはテーブルごとの名前なので、そのテーブルを探して ON を付ける
/// （同じ名前のトリガーが複数のテーブルにあれば、どれか分からないので止める）
pub async fn drop_object(pool: &PgPool, schema: &str, kind: &str, name: &str) -> Result<(), String> {
    let sql = match kind {
        "view" => {
            let relkind: Option<String> =
                sqlx::query_scalar("SELECT relkind::text FROM pg_class WHERE oid = to_regclass($1)")
                    .bind(target_of(schema, name))
                    .fetch_optional(pool)
                    .await
                    .map_err(es)?;
            let keyword = if relkind.as_deref() == Some("m") { "MATERIALIZED VIEW" } else { "VIEW" };
            format!("DROP {keyword} {}", target_of(schema, name))
        }
        "procedure" => format!("DROP PROCEDURE {}", target_of(schema, name)),
        "function" => format!("DROP FUNCTION {}", target_of(schema, name)),
        "trigger" => {
            let tables: Vec<String> = sqlx::query_scalar(&format!(
                "SELECT c.relname::text {TRIGGERS} AND n.nspname = $1 AND t.tgname = $2"
            ))
            .bind(schema)
            .bind(name)
            .fetch_all(pool)
            .await
            .map_err(es)?;
            match tables.as_slice() {
                [table] => format!("DROP TRIGGER {} ON {}", quote_ident(name), target_of(schema, table)),
                [] => return Err(crate::errcode::coded("objectNotFound", &[name])),
                _ => return Err(crate::errcode::coded("objectAmbiguous", &[name])),
            }
        }
        _ => return Err(crate::errcode::coded("unknownKind", &[kind])),
    };
    sqlx::query(&sql).execute(pool).await.map_err(es)?;
    Ok(())
}
