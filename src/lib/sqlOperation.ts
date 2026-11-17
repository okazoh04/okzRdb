import type { OperationKey } from "../policy";

// 文の先頭キーワードで、SQL が何の操作か判定する（ポリシーの判定に使う）。
// 注意：簡易な判定（コメントと文字列を除いて先頭語を見る）。DB 側の権限とは別物で、最終的な守りにはならない

const READ_ONLY = new Set(["SELECT", "SHOW", "DESCRIBE", "DESC", "EXPLAIN"]);
const DDL = new Set(["CREATE", "ALTER", "DROP", "TRUNCATE", "RENAME", "GRANT", "REVOKE"]);

// 文字列・バッククォート・コメントの中の ";" を区切りと見なさないように、文に分ける
export function splitStatements(sql: string): string[] {
  const out: string[] = [];
  let cur = "";
  let quote: string | null = null;
  for (let i = 0; i < sql.length; i++) {
    const ch = sql[i];
    if (quote) {
      cur += ch;
      if (ch === "\\" && quote !== "`" && i + 1 < sql.length) {
        cur += sql[++i];
      } else if (ch === quote) {
        quote = null;
      }
      continue;
    }
    if (ch === "'" || ch === '"' || ch === "`") {
      quote = ch;
      cur += ch;
    } else if (ch === ";") {
      out.push(cur);
      cur = "";
    } else {
      cur += ch;
    }
  }
  out.push(cur);
  return out.map((s) => s.trim()).filter((s) => s.length > 0);
}

// 先頭の空白とコメント（-- / # / 複数行の コメント）を飛ばして、最初の語を大文字で返す
export function firstKeyword(stmt: string): string {
  let s = stmt;
  for (;;) {
    s = s.replace(/^\s+/, "");
    if (s.startsWith("--") || s.startsWith("#")) {
      const nl = s.indexOf("\n");
      s = nl < 0 ? "" : s.slice(nl + 1);
    } else if (s.startsWith("/*")) {
      const end = s.indexOf("*/");
      s = end < 0 ? "" : s.slice(end + 2);
    } else {
      break;
    }
  }
  const m = s.match(/^[A-Za-z]+/);
  return m ? m[0].toUpperCase() : "";
}

/** 文全体で最も強い操作を返す。読み取りだけなら null（ポリシーの対象外） */
export function sqlOperation(sql: string): OperationKey | null {
  let worst: OperationKey | null = null;
  for (const stmt of splitStatements(sql)) {
    const kw = firstKeyword(stmt);
    if (!kw || READ_ONLY.has(kw)) continue;
    if (DDL.has(kw)) return "queryDdl";
    worst = "queryWrite";
  }
  return worst;
}
