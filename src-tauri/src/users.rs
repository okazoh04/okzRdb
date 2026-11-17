//! ユーザーの一覧と権限の表示。読み取り専用（作成・削除・権限変更は未実装）。

use serde::Serialize;
use sqlx::MySqlPool;

use crate::db::quote_ident;

/// 付与できる権限の一覧（これ以外は受け付けない）
const PRIVILEGES: &[&str] = &[
    "ALL PRIVILEGES",
    "SELECT",
    "INSERT",
    "UPDATE",
    "DELETE",
    "CREATE",
    "DROP",
    "ALTER",
    "INDEX",
    "EXECUTE",
    "CREATE VIEW",
    "SHOW VIEW",
    "TRIGGER",
    "EVENT",
    "REFERENCES",
];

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

/// 権限の一覧を検証して、SQL に入れる形（"SELECT, INSERT"）にする
pub fn validate_privileges(list: &[String]) -> Result<String, String> {
    if list.is_empty() {
        return Err(crate::errcode::coded("privRequired", &[]));
    }
    let mut out = Vec::new();
    for p in list {
        let up = p.trim().to_ascii_uppercase();
        if !PRIVILEGES.contains(&up.as_str()) {
            return Err(crate::errcode::coded("privUnknown", &[p]));
        }
        if !out.contains(&up) {
            out.push(up);
        }
    }
    Ok(out.join(", "))
}

/// 対象を検証する。"*.*" / "db.*" / "db.テーブル"。識別子はバッククォートで囲む
pub fn validate_object(object: &str) -> Result<String, String> {
    let (db, table) = object
        .split_once('.')
        .ok_or_else(|| crate::errcode::coded("targetFormat", &[]))?;
    if db.is_empty() || table.is_empty() {
        return Err(crate::errcode::coded("targetEmpty", &[]));
    }
    let db_part = if db == "*" { "*".to_string() } else { quote_ident(db) };
    let table_part = if table == "*" { "*".to_string() } else { quote_ident(table) };
    Ok(format!("{db_part}.{table_part}"))
}

/// アカウントを作る。パスワードは任意（空なら無しで作る）
pub async fn create_user(
    pool: &MySqlPool,
    user: &str,
    host: &str,
    password: Option<&str>,
) -> Result<(), String> {
    let mut sql = format!("CREATE USER {}@{}", literal(user), literal(host));
    if let Some(pw) = password.filter(|p| !p.is_empty()) {
        sql.push_str(&format!(" IDENTIFIED BY {}", literal(pw)));
    }
    sqlx::query(&sql).execute(pool).await.map_err(es)?;
    Ok(())
}

pub async fn drop_user(pool: &MySqlPool, user: &str, host: &str) -> Result<(), String> {
    let sql = format!("DROP USER {}@{}", literal(user), literal(host));
    sqlx::query(&sql).execute(pool).await.map_err(es)?;
    Ok(())
}

/// 権限を付与する。with_grant_option が true なら、他のユーザーへ付与する権利も渡す
pub async fn grant(
    pool: &MySqlPool,
    user: &str,
    host: &str,
    privileges: &[String],
    object: &str,
    with_grant_option: bool,
) -> Result<(), String> {
    let privs = validate_privileges(privileges)?;
    let target = validate_object(object)?;
    let mut sql = format!(
        "GRANT {privs} ON {target} TO {}@{}",
        literal(user),
        literal(host)
    );
    if with_grant_option {
        sql.push_str(" WITH GRANT OPTION");
    }
    sqlx::query(&sql).execute(pool).await.map_err(es)?;
    Ok(())
}

pub async fn revoke(
    pool: &MySqlPool,
    user: &str,
    host: &str,
    privileges: &[String],
    object: &str,
) -> Result<(), String> {
    let privs = validate_privileges(privileges)?;
    let target = validate_object(object)?;
    let sql = format!(
        "REVOKE {privs} ON {target} FROM {}@{}",
        literal(user),
        literal(host)
    );
    sqlx::query(&sql).execute(pool).await.map_err(es)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn privileges_are_whitelisted() {
        assert_eq!(
            validate_privileges(&["select".to_string(), "INSERT".to_string(), "select".to_string()]).unwrap(),
            "SELECT, INSERT"
        );
        assert!(validate_privileges(&[]).is_err());
        // 権限の文字列に SQL を混ぜても受け付けない
        assert!(validate_privileges(&["SELECT; DROP DATABASE x".to_string()]).is_err());
    }

    #[test]
    fn objects_are_quoted_and_checked() {
        assert_eq!(validate_object("*.*").unwrap(), "*.*");
        assert_eq!(validate_object("life.*").unwrap(), "`life`.*");
        assert_eq!(validate_object("life.item").unwrap(), "`life`.`item`");
        // バッククォートは二重にして、識別子の外に出さない
        assert_eq!(validate_object("a`b.c").unwrap(), "`a``b`.`c`");
        assert!(validate_object("nodot").is_err());
        assert!(validate_object(".x").is_err());
    }

    #[test]
    fn literals_escape_quotes() {
        assert_eq!(literal("o'brien"), "'o''brien'");
        assert_eq!(literal("a\\b"), "'a\\\\b'");
    }
}
