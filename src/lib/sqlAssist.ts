import type { DbKind } from "../types";

// SQL の入力補完（テーブル名・列名・キーワード・関数）の純粋ロジック。UI には依存しない（okzMongo の lib/assist.ts に当たる）。
// テーブル表示の WHERE 欄と、クエリパッドで共通に使う

export interface Candidate {
  /** ドロップダウンに表示する名前 */
  label: string;
  /** 実際に挿入する文字列 */
  insert: string;
  /** 挿入後のカーソル位置（insert の先頭から）。省略時は末尾 */
  caret?: number;
  kind: "column" | "table" | "keyword";
  /** 補足表示（列のテーブル名） */
  detail?: string;
}

const KEYWORDS = [
  "AND", "OR", "NOT", "IN", "LIKE", "BETWEEN", "IS NULL", "IS NOT NULL", "NULL", "TRUE", "FALSE", "EXISTS",
  "CASE", "WHEN", "THEN", "ELSE", "END", "INTERVAL", "CURRENT_DATE", "CURRENT_TIMESTAMP",
];
// クエリパッドだけで出すもの
const STATEMENT_KEYWORDS = [
  "SELECT", "FROM", "WHERE", "GROUP BY", "ORDER BY", "HAVING", "LIMIT", "OFFSET", "DISTINCT", "AS", "ASC", "DESC",
  "JOIN", "INNER JOIN", "LEFT JOIN", "RIGHT JOIN", "CROSS JOIN", "ON", "USING", "UNION", "UNION ALL", "WITH",
  "INSERT INTO", "VALUES", "UPDATE", "SET", "DELETE FROM", "DEFAULT",
  "CREATE TABLE", "ALTER TABLE", "DROP TABLE", "TRUNCATE TABLE", "EXPLAIN",
];
const STATEMENT_KEYWORDS_BY_KIND: Record<DbKind, string[]> = {
  mariadb: ["SHOW TABLES", "SHOW COLUMNS FROM", "SHOW CREATE TABLE", "DESCRIBE", "ON DUPLICATE KEY UPDATE"],
  postgres: ["FULL JOIN", "RETURNING", "ON CONFLICT", "DO NOTHING", "DO UPDATE SET", "NULLS FIRST", "NULLS LAST"],
};
const AGGREGATES = ["COUNT", "SUM", "AVG", "MIN", "MAX", "ROW_NUMBER"];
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

/** そのまま書けない名前を、DB の引用符で囲む */
function quoteName(name: string, kind: DbKind, force: boolean): string {
  if (!force && /^[a-z_][a-z0-9_]*$/.test(name) && !RESERVED.has(name)) return name;
  return kind === "postgres" ? `"${name.replace(/"/g, '""')}"` : `\`${name.replace(/`/g, "``")}\``;
}

/** 文字列・コメントを、長さを変えずに空白にする（引用符付きの識別子は残す）。文の形を読むために使う */
function maskLiterals(text: string, kind: DbKind): string {
  const pg = kind === "postgres";
  const blank = (m: string) => " ".repeat(m.length);
  const re = pg
    ? /("(?:[^"]|"")*")|\$(\w*)\$[\s\S]*?\$\2\$|--[^\n]*|\/\*[\s\S]*?\*\/|\b[eE]'(?:[^'\\]|\\[\s\S])*'|'[^']*'/g
    : /(`[^`]*`)|#[^\n]*|--(?=\s)[^\n]*|\/\*[\s\S]*?\*\/|'(?:[^'\\]|\\[\s\S])*'|"(?:[^"\\]|\\[\s\S])*"/g;
  // 引用符付きの識別子の中の ; や , は区切りと取り違えないが、そのまま残す（名前として読むため）
  return text.replace(re, (m, ident?: string) => (ident !== undefined ? m : blank(m)));
}

export interface TableRef {
  /** 「DB名.テーブル名」と書かれたときの DB（PostgreSQL ではスキーマ） */
  database: string | null;
  table: string;
  alias: string | null;
}

const IDENT = String.raw`(?:"(?:[^"]|"")*"|\x60(?:[^\x60]|\x60\x60)*\x60|[\p{L}_][\p{L}\p{N}_$]*)`;
const QUALIFIED = String.raw`(${IDENT})(?:\s*\.\s*(${IDENT}))?`;

function unquote(name: string): string {
  const q = name[0];
  return q === '"' || q === "`" ? name.slice(1, -1).split(q + q).join(q) : name;
}

/** カーソルのある文（; で区切る） */
function statementAt(masked: string, caret: number): { start: number; end: number } {
  let start = 0;
  for (const m of masked.matchAll(/"[^"]*"|`[^`]*`|;/g)) {
    if (m[0] !== ";") continue;
    if (m.index >= caret) return { start, end: m.index };
    start = m.index + 1;
  }
  return { start, end: masked.length };
}

/** 文の中で使われているテーブル（FROM・JOIN・UPDATE・INTO・TABLE の後ろと、FROM の「,」の続き） */
function tableRefs(stmt: string): TableRef[] {
  const refs: TableRef[] = [];
  const head = /\b(?:FROM|JOIN|UPDATE|INTO|TABLE)\s+/giu;
  while (head.exec(stmt)) {
    const item = new RegExp(String.raw`${QUALIFIED}(?:\s+(?:AS\s+)?(${IDENT}))?\s*(,\s*)?`, "iuy");
    item.lastIndex = head.lastIndex;
    for (let m = item.exec(stmt); m; m = item.exec(stmt)) {
      const alias = m[3] && !RESERVED.has(m[3].toLowerCase()) && m[3].toLowerCase() !== "full" ? unquote(m[3]) : null;
      refs.push(
        m[2] ? { database: unquote(m[1]), table: unquote(m[2]), alias } : { database: null, table: unquote(m[1]), alias },
      );
      if (!m[4]) break;
    }
  }
  return refs;
}

export interface SqlContext {
  token: string;
  /** 「u.」の u（別名・テーブル名・DB 名） */
  qualifier: string | null;
  /** テーブル名を書く場所か（FROM・JOIN などの直後） */
  tableSlot: boolean;
  refs: TableRef[];
}

/** カーソルの位置で何を補うかを調べる。文字列・コメントの中なら null */
export function sqlContext(text: string, caret: number, kind: DbKind): SqlContext | null {
  const token = assistToken(text, caret, kind);
  if (token === null) return null;
  const masked = maskLiterals(text, kind);
  const { start, end } = statementAt(masked, caret);
  const before = masked.slice(start, caret - token.length);
  const q = new RegExp(String.raw`(?:^|[^\p{L}\p{N}_$])(${IDENT})\.$`, "u").exec(before);
  // 入力中の語は、テーブルの参照として読まない
  const rest = `${before} ${masked.slice(caret, end)}`;
  return {
    token,
    qualifier: q ? unquote(q[1]) : null,
    tableSlot: new RegExp(
      String.raw`\b(?:FROM|JOIN|UPDATE|INTO|TABLE|DESCRIBE)\s+(?:${QUALIFIED}(?:\s+(?:AS\s+)?${IDENT})?\s*,\s*)*(?:${IDENT}\.)?$`,
      "iu",
    ).test(before),
    refs: tableRefs(rest),
  };
}

export interface AssistSource {
  columns: { name: string; table?: string }[];
  tables: string[];
  /** condition：WHERE の条件だけ。statement：SQL の文。none：「u.」の後ろなど、名前だけを出す */
  keywords: "condition" | "statement" | "none";
}

const MAX_CANDIDATES = 100;

/** 入力中の語に合う候補を作る。force（Ctrl+Space と「.」の直後）なら、何も入力していなくても出す */
export function buildCandidates(token: string, src: AssistSource, kind: DbKind, force: boolean): Candidate[] {
  if (!force && (token === "" || /^\p{N}/u.test(token))) return [];

  const quoted = /^["`]/.test(token);
  const word = (quoted ? token.slice(1) : token).toLowerCase();
  const starts = (s: string) => s.toLowerCase().startsWith(word);
  const same = (s: string) => s.toLowerCase() === word;
  // 名前は前方一致を先に、続けて部分一致。キーワード・関数は前方一致だけ
  const match = <T,>(items: T[], name: (x: T) => string) => [
    ...items.filter((x) => starts(name(x))),
    ...items.filter((x) => !starts(name(x)) && name(x).toLowerCase().includes(word)),
  ];

  const statement = src.keywords === "statement";
  const keywords =
    quoted || src.keywords === "none"
      ? []
      : [
          ...(statement ? [...STATEMENT_KEYWORDS, ...STATEMENT_KEYWORDS_BY_KIND[kind]] : []),
          ...KEYWORDS,
          ...KEYWORDS_BY_KIND[kind],
        ];
  const functions = keywords.length
    ? [...(statement ? AGGREGATES : []), ...FUNCTIONS, ...FUNCTIONS_BY_KIND[kind]]
    : [];
  // キーワードを打ち終えているなら出さない（Enter がそのまま検索や改行になるように）
  const isName = src.columns.some((c) => same(c.name)) || src.tables.some(same);
  if (!force && !isName && keywords.some(same)) return [];

  const list: Candidate[] = [
    ...match(src.columns, (c) => c.name).map(
      (c): Candidate => ({ label: c.name, insert: quoteName(c.name, kind, quoted), kind: "column", detail: c.table }),
    ),
    ...keywords.filter(starts).map((k): Candidate => ({ label: k, insert: k, kind: "keyword" })),
    ...functions
      .filter(starts)
      .map((f): Candidate => ({ label: `${f}()`, insert: `${f}()`, caret: f.length + 1, kind: "keyword" })),
    ...match(src.tables, (t) => t).map(
      (t): Candidate => ({ label: t, insert: quoteName(t, kind, quoted), kind: "table" }),
    ),
  ];
  // 残った候補が入力済みの名前そのものだけなら、補うものがない
  if (list.every((c) => c.insert === token)) return [];
  return list.slice(0, MAX_CANDIDATES);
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
