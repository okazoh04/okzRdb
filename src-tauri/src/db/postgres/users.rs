//! PostgreSQL のロール（ユーザー）と権限。ロールにはホストが無いので、host は使わない（一覧では空）。
//!
//! 権限の対象（画面の「対象」）
//! - `スキーマ.テーブル` → ON TABLE（テーブルの権限）
//! - `スキーマ.*`        → ON ALL TABLES IN SCHEMA（今あるテーブルすべて。テーブルの権限）
//! - `スキーマ`          → ON SCHEMA（USAGE・CREATE）

use sqlx::postgres::PgPool;

use super::query::{es, literal, quote_ident};
use crate::db::UserAccount;

/// テーブルに付与できる権限
const TABLE_PRIVILEGES: &[&str] = &["SELECT", "INSERT", "UPDATE", "DELETE", "TRUNCATE", "REFERENCES", "TRIGGER"];
/// スキーマに付与できる権限
const SCHEMA_PRIVILEGES: &[&str] = &["USAGE", "CREATE"];
const ALL: &str = "ALL PRIVILEGES";

/// 組み込みのロール（pg_ で始まる）は出さない
pub async fn list_users(pool: &PgPool) -> Result<Vec<UserAccount>, String> {
    let names: Vec<String> =
        sqlx::query_scalar("SELECT rolname::text FROM pg_roles WHERE rolname !~ '^pg_' ORDER BY rolname")
            .fetch_all(pool)
            .await
            .map_err(es)?;
    Ok(names.into_iter().map(|user| UserAccount { user, host: String::new() }).collect())
}

/// ロールの属性・所属するロール・付与された権限を、SQL の形の行で返す（MariaDB の SHOW GRANTS に似せる）
pub async fn show_grants(pool: &PgPool, user: &str) -> Result<Vec<String>, String> {
    let role = quote_ident(user);
    let attrs: Option<(bool, bool, bool, bool, bool, bool)> = sqlx::query_as(
        "SELECT rolsuper, rolcreaterole, rolcreatedb, rolcanlogin, rolreplication, rolbypassrls \
         FROM pg_roles WHERE rolname = $1",
    )
    .bind(user)
    .fetch_optional(pool)
    .await
    .map_err(es)?;
    let Some((sup, create_role, create_db, login, replication, bypass)) = attrs else {
        return Err(crate::errcode::coded("objectNotFound", &[user]));
    };
    let mut lines = Vec::new();
    let flags: Vec<&str> = [
        (login, "LOGIN"),
        (sup, "SUPERUSER"),
        (create_db, "CREATEDB"),
        (create_role, "CREATEROLE"),
        (replication, "REPLICATION"),
        (bypass, "BYPASSRLS"),
    ]
    .into_iter()
    .filter_map(|(on, name)| on.then_some(name))
    .collect();
    if !flags.is_empty() {
        lines.push(format!("ALTER ROLE {role} WITH {}", flags.join(" ")));
    }

    let member_of: Vec<String> = sqlx::query_scalar(
        "SELECT quote_ident(g.rolname) FROM pg_auth_members m \
         JOIN pg_roles g ON g.oid = m.roleid JOIN pg_roles r ON r.oid = m.member \
         WHERE r.rolname = $1 ORDER BY 1",
    )
    .bind(user)
    .fetch_all(pool)
    .await
    .map_err(es)?;
    lines.extend(member_of.into_iter().map(|g| format!("GRANT {g} TO {role}")));

    // ACL を展開して（対象の種類, 対象, 権限, 再付与できるか）にする
    let grants: Vec<(String, String, String, bool)> = sqlx::query_as(
        "WITH r AS (SELECT oid FROM pg_roles WHERE rolname = $1) \
         SELECT 'DATABASE', quote_ident(d.datname), a.privilege_type, a.is_grantable \
           FROM pg_database d, aclexplode(d.datacl) a, r WHERE a.grantee = r.oid \
         UNION ALL \
         SELECT 'SCHEMA', quote_ident(n.nspname), a.privilege_type, a.is_grantable \
           FROM pg_namespace n, aclexplode(n.nspacl) a, r WHERE a.grantee = r.oid \
         UNION ALL \
         SELECT CASE WHEN c.relkind = 'S' THEN 'SEQUENCE' ELSE 'TABLE' END, \
                quote_ident(n.nspname) || '.' || quote_ident(c.relname), a.privilege_type, a.is_grantable \
           FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace, aclexplode(c.relacl) a, r \
           WHERE a.grantee = r.oid AND c.relkind IN ('r', 'p', 'v', 'm', 'f', 'S') \
         ORDER BY 1, 2, 4, 3",
    )
    .bind(user)
    .fetch_all(pool)
    .await
    .map_err(es)?;
    // 同じ対象・同じ再付与の可否の権限を 1 行にまとめる
    let mut groups: Vec<((String, String, bool), Vec<String>)> = Vec::new();
    for (kind, object, privilege, grantable) in grants {
        let key = (kind, object, grantable);
        match groups.last_mut() {
            Some((k, privs)) if *k == key => privs.push(privilege),
            _ => groups.push((key, vec![privilege])),
        }
    }
    for ((kind, object, grantable), privs) in groups {
        let option = if grantable { " WITH GRANT OPTION" } else { "" };
        lines.push(format!("GRANT {} ON {kind} {object} TO {role}{option}", privs.join(", ")));
    }
    Ok(lines)
}

/// 権限の対象
#[derive(Debug, PartialEq)]
enum Target {
    Schema(String),
    AllTables(String),
    Table(String, String),
}

impl Target {
    fn parse(object: &str) -> Result<Self, String> {
        let object = object.trim();
        if object.is_empty() {
            return Err(crate::errcode::coded("targetEmpty", &[]));
        }
        let t = match object.split_once('.') {
            None => Target::Schema(object.to_string()),
            Some((s, "*")) => Target::AllTables(s.to_string()),
            Some((s, t)) => Target::Table(s.to_string(), t.to_string()),
        };
        // スキーマに * は使えない（*.* は MariaDB の形）
        match &t {
            Target::Schema(s) | Target::AllTables(s) | Target::Table(s, _) if s.is_empty() || s == "*" => {
                Err(crate::errcode::coded("pgTargetFormat", &[]))
            }
            Target::Table(_, t) if t.is_empty() => Err(crate::errcode::coded("pgTargetFormat", &[])),
            _ => Ok(t),
        }
    }

    fn sql(&self) -> String {
        match self {
            Target::Schema(s) => format!("SCHEMA {}", quote_ident(s)),
            Target::AllTables(s) => format!("ALL TABLES IN SCHEMA {}", quote_ident(s)),
            Target::Table(s, t) => format!("TABLE {}.{}", quote_ident(s), quote_ident(t)),
        }
    }

    fn allowed(&self) -> &'static [&'static str] {
        match self {
            Target::Schema(_) => SCHEMA_PRIVILEGES,
            _ => TABLE_PRIVILEGES,
        }
    }
}

/// 権限の一覧を検証して、SQL に入れる形（"SELECT, INSERT"）にする。対象に付与できない権限は拒否する
fn validate_privileges(list: &[String], target: &Target) -> Result<String, String> {
    if list.is_empty() {
        return Err(crate::errcode::coded("privRequired", &[]));
    }
    let mut out: Vec<String> = Vec::new();
    for p in list {
        let up = p.trim().to_ascii_uppercase();
        let known = up == ALL || TABLE_PRIVILEGES.contains(&up.as_str()) || SCHEMA_PRIVILEGES.contains(&up.as_str());
        if !known {
            return Err(crate::errcode::coded("privUnknown", &[p]));
        }
        if up != ALL && !target.allowed().contains(&up.as_str()) {
            return Err(crate::errcode::coded("privNotForTarget", &[&up]));
        }
        if !out.contains(&up) {
            out.push(up);
        }
    }
    Ok(out.join(", "))
}

/// ログインできるロールを作る。パスワードは任意
pub async fn create_user(pool: &PgPool, user: &str, password: Option<&str>) -> Result<(), String> {
    let mut sql = format!("CREATE ROLE {} LOGIN", quote_ident(user));
    if let Some(pw) = password.filter(|p| !p.is_empty()) {
        sql.push_str(&format!(" PASSWORD {}", literal(pw)));
    }
    sqlx::query(&sql).execute(pool).await.map_err(es)?;
    Ok(())
}

pub async fn drop_user(pool: &PgPool, user: &str) -> Result<(), String> {
    sqlx::query(&format!("DROP ROLE {}", quote_ident(user))).execute(pool).await.map_err(es)?;
    Ok(())
}

pub async fn grant(
    pool: &PgPool,
    user: &str,
    privileges: &[String],
    object: &str,
    with_grant_option: bool,
) -> Result<(), String> {
    let target = Target::parse(object)?;
    let privs = validate_privileges(privileges, &target)?;
    let mut sql = format!("GRANT {privs} ON {} TO {}", target.sql(), quote_ident(user));
    if with_grant_option {
        sql.push_str(" WITH GRANT OPTION");
    }
    sqlx::query(&sql).execute(pool).await.map_err(es)?;
    Ok(())
}

pub async fn revoke(pool: &PgPool, user: &str, privileges: &[String], object: &str) -> Result<(), String> {
    let target = Target::parse(object)?;
    let privs = validate_privileges(privileges, &target)?;
    let sql = format!("REVOKE {privs} ON {} FROM {}", target.sql(), quote_ident(user));
    sqlx::query(&sql).execute(pool).await.map_err(es)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets() {
        assert_eq!(Target::parse("public").unwrap().sql(), r#"SCHEMA "public""#);
        assert_eq!(Target::parse("app.*").unwrap().sql(), r#"ALL TABLES IN SCHEMA "app""#);
        assert_eq!(Target::parse(r#"a"b.t"#).unwrap().sql(), r#"TABLE "a""b"."t""#);
        assert!(Target::parse("*.*").is_err());
        assert!(Target::parse("s.").is_err());
        assert!(Target::parse(" ").is_err());
    }

    #[test]
    fn privileges_depend_on_target() {
        let table = Target::parse("s.t").unwrap();
        let schema = Target::parse("s").unwrap();
        assert_eq!(validate_privileges(&["select".into(), "Insert".into()], &table).unwrap(), "SELECT, INSERT");
        assert_eq!(validate_privileges(&["USAGE".into()], &schema).unwrap(), "USAGE");
        assert_eq!(validate_privileges(&["ALL PRIVILEGES".into()], &schema).unwrap(), "ALL PRIVILEGES");
        // スキーマにテーブルの権限、テーブルにスキーマの権限は付けられない
        assert!(validate_privileges(&["SELECT".into()], &schema).is_err());
        assert!(validate_privileges(&["USAGE".into()], &table).is_err());
        // 一覧に無いもの・SQL を混ぜたものは受け付けない
        assert!(validate_privileges(&["SELECT; DROP TABLE x".into()], &table).is_err());
        assert!(validate_privileges(&[], &table).is_err());
    }
}
