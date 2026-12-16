//! 環境別の操作ポリシー（許可・警告・禁止）。バックエンドで保存し、バックエンドで判定する。
//! 「禁止」はここで必ず止める。「警告」は確認ダイアログ（フロント）で扱う。

use crate::db::DbKind;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Allow,
    Warn,
    Block,
}

/// 判定の対象になる操作
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    InsertRow,
    UpdateRow,
    DeleteRow,
    DropTable,
    TruncateTable,
    ImportTable,
    RestoreDatabase,
    QueryWrite,
    QueryDdl,
    DropObject,
    AccountChange,
}

impl Op {
    /// 辞書のキー（フロントの op 項目と同じ名前）。表示名はフロントが持つ
    pub fn key(self) -> &'static str {
        match self {
            Op::InsertRow => "insertRow",
            Op::UpdateRow => "updateRow",
            Op::DeleteRow => "deleteRow",
            Op::DropTable => "dropTable",
            Op::TruncateTable => "truncateTable",
            Op::ImportTable => "importTable",
            Op::RestoreDatabase => "restoreDatabase",
            Op::QueryWrite => "queryWrite",
            Op::QueryDdl => "queryDdl",
            Op::DropObject => "dropObject",
            Op::AccountChange => "accountChange",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpLevels {
    pub insert_row: Level,
    pub update_row: Level,
    pub delete_row: Level,
    pub drop_table: Level,
    pub truncate_table: Level,
    pub import_table: Level,
    pub restore_database: Level,
    pub query_write: Level,
    pub query_ddl: Level,
    pub drop_object: Level,
    pub account_change: Level,
}

/// 環境ごとの権限。フロントの PolicyMatrix と同じ形（camelCase）で読み書きする
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Policy {
    pub production: OpLevels,
    pub staging: OpLevels,
    pub development: OpLevels,
}

impl Default for Policy {
    fn default() -> Self {
        use Level::*;
        Self {
            production: OpLevels {
                insert_row: Warn,
                update_row: Warn,
                delete_row: Warn,
                // okzMongo のコレクション削除と同じく、本番は警告（確認を出す）
                drop_table: Warn,
                truncate_table: Warn,
                import_table: Block,
                restore_database: Block,
                query_write: Warn,
                query_ddl: Block,
                drop_object: Block,
                account_change: Block,
            },
            staging: OpLevels {
                insert_row: Allow,
                update_row: Allow,
                delete_row: Warn,
                drop_table: Warn,
                truncate_table: Warn,
                import_table: Warn,
                restore_database: Warn,
                query_write: Allow,
                query_ddl: Warn,
                drop_object: Warn,
                account_change: Warn,
            },
            development: OpLevels {
                insert_row: Allow,
                update_row: Allow,
                delete_row: Allow,
                drop_table: Allow,
                truncate_table: Allow,
                import_table: Allow,
                restore_database: Allow,
                query_write: Allow,
                query_ddl: Allow,
                drop_object: Allow,
                account_change: Allow,
            },
        }
    }
}

impl Policy {
    /// 環境（"production" など）と操作から権限を返す。未知の環境は本番と同じに扱う（安全側）
    pub fn level(&self, environment: &str, op: Op) -> Level {
        let levels = match environment {
            "staging" => &self.staging,
            "development" => &self.development,
            _ => &self.production,
        };
        match op {
            Op::InsertRow => levels.insert_row,
            Op::UpdateRow => levels.update_row,
            Op::DeleteRow => levels.delete_row,
            Op::DropTable => levels.drop_table,
            Op::TruncateTable => levels.truncate_table,
            Op::ImportTable => levels.import_table,
            Op::RestoreDatabase => levels.restore_database,
            Op::QueryWrite => levels.query_write,
            Op::QueryDdl => levels.query_ddl,
            Op::DropObject => levels.drop_object,
            Op::AccountChange => levels.account_change,
        }
    }
}

const FILE_NAME: &str = "policy.json";

/// データフォルダの policy.json を読む。無い・壊れている場合は既定値。
/// 古い版の設定に無い項目（新しく増えた操作など）は既定値で補う
pub fn load(dir: &Path) -> Policy {
    let Ok(text) = fs::read_to_string(dir.join(FILE_NAME)) else {
        return Policy::default();
    };
    let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Policy::default();
    };
    let defaults = serde_json::to_value(Policy::default()).unwrap_or_default();
    fill_missing(&mut value, &defaults);
    serde_json::from_value(value).unwrap_or_default()
}

/// 値に無い項目を、既定値の木から補う
fn fill_missing(v: &mut serde_json::Value, d: &serde_json::Value) {
    if let (serde_json::Value::Object(vo), serde_json::Value::Object(dob)) = (v, d) {
        for (k, dv) in dob {
            match vo.get_mut(k) {
                Some(inner) => fill_missing(inner, dv),
                None => {
                    vo.insert(k.clone(), dv.clone());
                }
            }
        }
    }
}

pub fn save(dir: &Path, policy: &Policy) -> Result<(), String> {
    let text = serde_json::to_string_pretty(policy).map_err(|e| e.to_string())?;
    let path = dir.join(FILE_NAME);
    let tmp = dir.join(format!("{FILE_NAME}.tmp"));
    fs::write(&tmp, text).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

// ---- SQL の操作判定（フロントの sqlOperation と同じ規則）----

const READ_ONLY: &[&str] = &["SELECT", "SHOW", "DESCRIBE", "DESC", "EXPLAIN"];
const DDL: &[&str] = &["CREATE", "ALTER", "DROP", "TRUNCATE", "RENAME", "GRANT", "REVOKE"];

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// 文字列・引用符付きの識別子・コメントの外の ";" で文に分ける。コメントは空白に置き換える。
/// DB の構文に合わせる（ずれると、文字列やコメントの中に次の文が隠れて、判定をすり抜ける）。
/// - MariaDB: '…' "…" はバックスラッシュでエスケープ、`…` はしない。コメントは # と「-- 」（後ろに空白）と /* */。
///   /*! … */ と /*M! … */ は実行されるので、中身を文として扱う
/// - PostgreSQL: '…' はバックスラッシュでエスケープしない（E'…' だけする）。$タグ$ … $タグ$ も文字列。
///   コメントは -- と /* */（入れ子にできる）
pub fn split_statements(sql: &str, kind: DbKind) -> Vec<String> {
    let pg = kind == DbKind::Postgres;
    let c: Vec<char> = sql.chars().collect();
    let n = c.len();
    let at = |i: usize| c.get(i).copied();
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_exec_comment = false;
    let mut i = 0;
    while i < n {
        let ch = c[i];
        // 1 行のコメント
        let dash_comment = ch == '-' && at(i + 1) == Some('-') && (pg || at(i + 2).is_none_or(|x| x.is_whitespace()));
        if dash_comment || (!pg && ch == '#') {
            while i < n && c[i] != '\n' {
                i += 1;
            }
            cur.push(' ');
            continue;
        }
        if ch == '/' && at(i + 1) == Some('*') {
            // MariaDB の実行されるコメント：印と版の数字だけを飛ばし、中身は文として読む
            let exec_mark = match (at(i + 2), at(i + 3)) {
                (Some('!'), _) => Some(3),
                (Some('M'), Some('!')) => Some(4),
                _ => None,
            };
            if let (false, Some(len)) = (pg, exec_mark) {
                i += len;
                while i < n && c[i].is_ascii_digit() {
                    i += 1;
                }
                in_exec_comment = true;
                cur.push(' ');
                continue;
            }
            let mut depth = 1;
            i += 2;
            while i < n && depth > 0 {
                if pg && c[i] == '/' && at(i + 1) == Some('*') {
                    depth += 1;
                    i += 2;
                } else if c[i] == '*' && at(i + 1) == Some('/') {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            cur.push(' ');
            continue;
        }
        if in_exec_comment && ch == '*' && at(i + 1) == Some('/') {
            in_exec_comment = false;
            i += 2;
            cur.push(' ');
            continue;
        }
        // 文字列と引用符付きの識別子
        if ch == '\'' || ch == '"' || (!pg && ch == '`') {
            let backslash = if pg {
                // E'…'（直前が E で、その前が識別子の一部でない）だけがバックスラッシュでエスケープする
                ch == '\''
                    && matches!(i.checked_sub(1).and_then(|k| at(k)), Some('E' | 'e'))
                    && !i.checked_sub(2).and_then(|k| at(k)).is_some_and(is_ident_char)
            } else {
                ch != '`'
            };
            cur.push(ch);
            i += 1;
            while i < n {
                let x = c[i];
                cur.push(x);
                i += 1;
                if backslash && x == '\\' {
                    if i < n {
                        cur.push(c[i]);
                        i += 1;
                    }
                } else if x == ch {
                    break;
                }
            }
            continue;
        }
        // PostgreSQL の $タグ$ … $タグ$（$1 などのパラメーターは対象外。識別子の中の $ も対象外）
        if pg && ch == '$' && !i.checked_sub(1).and_then(|k| at(k)).is_some_and(is_ident_char) {
            let mut j = i + 1;
            while j < n && (c[j].is_alphanumeric() || c[j] == '_') && !(j == i + 1 && c[j].is_ascii_digit()) {
                j += 1;
            }
            if at(j) == Some('$') {
                let tag: String = c[i..=j].iter().collect();
                let rest: String = c[j + 1..].iter().collect();
                let end = match rest.find(&tag) {
                    Some(k) => j + 1 + rest[..k].chars().count() + tag.chars().count(),
                    None => n,
                };
                cur.extend(&c[i..end]);
                i = end;
                continue;
            }
        }
        if ch == ';' {
            out.push(std::mem::take(&mut cur));
        } else {
            cur.push(ch);
        }
        i += 1;
    }
    out.push(cur);
    out.into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// 文の最初の語を大文字で返す（コメントは split_statements で取り除いてある）
pub fn first_keyword(stmt: &str) -> String {
    stmt.trim_start()
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect::<String>()
        .to_ascii_uppercase()
}

/// 文全体で最も強い操作を返す。読み取りだけなら None（ポリシーの対象外）
pub fn sql_operation(sql: &str, kind: DbKind) -> Option<Op> {
    let mut worst = None;
    for stmt in split_statements(sql, kind) {
        let kw = first_keyword(&stmt);
        if kw.is_empty() || READ_ONLY.contains(&kw.as_str()) {
            continue;
        }
        if DDL.contains(&kw.as_str()) {
            return Some(Op::QueryDdl);
        }
        worst = Some(Op::QueryWrite);
    }
    worst
}

/// テーブル表示の絞り込みの条件を、SQL に足す形（" WHERE (…)"）にする。条件が無ければ空文字列。
/// 1 つの条件だけを受け付け、「;」で別の文をつなげたものは拒否する。
/// コメントは取り除くので、末尾の「--」や閉じていない「/*」が後ろの LIMIT などを隠さない。
/// 先頭に WHERE と書いてあれば外す
pub fn where_clause(filter: Option<&str>, kind: DbKind) -> Result<String, String> {
    let stmts = split_statements(filter.unwrap_or(""), kind);
    let cond = match stmts.as_slice() {
        [] => return Ok(String::new()),
        [one] => one.as_str(),
        _ => return Err(crate::errcode::coded("whereSingle", &[])),
    };
    let cond = match cond.get(..5) {
        Some(w) if w.eq_ignore_ascii_case("WHERE") && !cond[5..].starts_with(is_ident_char) => cond[5..].trim(),
        _ => cond,
    };
    Ok(if cond.is_empty() { String::new() } else { format!(" WHERE ({cond})") })
}

#[cfg(test)]
mod tests {
    use super::*;

    const M: DbKind = DbKind::Mariadb;
    const P: DbKind = DbKind::Postgres;

    #[test]
    fn classifies_sql() {
        for k in [M, P] {
            assert_eq!(sql_operation("SELECT * FROM t", k), None);
            assert_eq!(sql_operation("  -- c\nselect 1", k), None);
            assert_eq!(sql_operation("INSERT INTO t VALUES (1)", k), Some(Op::QueryWrite));
            assert_eq!(sql_operation("SELECT 1; DROP TABLE t", k), Some(Op::QueryDdl));
            assert_eq!(sql_operation("SELECT ';' ; UPDATE t SET a=1", k), Some(Op::QueryWrite));
            // コメントの中の引用符で、次の文が隠れない
            assert_eq!(sql_operation("SELECT 1 -- don't\n; DROP TABLE t", k), Some(Op::QueryDdl));
            assert_eq!(sql_operation("SELECT 1 /* it's */; DROP TABLE t", k), Some(Op::QueryDdl));
            // コメントだけの文は数えない
            assert_eq!(sql_operation("SELECT 1; /* x */", k), None);
        }
    }

    #[test]
    fn where_clause_accepts_one_condition() {
        for k in [M, P] {
            let w = |s: &str| where_clause(Some(s), k);
            assert_eq!(where_clause(None, k).unwrap(), "");
            assert_eq!(w("  ").unwrap(), "");
            assert_eq!(w("where ").unwrap(), "");
            assert_eq!(w("a = 1;").unwrap(), " WHERE (a = 1)");
            assert_eq!(w("WHERE a = 1 -- x").unwrap(), " WHERE (a = 1)");
            assert_eq!(w("a = 1 /* x").unwrap(), " WHERE (a = 1)");
            assert_eq!(w("a = ';'").unwrap(), " WHERE (a = ';')");
            assert_eq!(w("where_x = 1").unwrap(), " WHERE (where_x = 1)");
            assert_eq!(w("日本語 = 1").unwrap(), " WHERE (日本語 = 1)");
            assert!(w("a = 1; DROP TABLE t").is_err());
        }
    }

    #[test]
    fn mariadb_syntax() {
        // バックスラッシュで ' をエスケープするので、文字列は続いている
        assert_eq!(sql_operation(r"SELECT 'a\'; DROP TABLE t'", M), None);
        // # はコメント。「--」の後ろに空白が無ければコメントではない（引き算）
        assert_eq!(sql_operation("SELECT 1 # x\n; DROP TABLE t", M), Some(Op::QueryDdl));
        assert_eq!(sql_operation("SELECT 1--1; DROP TABLE t", M), Some(Op::QueryDdl));
        // 実行されるコメントの中身は文として扱う
        assert_eq!(sql_operation("SELECT 1; /*!50000 DROP TABLE t */", M), Some(Op::QueryDdl));
        assert_eq!(sql_operation("/*M! DELETE FROM t */", M), Some(Op::QueryWrite));
        // MariaDB では $ は引用符ではない
        assert_eq!(sql_operation("SELECT $$; DROP TABLE t; $$", M), Some(Op::QueryDdl));
    }

    #[test]
    fn postgres_syntax() {
        // 標準の文字列はバックスラッシュでエスケープしない。'a\' で終わり、次の DROP は別の文
        assert_eq!(sql_operation(r"SELECT 'a\'; DROP TABLE t; --'", P), Some(Op::QueryDdl));
        // E'…' はエスケープする
        assert_eq!(sql_operation(r"SELECT E'a\'; DROP TABLE t'", P), None);
        // $$ の中の ; と引用符は文字列の一部
        assert_eq!(
            sql_operation("DO $$ BEGIN PERFORM 'it''s'; END $$; SELECT 1", P),
            Some(Op::QueryWrite)
        );
        assert_eq!(sql_operation("SELECT $tag$ ; DROP TABLE t; $tag$", P), None);
        assert_eq!(sql_operation("SELECT $a$ it's $a$; DROP TABLE t", P), Some(Op::QueryDdl));
        // $1 はパラメーター。識別子の中の $ も引用符ではない
        assert_eq!(sql_operation("SELECT a$b$ FROM t; DROP TABLE t", P), Some(Op::QueryDdl));
        // # はコメントではない。/* */ は入れ子にできる
        assert_eq!(sql_operation("SELECT 1 /* a /* b */ ; DROP TABLE t */", P), None);
    }

    #[test]
    fn production_blocks_ddl_by_default() {
        let p = Policy::default();
        assert_eq!(p.level("production", Op::QueryDdl), Level::Block);
        assert_eq!(p.level("development", Op::QueryDdl), Level::Allow);
        assert_eq!(p.level("unknown", Op::ImportTable), Level::Block);
    }

    #[test]
    fn old_policy_file_is_filled_with_defaults() {
        // 項目 dropObject を持たない古い policy.json でも、他の設定は読み、足りない項目は既定値になる
        let dir = std::env::temp_dir().join(format!("okzrdb-policy-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut old = serde_json::to_value(Policy::default()).unwrap();
        for env in ["production", "staging", "development"] {
            old[env].as_object_mut().unwrap().remove("dropObject");
        }
        old["staging"]["insertRow"] = serde_json::json!("block");
        fs::write(dir.join(FILE_NAME), old.to_string()).unwrap();

        let loaded = load(&dir);
        assert_eq!(loaded.level("staging", Op::InsertRow), Level::Block);
        assert_eq!(loaded.level("production", Op::DropObject), Level::Block);
        assert_eq!(loaded.level("development", Op::DropObject), Level::Allow);
        let _ = fs::remove_dir_all(&dir);
    }
}
