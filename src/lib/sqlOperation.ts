import type { OperationKey } from "../policy";
import type { DbKind } from "../types";

// 文の先頭キーワードで、SQL が何の操作か判定する（ポリシーの判定に使う）。
// Rust 側の policy::sql_operation と同じ規則（正はバックエンド。こちらは事前の確認用）。
// 注意：簡易な判定。DB 側の権限とは別物で、最終的な守りにはならない

const READ_ONLY = new Set(["SELECT", "SHOW", "DESCRIBE", "DESC", "EXPLAIN"]);
const DDL = new Set(["CREATE", "ALTER", "DROP", "TRUNCATE", "RENAME", "GRANT", "REVOKE"]);

const isIdentChar = (c: string | undefined) => !!c && /[\p{L}\p{N}_$]/u.test(c);

/**
 * 文字列・引用符付きの識別子・コメントの外の ";" で文に分ける。コメントは空白に置き換える。
 * DB の構文に合わせる（ずれると、文字列やコメントの中に次の文が隠れて、判定をすり抜ける）。
 * - MariaDB: '…' "…" はバックスラッシュでエスケープ、`…` はしない。コメントは # と「-- 」と /* * /。
 *   /*! … * / と /*M! … * / は実行されるので、中身を文として扱う
 * - PostgreSQL: '…' はバックスラッシュでエスケープしない（E'…' だけする）。$タグ$ … $タグ$ も文字列。
 *   コメントは -- と /* * /（入れ子にできる）
 */
export function splitStatements(sql: string, kind: DbKind): string[] {
  const pg = kind === "postgres";
  const c = Array.from(sql);
  const n = c.length;
  const out: string[] = [];
  let cur = "";
  let inExecComment = false;
  let i = 0;
  while (i < n) {
    const ch = c[i];
    // 1 行のコメント
    const dashComment = ch === "-" && c[i + 1] === "-" && (pg || c[i + 2] === undefined || /\s/.test(c[i + 2]));
    if (dashComment || (!pg && ch === "#")) {
      while (i < n && c[i] !== "\n") i++;
      cur += " ";
      continue;
    }
    if (ch === "/" && c[i + 1] === "*") {
      // MariaDB の実行されるコメント：印と版の数字だけを飛ばし、中身は文として読む
      const execMark = c[i + 2] === "!" ? 3 : c[i + 2] === "M" && c[i + 3] === "!" ? 4 : 0;
      if (!pg && execMark) {
        i += execMark;
        while (i < n && /[0-9]/.test(c[i])) i++;
        inExecComment = true;
        cur += " ";
        continue;
      }
      let depth = 1;
      i += 2;
      while (i < n && depth > 0) {
        if (pg && c[i] === "/" && c[i + 1] === "*") {
          depth++;
          i += 2;
        } else if (c[i] === "*" && c[i + 1] === "/") {
          depth--;
          i += 2;
        } else {
          i++;
        }
      }
      cur += " ";
      continue;
    }
    if (inExecComment && ch === "*" && c[i + 1] === "/") {
      inExecComment = false;
      i += 2;
      cur += " ";
      continue;
    }
    // 文字列と引用符付きの識別子
    if (ch === "'" || ch === '"' || (!pg && ch === "`")) {
      const backslash = pg
        ? ch === "'" && (c[i - 1] === "E" || c[i - 1] === "e") && !isIdentChar(c[i - 2])
        : ch !== "`";
      cur += ch;
      i++;
      while (i < n) {
        const x = c[i++];
        cur += x;
        if (backslash && x === "\\") {
          if (i < n) cur += c[i++];
        } else if (x === ch) {
          break;
        }
      }
      continue;
    }
    // PostgreSQL の $タグ$ … $タグ$（$1 などのパラメーター、識別子の中の $ は対象外）
    if (pg && ch === "$" && !isIdentChar(c[i - 1])) {
      let j = i + 1;
      while (j < n && /[\p{L}\p{N}_]/u.test(c[j]) && !(j === i + 1 && /[0-9]/.test(c[j]))) j++;
      if (c[j] === "$") {
        const tag = c.slice(i, j + 1).join("");
        const rest = c.slice(j + 1).join("");
        const k = rest.indexOf(tag);
        const end = k < 0 ? n : j + 1 + Array.from(rest.slice(0, k)).length + Array.from(tag).length;
        cur += c.slice(i, end).join("");
        i = end;
        continue;
      }
    }
    if (ch === ";") {
      out.push(cur);
      cur = "";
    } else {
      cur += ch;
    }
    i++;
  }
  out.push(cur);
  return out.map((s) => s.trim()).filter((s) => s.length > 0);
}

/** 文の最初の語を大文字で返す（コメントは splitStatements で取り除いてある） */
export function firstKeyword(stmt: string): string {
  const m = stmt.trimStart().match(/^[A-Za-z]+/);
  return m ? m[0].toUpperCase() : "";
}

/** 文全体で最も強い操作を返す。読み取りだけなら null（ポリシーの対象外） */
export function sqlOperation(sql: string, kind: DbKind): OperationKey | null {
  let worst: OperationKey | null = null;
  for (const stmt of splitStatements(sql, kind)) {
    const kw = firstKeyword(stmt);
    if (!kw || READ_ONLY.has(kw)) continue;
    if (DDL.has(kw)) return "queryDdl";
    worst = "queryWrite";
  }
  return worst;
}
