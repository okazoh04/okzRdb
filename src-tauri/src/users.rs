//! ユーザーの一覧と権限の表示。読み取り専用（作成・削除・権限変更は未実装）。

use serde::Serialize;
use sqlx::MySqlPool;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserAccount {
    pub user: String,
    pub host: String,
}

fn es<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// SQL の文字列リテラル（'...'）にする。\ と ' を エスケープする
fn literal(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "''"))
}

/// サーバーのアカウント一覧（mysql.user）。権限がなければ DB 側のエラーをそのまま返す
pub async fn list_users(pool: &MySqlPool) -> Result<Vec<UserAccount>, String> {
    let rows = sqlx::query_as::<_, (String, String)>(
        "SELECT CAST(User AS CHAR), CAST(Host AS CHAR) FROM mysql.user ORDER BY User, Host",
    )
    .fetch_all(pool)
    .await
    .map_err(es)?;
    Ok(rows
        .into_iter()
        .map(|(user, host)| UserAccount { user, host })
        .collect())
}

/// アカウントに付与されている権限（SHOW GRANTS の各行）
pub async fn show_grants(pool: &MySqlPool, user: &str, host: &str) -> Result<Vec<String>, String> {
    let sql = format!("SHOW GRANTS FOR {}@{}", literal(user), literal(host));
    let rows = sqlx::query(&sql).fetch_all(pool).await.map_err(es)?;
    use sqlx::Row;
    Ok(rows.iter().map(|r| r.get::<String, _>(0)).collect())
}
