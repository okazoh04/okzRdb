// SQL の入力欄（input / textarea）の補完（候補のドロップダウン）。操作と見た目は okzMongo の useContentAssist に合わせる。
// 候補の生成は sqlAssist.ts、ここでは補完元（テーブル名・列名）の取得・キー操作・表示を受け持つ
import { useEffect, useRef, useState } from "react";
import type { ChangeEvent, KeyboardEvent, ReactNode } from "react";
import getCaretCoordinates from "textarea-caret";
import { api } from "../api";
import type { DbKind } from "../types";
import { applyCandidate, assistToken, buildCandidates, sqlContext } from "./sqlAssist";
import type { AssistSource, Candidate, SqlContext } from "./sqlAssist";

const DROPDOWN_MAX_HEIGHT = 200;

// テーブル名・列名は、キーを打つたびに取りに行かないよう短時間キャッシュする（okzMongo と同じ 30 秒）
const CACHE_TTL_MS = 30_000;
const cache = new Map<string, { at: number; names: Promise<string[]> }>();

function cached(key: string[], load: () => Promise<string[]>): Promise<string[]> {
  const k = JSON.stringify(key);
  const hit = cache.get(k);
  if (hit && Date.now() - hit.at < CACHE_TTL_MS) return hit.names;
  // 失敗は残さず、候補なしとして扱う（補完のエラーは画面に出さない）
  const names = load().catch(() => {
    cache.delete(k);
    return [];
  });
  cache.set(k, { at: Date.now(), names });
  return names;
}

const databasesOf = (conn: string) => cached([conn], () => api.listDatabases(conn));
const tablesOf = (conn: string, db: string) => cached([conn, db], () => api.listTables(conn, db));
const columnsOf = (conn: string, db: string, table: string) =>
  cached([conn, db, table], () => api.listColumns(conn, db, table));

const same = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();

/** クエリパッドの補完元：カーソルのある文で使われているテーブルの列と、テーブル名 */
async function statementSource(ctx: SqlContext, conn: string, database: string): Promise<AssistSource> {
  const { qualifier } = ctx;
  const tables = database ? await tablesOf(conn, database) : [];
  // 大文字・小文字の違いは吸収する（PostgreSQL は引用符のない名前を小文字として扱う）
  const columnsFor = async (db: string | null, name: string) => {
    const inDb = db === null || same(db, database) ? tables : await tablesOf(conn, db);
    const table = inDb.find((t) => t === name) ?? inDb.find((t) => same(t, name));
    if (!table) return [];
    return (await columnsOf(conn, db ?? database, table)).map((c) => ({ name: c, table }));
  };

  if (qualifier !== null) {
    if (!ctx.tableSlot) {
      const ref = ctx.refs.find((r) => same(r.alias ?? r.table, qualifier)) ?? ctx.refs.find((r) => same(r.table, qualifier));
      const columns = await columnsFor(ref?.database ?? null, ref?.table ?? qualifier);
      if (columns.length > 0) return { columns, tables: [], keywords: "none" };
    }
    // 「DB名.」の後ろはテーブル名
    const db = (await databasesOf(conn)).find((d) => same(d, qualifier));
    return { columns: [], tables: db ? await tablesOf(conn, db) : [], keywords: "none" };
  }
  if (ctx.tableSlot) return { columns: [], tables, keywords: "none" };

  const seen = new Set<string>();
  const columns = (await Promise.all(ctx.refs.map((r) => columnsFor(r.database, r.table))))
    .flat()
    .filter((c) => !seen.has(`${c.table}.${c.name}`) && seen.add(`${c.table}.${c.name}`));
  return { columns, tables, keywords: "statement" };
}

type Options = {
  kind: DbKind;
  setValue: (v: string) => void;
  /** 列名の配列なら WHERE の条件の補完。接続と DB なら SQL の文の補完（名前は必要になったときに取る） */
  source: { columns: string[] } | { connectionId: string; database: string };
};

export function useSqlAssist<E extends HTMLInputElement | HTMLTextAreaElement>({ kind, setValue, source }: Options) {
  const ref = useRef<E>(null);
  const activeRef = useRef<HTMLDivElement>(null);
  // 取得中に入力が進んだら、古い結果を捨てるための連番
  const seq = useRef(0);
  const [candidates, setCandidates] = useState<Candidate[]>([]);
  const [idx, setIdx] = useState(0);
  const [pos, setPos] = useState({ top: 0, left: 0 });

  // 選択中の候補が見えるようにスクロールする
  useEffect(() => {
    activeRef.current?.scrollIntoView({ block: "nearest" });
  }, [idx, candidates]);

  function close() {
    seq.current++;
    setCandidates([]);
  }

  async function update(el: E, force: boolean) {
    const my = ++seq.current;
    const text = el.value;
    const caret = el.selectionStart ?? text.length;
    const ctx = sqlContext(text, caret, kind);
    const dot = ctx !== null && ctx.qualifier !== null;
    if (!ctx || (!force && !dot && ctx.token === "")) return close();
    const src: AssistSource =
      "columns" in source
        ? { columns: source.columns.map((name) => ({ name })), tables: [], keywords: dot ? "none" : "condition" }
        : await statementSource(ctx, source.connectionId, source.database);
    if (my !== seq.current) return;
    const list = buildCandidates(ctx.token, src, kind, force || dot);
    setCandidates(list);
    setIdx(0);
    if (list.length === 0) return;
    const rect = el.getBoundingClientRect();
    const at = getCaretCoordinates(el, caret - ctx.token.length);
    const lineTop = rect.top + at.top - el.scrollTop;
    const below = el instanceof HTMLTextAreaElement ? lineTop + (at.height || 18) : rect.bottom + 2;
    const left = Math.max(rect.left, rect.left + at.left - el.scrollLeft);
    // 下にはみ出すなら行の上に出す
    const fits = below + DROPDOWN_MAX_HEIGHT <= window.innerHeight;
    setPos({ top: fits ? below : Math.max(0, lineTop - DROPDOWN_MAX_HEIGHT), left });
  }

  function isTyped(el: E, cand: Candidate): boolean {
    return cand.insert === assistToken(el.value, el.selectionStart ?? el.value.length, kind);
  }

  function apply(cand: Candidate) {
    const el = ref.current;
    if (!el) return;
    const caret = el.selectionStart ?? el.value.length;
    const r = applyCandidate(el.value, caret, assistToken(el.value, caret, kind) ?? "", cand);
    setValue(r.text);
    close();
    setTimeout(() => {
      el.focus();
      el.setSelectionRange(r.caret, r.caret);
    }, 0);
  }

  /** onChange から呼ぶ。値の反映と候補の更新をまとめて行う */
  function onInput(e: ChangeEvent<E>) {
    setValue(e.target.value);
    void update(e.currentTarget, false);
  }

  /** onKeyDown の先頭で呼ぶ。補完が処理したキーなら true（呼び出し側は何もしない） */
  function onKeyDown(e: KeyboardEvent<E>): boolean {
    // 日本語入力の変換中のキー（確定の Enter など）には触れない
    if (e.nativeEvent.isComposing) return true;
    if (e.key === " " && e.ctrlKey) {
      e.preventDefault();
      void update(e.currentTarget, true);
      return true;
    }
    if (candidates.length === 0) return false;
    switch (e.key) {
      case "ArrowDown":
        setIdx((i) => Math.min(i + 1, candidates.length - 1));
        break;
      case "ArrowUp":
        setIdx((i) => Math.max(i - 1, 0));
        break;
      case "Tab":
      case "Enter":
        // Ctrl+Enter は候補を使わずに実行する
        // 打ち終えた名前の Enter も、補うものがないのでそのまま通す
        if (e.ctrlKey || e.metaKey || (e.key === "Enter" && isTyped(e.currentTarget, candidates[idx]))) {
          close();
          return false;
        }
        apply(candidates[idx]);
        break;
      case "Escape":
        e.stopPropagation();
        close();
        break;
      case "ArrowLeft":
      case "ArrowRight":
      case "Home":
      case "End":
        // カーソルが動くと置き換える語が変わるので閉じる
        close();
        return false;
      default:
        return false;
    }
    e.preventDefault();
    return true;
  }

  const dropdown: ReactNode = candidates.length > 0 && (
    <div className="assist-list" dir="ltr" style={{ top: pos.top, left: pos.left, maxHeight: DROPDOWN_MAX_HEIGHT }}>
      {candidates.map((c, i) => (
        <div
          key={`${c.kind}:${c.detail ?? ""}:${c.label}`}
          ref={i === idx ? activeRef : undefined}
          className={`assist-item${i === idx ? " active" : ""}${c.kind === "keyword" ? "" : ` ${c.kind}`}`}
          onMouseDown={(e) => {
            e.preventDefault();
            apply(c);
          }}
        >
          <span>{c.label}</span>
          {c.detail && <span className="assist-detail">{c.detail}</span>}
        </div>
      ))}
    </div>
  );

  return { ref, onInput, onKeyDown, close, dropdown };
}
