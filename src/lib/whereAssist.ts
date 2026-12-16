import type { DbKind } from "../types";

// WHERE の条件の入力補完（列名・演算子・関数）の純粋ロジック。UI には依存しない（okzMongo の lib/assist.ts に当たる）

export interface Candidate {
  /** ドロップダウンに表示する名前 */
  label: string;
  /** 実際に挿入する文字列 */
  insert: string;
  /** 挿入後のカーソル位置（insert の先頭から）。省略時は末尾 */
  caret?: number;
  column?: boolean;
}

const KEYWORDS = [
  "AND", "OR", "NOT", "IN", "LIKE", "BETWEEN", "IS NULL", "IS NOT NULL", "NULL", "TRUE", "FALSE", "EXISTS",
  "CASE", "WHEN", "THEN", "ELSE", "END", "INTERVAL", "CURRENT_DATE", "CURRENT_TIMESTAMP",
];
const FUNCTIONS = [
  "COALESCE", "NULLIF", "LOWER", "UPPER", "TRIM", "LENGTH", "CHAR_LENGTH", "SUBSTRING", "REPLACE", "CONCAT",
  "ABS", "ROUND", "FLOOR", "MOD", "CAST", "NOW", "EXTRACT",
];
const KEYWORDS_BY_KIND: Record<DbKind, string[]> = {
  mariadb: ["REGEXP"],
  postgres: ["ILIKE", "SIMILAR TO"],
};
const FUNCTIONS_BY_KIND: Record<DbKind, string[]> = {
  mariadb: ["IFNULL", "IF", "DATE", "YEAR", "MONTH", "CURDATE", "DATE_FORMAT", "DATE_ADD", "DATE_SUB", "DATEDIFF", "JSON_VALUE", "HEX"],
  postgres: ["DATE_TRUNC", "DATE_PART", "TO_CHAR", "TO_DATE", "AGE", "REGEXP_REPLACE"],
};

// 列名にすると引用符が要る語（主なもの。両方の DB の和。余分に囲んでも害はない）
const RESERVED = new Set(
  ("all analyze and any array as asc between both by case cast change character check collate column condition " +
    "constraint convert create cross current_date current_time current_timestamp current_user database default delete " +
    "desc describe distinct div do drop else end except exists explain false fetch float for foreign from fulltext " +
    "grant group groups having if ignore in index inner insert int interval into is join key keys kill lateral leading " +
    "left like limit lines load lock match mod natural not null offset on only option or order outer partition " +
    "placing primary procedure range read references regexp release rename repeat replace require returning right " +
    "rows schema select session_user set show signal some table then to trailing trigger true union unique unsigned " +
    "update usage use user using values when where while window with write xor").split(" "),
);

/** 補完の対象になる、カーソル直前の入力中の語（置換対象）。文字列・コメントの中なら null */
export function assistToken(text: string, caret: number, kind: DbKind): string | null {
  const pg = kind === "postgres";
  const identQuote = pg ? '"' : "`";
  const s = text.slice(0, caret);
  let i = 0;
  while (i < s.length) {
    const ch = s[i];
    if ((!pg && ch === "#") || (ch === "-" && s[i + 1] === "-" && (pg || /\s/.test(s[i + 2] ?? "")))) {
      const nl = s.indexOf("\n", i);
      if (nl < 0) return null;
      i = nl + 1;
    } else if (ch === "/" && s[i + 1] === "*") {
      const end = s.indexOf("*/", i + 2);
      if (end < 0) return null;
      i = end + 2;
    } else if (ch === "'" || ch === '"' || ch === identQuote) {
      const backslash = pg ? ch === "'" && /(^|[^\p{L}\p{N}_$])e$/iu.test(s.slice(0, i)) : ch !== "`";
      let j = i + 1;
      while (j < s.length && s[j] !== ch) j += backslash && s[j] === "\\" ? 2 : 1;
      // 閉じていない：識別子の引用符なら、引用符ごと入力中の語として扱う
      if (j >= s.length) return ch === identQuote ? s.slice(i) : null;
      i = j + 1;
    } else {
      i++;
    }
  }
  return /[\p{L}\p{N}_$]*$/u.exec(s)?.[0] ?? "";
}

/** そのまま書けない列名を、DB の引用符で囲む */
function quoteColumn(name: string, kind: DbKind, force: boolean): string {
  if (!force && /^[a-z_][a-z0-9_]*$/.test(name) && !RESERVED.has(name)) return name;
  return kind === "postgres" ? `"${name.replace(/"/g, '""')}"` : `\`${name.replace(/`/g, "``")}\``;
}

/** 候補を作る。force（Ctrl+Space）なら、何も入力していなくても出す */
export function buildCandidates(
  text: string,
  caret: number,
  columns: string[],
  kind: DbKind,
  force: boolean,
): { token: string; list: Candidate[] } {
  const token = assistToken(text, caret, kind);
  const none = { token: token ?? "", list: [] };
  if (token === null) return none;
  if (!force && (token === "" || /^\p{N}/u.test(token))) return none;

  const quoted = /^["`]/.test(token);
  const word = (quoted ? token.slice(1) : token).toLowerCase();
  const starts = (s: string) => s.toLowerCase().startsWith(word);

  const keywords = [...KEYWORDS, ...KEYWORDS_BY_KIND[kind]];
  const isColumn = columns.some((c) => c.toLowerCase() === word);
  // 語を打ち終えているなら出さない（Enter がそのまま検索になるように）
  if (!force && !quoted && !isColumn && keywords.some((k) => k.toLowerCase() === word)) return none;

  // 列名は前方一致を先に、続けて部分一致。演算子・関数は前方一致だけ
  const matched = [...columns.filter(starts), ...columns.filter((c) => !starts(c) && c.toLowerCase().includes(word))];
  const list: Candidate[] = matched.map((c) => ({ label: c, insert: quoteColumn(c, kind, quoted), column: true }));
  if (!quoted) {
    list.push(...keywords.filter(starts).map((k) => ({ label: k, insert: k })));
    for (const f of [...FUNCTIONS, ...FUNCTIONS_BY_KIND[kind]].filter(starts)) {
      list.push({ label: `${f}()`, insert: `${f}()`, caret: f.length + 1 });
    }
  }
  // 残った候補が入力済みの列名そのものだけなら、補うものがない
  if (!force && list.length === 1 && list[0].insert === token) return none;
  return { token, list };
}

export function applyCandidate(text: string, caret: number, token: string, cand: Candidate) {
  const start = caret - token.length;
  // 引用符付きで入力中のとき、カーソルの直後に閉じる引用符があれば重ねない
  const tail = text.slice(caret);
  const skip = /^["`]/.test(token) && tail[0] === token[0] ? 1 : 0;
  return {
    text: text.slice(0, start) + cand.insert + tail.slice(skip),
    caret: start + (cand.caret ?? cand.insert.length),
  };
}
