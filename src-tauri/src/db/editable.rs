//! クエリの結果を表の中で編集できるかの判定。
//! 1 つのテーブルの列をそのまま取り、行を特定するキーが結果に含まれる SELECT だけを認める。
//! 迷う形はすべて「編集できない」にする（別の列や行に書き込まないため）。

use super::{DbKind, EditTarget, QueryResult, RowKey, Session};

/// テーブルの形（編集できるかの判定に使う）
pub struct TableShape {
    pub columns: Vec<String>,
    pub row_key: RowKey,
    pub binary_columns: Vec<String>,
}

#[derive(Debug, PartialEq)]
enum Tok {
    /// 引用符のない語
    Word(String),
    /// 引用符付きの識別子
    Quoted(String),
    Punct(char),
    /// 文字列・数値
    Other,
}

/// FROM のテーブル（database が None なら、選んでいる DB・スキーマ）
#[derive(Debug, PartialEq)]
struct Source {
    database: Option<String>,
    table: String,
}

/// テーブルの後ろに続けてよい句の始まり
const CLAUSES: &[&str] = &["WHERE", "ORDER", "LIMIT", "OFFSET", "FETCH"];
/// これがあると、行が元のテーブルの行と対応しない（かっこの中は見ない）
const REJECT: &[&str] =
    &["UNION", "INTERSECT", "EXCEPT", "MINUS", "GROUP", "HAVING", "WINDOW", "INTO", "PROCEDURE", "SELECT"];
/// 引用符なしで書くと、列ではなく値になる語（同じ名前の列と取り違えないため）
const PSEUDO: &[&str] = &[
    "USER", "CURRENT_USER", "SESSION_USER", "SYSTEM_USER", "CURRENT_ROLE", "CURRENT_CATALOG", "CURRENT_SCHEMA",
    "CURRENT_DATE", "CURRENT_TIME", "CURRENT_TIMESTAMP", "LOCALTIME", "LOCALTIMESTAMP", "UTC_DATE", "UTC_TIME",
    "UTC_TIMESTAMP", "NULL", "TRUE", "FALSE", "DEFAULT",
];

/// コメントを除いた 1 文を語に分ける。読み切れない形（PostgreSQL の $…$ など）は None
fn tokens(stmt: &str, kind: DbKind) -> Option<Vec<Tok>> {
    let pg = kind == DbKind::Postgres;
    let c: Vec<char> = stmt.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
        } else if ch.is_alphanumeric() || ch == '_' {
            let start = i;
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_' || c[i] == '$') {
                i += 1;
            }
            out.push(if ch.is_numeric() { Tok::Other } else { Tok::Word(c[start..i].iter().collect()) });
        } else if ch == '\'' || ch == '"' || (!pg && ch == '`') {
            let ident = if pg { ch == '"' } else { ch == '`' };
            let escape = !ident && (!pg || (matches!(c.get(i.wrapping_sub(1)), Some('E' | 'e')) && word_in(out.last(), &["E"])));
            let mut s = String::new();
            i += 1;
            loop {
                let x = *c.get(i)?;
                i += 1;
                if escape && x == '\\' {
                    i += 1;
                } else if x == ch {
                    if c.get(i) != Some(&ch) {
                        break;
                    }
                    s.push(ch);
                    i += 1;
                } else {
                    s.push(x);
                }
            }
            out.push(if ident { Tok::Quoted(s) } else { Tok::Other });
        } else if ch == '$' {
            return None;
        } else {
            out.push(Tok::Punct(ch));
            i += 1;
        }
    }
    Some(out)
}

fn word_in(t: Option<&Tok>, words: &[&str]) -> bool {
    matches!(t, Some(Tok::Word(w)) if words.iter().any(|x| w.eq_ignore_ascii_case(x)))
}

fn name(t: Option<&Tok>, kind: DbKind) -> Option<String> {
    match t? {
        Tok::Quoted(s) => Some(s.clone()),
        // PostgreSQL は引用符のない名前を小文字にする
        Tok::Word(w) if kind == DbKind::Postgres => Some(w.to_lowercase()),
        Tok::Word(w) => Some(w.clone()),
        _ => None,
    }
}

/// 「SELECT 列, … FROM テーブル [別名] [WHERE …] [ORDER BY …] [LIMIT …]」の形なら、そのテーブルを返す。
/// 列は「*」「列」「別名.列」「別名.*」だけ（式・関数・AS・DISTINCT・JOIN などがあれば None）
fn single_table(sql: &str, kind: DbKind) -> Option<Source> {
    let stmts = crate::policy::split_statements(sql, kind);
    let [stmt] = stmts.as_slice() else { return None };
    let t = tokens(stmt, kind)?;
    let dot = |i: usize| t.get(i) == Some(&Tok::Punct('.'));
    if !word_in(t.first(), &["SELECT"]) {
        return None;
    }
    let mut i = 1;
    loop {
        let first = i;
        while t.get(i) != Some(&Tok::Punct('*')) {
            name(t.get(i), kind)?;
            if !dot(i + 1) {
                break;
            }
            i += 2;
        }
        if i == first && word_in(t.get(i), PSEUDO) {
            return None;
        }
        i += 1;
        if t.get(i) == Some(&Tok::Punct(',')) {
            i += 1;
        } else if word_in(t.get(i), &["FROM"]) {
            i += 1;
            break;
        } else {
            return None;
        }
    }
    let mut source = Source { database: None, table: name(t.get(i), kind)? };
    i += 1;
    if dot(i) {
        source = Source { database: Some(source.table), table: name(t.get(i + 1), kind)? };
        i += 2;
    }
    if word_in(t.get(i), &["AS"]) {
        name(t.get(i + 1), kind)?;
        i += 2;
    } else if i < t.len() && !word_in(t.get(i), CLAUSES) {
        name(t.get(i), kind)?;
        i += 1;
    }
    if i < t.len() && !word_in(t.get(i), CLAUSES) {
        return None;
    }
    let mut depth = 0;
    for tok in &t[i..] {
        match tok {
            Tok::Punct('(') => depth += 1,
            Tok::Punct(')') => depth -= 1,
            _ if depth == 0 && word_in(Some(tok), REJECT) => return None,
            _ => {}
        }
    }
    Some(source)
}

/// 結果の列を、テーブルの列に対応させる。キーがそろわない・重複がある・バイナリのキーなら None
fn match_columns(result: &[String], shape: &TableShape, kind: DbKind) -> Option<Vec<String>> {
    let mut columns: Vec<String> = Vec::new();
    for r in result {
        // MariaDB の列名は大文字・小文字を区別しない（結果には書いたとおりの名前が出る）
        let c = shape
            .columns
            .iter()
            .find(|c| *c == r || (kind == DbKind::Mariadb && c.to_lowercase() == r.to_lowercase()))?;
        if columns.contains(c) {
            return None;
        }
        columns.push(c.clone());
    }
    let keys = shape.row_key.columns();
    // クエリの結果ではバイナリの値の形が決まらない（文字列か base64）ので、バイナリのキーでは行を指せない
    let ok = !keys.is_empty() && keys.iter().all(|k| columns.contains(k) && !shape.binary_columns.contains(k));
    ok.then_some(columns)
}

/// 結果を編集できるなら、書き込み先を返す。調べられなければ編集できない扱いにする
pub async fn edit_target(
    session: &dyn Session,
    kind: DbKind,
    database: Option<&str>,
    sql: &str,
    result: &QueryResult,
) -> Option<EditTarget> {
    if result.columns.is_empty() {
        return None;
    }
    let source = single_table(sql, kind)?;
    let database = source.database.or_else(|| database.filter(|d| !d.is_empty()).map(str::to_string))?;
    let shape = session.table_shape(&database, &source.table).await.ok()?;
    let columns = match_columns(&result.columns, &shape, kind)?;
    Some(EditTarget {
        database,
        table: source.table,
        columns,
        row_key: shape.row_key,
        binary_columns: shape.binary_columns,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const M: DbKind = DbKind::Mariadb;
    const P: DbKind = DbKind::Postgres;

    fn src(sql: &str, k: DbKind) -> Option<(Option<String>, String)> {
        single_table(sql, k).map(|s| (s.database, s.table))
    }

    #[test]
    fn accepts_plain_single_table() {
        for k in [M, P] {
            for sql in [
                "SELECT * FROM t",
                "select id, name from t;",
                "SELECT x.id, x.* FROM t AS x WHERE a = 'UNION' -- c",
                "SELECT * FROM t x WHERE id IN (SELECT id FROM u GROUP BY id) ORDER BY id LIMIT 5 OFFSET 1",
            ] {
                assert_eq!(src(sql, k), Some((None, "t".into())), "{sql}");
            }
        }
        assert_eq!(src("SELECT * FROM `d`.`a``b` LIMIT 100;", M), Some((Some("d".into()), "a`b".into())));
        assert_eq!(src("SELECT * FROM S.\"T\"", P), Some((Some("s".into()), "T".into())));
        assert_eq!(src(r"SELECT * FROM t WHERE a = 'x\' UNION '", M), Some((None, "t".into())));
    }

    #[test]
    fn rejects_everything_else() {
        for k in [M, P] {
            for sql in [
                "SELECT id, name AS id2 FROM t",
                "SELECT id, name x FROM t",
                "SELECT upper(name) FROM t",
                "SELECT id, n + 1 FROM t",
                "SELECT DISTINCT id FROM t",
                "SELECT DISTINCT * FROM t",
                "SELECT id, current_user FROM t",
                "SELECT 1",
                "SELECT * FROM t, u",
                "SELECT * FROM t JOIN u ON 1 = 1",
                "SELECT * FROM t x JOIN u ON 1 = 1",
                "SELECT * FROM t NATURAL JOIN u",
                "SELECT * FROM (SELECT * FROM t) x",
                "SELECT * FROM t AS x(b, a)",
                "SELECT * FROM t WHERE a = 1 UNION SELECT * FROM u",
                "SELECT id FROM t GROUP BY id",
                "SELECT id FROM t WHERE a = 1 GROUP BY id",
                "SELECT * FROM t FOR SYSTEM_TIME AS OF '2024-01-01'",
                "SELECT * FROM t; SELECT * FROM u",
                "WITH t AS (SELECT 1) SELECT * FROM t",
                "UPDATE t SET a = 1",
                "SHOW TABLES",
            ] {
                assert_eq!(src(sql, k), None, "{sql}");
            }
        }
    }

    #[test]
    fn matches_result_columns() {
        let shape = |key: RowKey| TableShape {
            columns: vec!["id".into(), "name".into(), "bin".into()],
            row_key: key,
            binary_columns: vec!["bin".into()],
        };
        let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let pk = shape(RowKey::Primary { columns: v(&["id"]) });
        assert_eq!(match_columns(&v(&["name", "ID"]), &pk, M), Some(v(&["name", "id"])));
        assert_eq!(match_columns(&v(&["name", "ID"]), &pk, P), None);
        assert_eq!(match_columns(&v(&["name"]), &pk, M), None);
        assert_eq!(match_columns(&v(&["id", "id"]), &pk, M), None);
        assert_eq!(match_columns(&v(&["id", "other"]), &pk, M), None);
        assert_eq!(match_columns(&v(&["id"]), &shape(RowKey::RowHash), M), None);
        assert_eq!(match_columns(&v(&["bin"]), &shape(RowKey::Primary { columns: v(&["bin"]) }), M), None);
    }
}
