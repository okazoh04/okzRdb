//! 環境別の操作ポリシー（許可・警告・禁止）。バックエンドで保存し、バックエンドで判定する。
//! 「禁止」はここで必ず止める。「警告」は確認ダイアログ（フロント）で扱う。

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
    ImportTable,
    RestoreDatabase,
    QueryWrite,
    QueryDdl,
}

impl Op {
    pub fn label(self) -> &'static str {
        match self {
            Op::InsertRow => "行の追加",
            Op::UpdateRow => "行の更新",
            Op::DeleteRow => "行の削除",
            Op::ImportTable => "インポート",
            Op::RestoreDatabase => "DB リストア",
            Op::QueryWrite => "クエリでの書き込み",
            Op::QueryDdl => "クエリでの DDL",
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
                drop_table: Block,
                truncate_table: Block,
                import_table: Block,
                restore_database: Block,
                query_write: Warn,
                query_ddl: Block,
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
            Op::ImportTable => levels.import_table,
            Op::RestoreDatabase => levels.restore_database,
            Op::QueryWrite => levels.query_write,
            Op::QueryDdl => levels.query_ddl,
        }
    }
}

const FILE_NAME: &str = "policy.json";

/// データフォルダの policy.json を読む。無い・壊れている場合は既定値
pub fn load(dir: &Path) -> Policy {
    fs::read_to_string(dir.join(FILE_NAME))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save(dir: &Path, policy: &Policy) -> Result<(), String> {
    let text = serde_json::to_string_pretty(policy).map_err(|e| e.to_string())?;
    let path = dir.join(FILE_NAME);
    let tmp = dir.join(format!("{FILE_NAME}.tmp"));
    fs::write(&tmp, text).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

/// 環境の表示名（エラー文に使う）
pub fn env_label(environment: &str) -> &'static str {
    match environment {
        "staging" => "検証",
        "development" => "開発",
        _ => "本番",
    }
}

// ---- SQL の操作判定（フロントの sqlOperation と同じ規則）----

const READ_ONLY: &[&str] = &["SELECT", "SHOW", "DESCRIBE", "DESC", "EXPLAIN"];
const DDL: &[&str] = &["CREATE", "ALTER", "DROP", "TRUNCATE", "RENAME", "GRANT", "REVOKE"];

/// 文字列・バッククォート・コメントの外の ";" で文に分ける
pub fn split_statements(sql: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut chars = sql.chars().peekable();
    while let Some(ch) = chars.next() {
        if let Some(q) = quote {
            cur.push(ch);
            if ch == '\\' && q != '`' {
                if let Some(next) = chars.next() {
                    cur.push(next);
                }
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' | '`' => {
                quote = Some(ch);
                cur.push(ch);
            }
            ';' => {
                out.push(std::mem::take(&mut cur));
            }
            _ => cur.push(ch),
        }
    }
    out.push(cur);
    out.into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// 先頭の空白とコメント（-- / # / 複数行の コメント）を飛ばして、最初の語を大文字で返す
pub fn first_keyword(stmt: &str) -> String {
    let mut s = stmt.trim_start();
    loop {
        if s.starts_with("--") || s.starts_with('#') {
            s = match s.find('\n') {
                Some(i) => &s[i + 1..],
                None => "",
            };
        } else if s.starts_with("/*") {
            s = match s.find("*/") {
                Some(i) => &s[i + 2..],
                None => "",
            };
        } else {
            break;
        }
        s = s.trim_start();
    }
    s.chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect::<String>()
        .to_ascii_uppercase()
}

/// 文全体で最も強い操作を返す。読み取りだけなら None（ポリシーの対象外）
pub fn sql_operation(sql: &str) -> Option<Op> {
    let mut worst = None;
    for stmt in split_statements(sql) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_sql() {
        assert_eq!(sql_operation("SELECT * FROM t"), None);
        assert_eq!(sql_operation("  -- c\nselect 1"), None);
        assert_eq!(sql_operation("INSERT INTO t VALUES (1)"), Some(Op::QueryWrite));
        assert_eq!(sql_operation("SELECT 1; DROP TABLE t"), Some(Op::QueryDdl));
        assert_eq!(sql_operation("SELECT ';' ; UPDATE t SET a=1"), Some(Op::QueryWrite));
    }

    #[test]
    fn production_blocks_ddl_by_default() {
        let p = Policy::default();
        assert_eq!(p.level("production", Op::QueryDdl), Level::Block);
        assert_eq!(p.level("development", Op::QueryDdl), Level::Allow);
        assert_eq!(p.level("unknown", Op::ImportTable), Level::Block);
    }
}
