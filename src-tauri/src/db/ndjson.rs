//! NDJSON（1 行 1 件の JSON）の全件入出力のうち、DB によらない部分。
//! 形式：1 行が 1 件のオブジェクト（列名 → 値）。バイナリは {"$binary": "<base64>"}。
//! DB ダンプは ZIP に schema/<テーブル>.sql と data/<テーブル>.ndjson を入れる。

use std::io::BufRead;

use base64::Engine;
use serde_json::{Map, Value};

/// 1 回の INSERT に入れる最大の列×行の数（プレースホルダの上限に余裕を持たせる。PostgreSQL は 65535）
pub const MAX_PLACEHOLDERS: usize = 60_000;
pub const MAX_BATCH_ROWS: usize = 1000;

/// バイナリの値 {"$binary": "<base64>"}
pub fn binary_json(bytes: &[u8]) -> Value {
    let mut m = Map::new();
    m.insert(
        "$binary".to_string(),
        Value::from(base64::engine::general_purpose::STANDARD.encode(bytes)),
    );
    Value::Object(m)
}

/// {"$binary": ...} ならバイト列に戻す（base64 として読めなければ None）
pub fn binary_bytes(v: &Value) -> Option<Vec<u8>> {
    match v {
        Value::Object(o) => match o.get("$binary") {
            Some(Value::String(b)) => base64::engine::general_purpose::STANDARD.decode(b).ok(),
            _ => None,
        },
        _ => None,
    }
}

/// バインドしたときの大きさの目安（バイナリは base64 を戻した長さ）
pub fn value_bytes(v: &Value) -> usize {
    match v {
        Value::String(s) => s.len(),
        Value::Object(o) => match o.get("$binary") {
            Some(Value::String(b)) => b.len() / 4 * 3,
            _ => v.to_string().len(),
        },
        Value::Array(_) => v.to_string().len(),
        _ => 8,
    }
}

/// NDJSON を 1 件ずつ読む。空行は飛ばし、全件の列名が 1 件目と同じであることを確かめる
pub struct Rows<R> {
    lines: std::iter::Enumerate<std::io::Lines<R>>,
    columns: Option<Vec<String>>,
}

impl<R: BufRead> Rows<R> {
    pub fn new(reader: R) -> Self {
        Self { lines: reader.lines().enumerate(), columns: None }
    }

    /// 1 件目の列名（まだ読んでいなければ None）
    pub fn columns(&self) -> Option<&[String]> {
        self.columns.as_deref()
    }
}

impl<R: BufRead> Iterator for Rows<R> {
    type Item = Result<Map<String, Value>, String>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let (idx, line) = self.lines.next()?;
            let line = match line {
                Ok(l) => l,
                Err(e) => return Some(Err(e.to_string())),
            };
            if line.trim().is_empty() {
                continue;
            }
            let no = (idx + 1).to_string();
            let v: Value = match serde_json::from_str(&line) {
                Ok(v) => v,
                Err(e) => return Some(Err(crate::errcode::coded("jsonLine", &[&no, &e.to_string()]))),
            };
            let Value::Object(obj) = v else {
                return Some(Err(crate::errcode::coded("jsonNotObject", &[&no])));
            };
            let names = self.columns.get_or_insert_with(|| obj.keys().cloned().collect());
            if obj.len() != names.len() || names.iter().any(|k| !obj.contains_key(k)) {
                return Some(Err(crate::errcode::coded("columnMismatch", &[&no])));
            }
            return Some(Ok(obj));
        }
    }
}

/// 途中でコミットするときの状態。every 行ごとに COMMIT して、次のトランザクションを始める
pub struct Commits {
    pub every: u64,
    /// コミット済みの行数（途中で失敗したときに、どこまで入ったかを伝える）
    pub committed: u64,
    pub pending: u64,
}

impl Commits {
    /// commit_every が None か 0 なら、全体を 1 つのトランザクションにする
    pub fn new(commit_every: Option<u64>) -> Self {
        let every = commit_every.filter(|n| *n > 0).unwrap_or(u64::MAX);
        Self { every, committed: 0, pending: 0 }
    }

    /// 入れた行を数え、区切りに達したら true（呼び出し側がコミットして `committed_now` を呼ぶ）
    pub fn add(&mut self, rows: u64) -> bool {
        self.pending += rows;
        self.pending >= self.every
    }

    pub fn committed_now(&mut self) {
        self.committed += self.pending;
        self.pending = 0;
    }
}

/// 1 回の INSERT にまとめる行数。途中でコミットするなら、コミットの区切りを越えてまとめない
pub fn batch_limit(columns: usize, commits: Option<&Commits>) -> usize {
    let mut limit = (MAX_PLACEHOLDERS / columns.max(1)).clamp(1, MAX_BATCH_ROWS);
    if let Some(c) = commits {
        limit = limit.min((c.every - c.pending).clamp(1, usize::MAX as u64) as usize);
    }
    limit
}

/// インポートの失敗を、コミット済みの行があればその数を添えたエラーにする
pub fn import_error(e: String, commits: &Commits) -> String {
    if commits.committed > 0 {
        crate::errcode::coded_with_cause("importPartial", &[&commits.committed.to_string()], &e)
    } else {
        e
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_check_columns() {
        let text = "{\"a\":1,\"b\":2}\n\n{\"b\":3,\"a\":4}\n{\"a\":5}\n";
        let mut rows = Rows::new(text.as_bytes());
        assert!(rows.next().unwrap().is_ok());
        // 順番が違っても列名が同じならよい
        assert!(rows.next().unwrap().is_ok());
        assert_eq!(rows.columns().unwrap(), ["a", "b"]);
        // 列が足りなければ、その行番号（空行も数える）でエラー
        assert_eq!(rows.next().unwrap().unwrap_err(), crate::errcode::coded("columnMismatch", &["4"]));
    }

    #[test]
    fn binary_round_trip() {
        let v = binary_json(&[0, 255, 16]);
        assert_eq!(binary_bytes(&v).unwrap(), vec![0, 255, 16]);
        assert_eq!(value_bytes(&v), 3);
        assert!(binary_bytes(&Value::from("x")).is_none());
    }

    #[test]
    fn batch_respects_commit_interval() {
        let mut c = Commits::new(Some(10));
        assert_eq!(batch_limit(3, Some(&c)), 10);
        assert!(!c.add(7));
        assert_eq!(batch_limit(3, Some(&c)), 3);
        assert!(c.add(3));
        c.committed_now();
        assert_eq!(c.committed, 10);
        assert_eq!(batch_limit(100_000, None), 1);
        assert_eq!(Commits::new(Some(0)).every, u64::MAX);
    }
}
