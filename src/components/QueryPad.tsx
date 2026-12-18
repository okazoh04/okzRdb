import { useState } from "react";
import { api, errorText } from "../api";
import { opLabel, policyLevel } from "../policy";
import { useI18n } from "../i18n";
import { useGuard } from "../PolicyGuard";
import { sqlOperation } from "../lib/sqlOperation";
import { useSqlAssist } from "../lib/useSqlAssist";
import type { DbKind, EnvironmentTier, QueryResult } from "../types";
import { keyColumns } from "../types";
import { collectChanges, initFields, keyRef } from "../lib/rowDraft";
import type { CellValue, Field } from "../lib/rowDraft";
import { usePendingAction } from "../lib/usePendingAction";
import RowCellEditor, { focusRowEditor, RowEditActions } from "./RowCellEditor";
import type { QueryLogEntry } from "./QueryLogPanel";

type Props = {
  connectionId: string;
  database: string;
  environment: EnvironmentTier;
  /** SQL の構文（文の分け方）の判定に使う */
  kind: DbKind;
  initialQuery: string;
  /** 実行したクエリを履歴に残す（成功・失敗のどちらも） */
  onLog: (entry: QueryLogEntry) => void;
};

const LOG_QUERY_CHARS = 2000;

type Shown =
  // sql は実行した文（編集した後に読み直すため。入力欄はその後に書き換えられていることがある）
  | { kind: "rows"; result: QueryResult; sql: string }
  | { kind: "message"; ok: boolean; text: string }
  | null;

// SQL の入力欄と結果（okzMongo のクエリパッドと同じ並び：入力・実行・結果）
export default function QueryPad({ connectionId, database, environment, kind, initialQuery, onLog }: Props) {
  const { t, tpl } = useI18n();
  const [query, setQuery] = useState(initialQuery);
  const [shown, setShown] = useState<Shown>(null);
  const [error, setError] = useState<string | null>(null);
  const action = usePendingAction();
  const loading = action.pending;
  // 結果の表で編集中の行と、保存したときの知らせ
  const [editing, setEditing] = useState<{ rowIndex: number; row: CellValue[]; fields: Field[] } | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const guard = useGuard();
  const assist = useSqlAssist<HTMLTextAreaElement>({ source: { connectionId, database }, kind, setValue: setQuery });

  async function execute() {
    const sql = query.trim();
    if (!sql) return;

    setError(null);
    setShown(null);
    setEditing(null);
    setNotice(null);
    const started = Date.now();
    try {
      const result = await api.executeQuery(connectionId, database, sql);
      const ms = result.elapsedMs;
      if (result.columns.length > 0) {
        setShown({ kind: "rows", result, sql });
        onLog(logEntry(sql, ms, true, tpl(t.query.rowCount, { n: result.rows.length })));
      } else {
        const n = result.affectedRows ?? 0;
        const text = tpl(t.query.affected, { n });
        setShown({ kind: "message", ok: true, text });
        onLog(logEntry(sql, ms, true, text));
      }
    } catch (e) {
      const msg = errorText(e);
      setError(msg);
      onLog(logEntry(sql, Date.now() - started, false, msg));
    }
  }

  function logEntry(sql: string, ms: number, ok: boolean, detail: string): QueryLogEntry {
    return {
      ts: Date.now(),
      connectionId,
      database,
      // 履歴には先頭だけを残す（大きな INSERT を貼り付けても、履歴がメモリを食わないように）
      query: sql.length > LOG_QUERY_CHARS ? `${sql.slice(0, LOG_QUERY_CHARS)}${tpl(t.query.logTruncated, { n: sql.length })}` : sql,
      durationMs: ms,
      ok,
      detail,
    };
  }

  // ポリシーで判定してから実行する。禁止は実行しない、警告は確認を出す
  async function run() {
    const sql = query.trim();
    if (!sql || editing) return;
    const op = sqlOperation(sql, kind);
    if (op !== null) {
      const detail = tpl(t.query.confirm, { db: database ?? "", op: opLabel(op) });
      if (!(await guard({ env: environment, op, detail }))) return;
    }
    await execute();
  }

  const edit = shown?.kind === "rows" ? shown.result.edit : null;
  const keyCols = edit ? keyColumns(edit.rowKey) : [];

  function startEdit(rowIndex: number, row: CellValue[]) {
    if (!edit) return;
    // 禁止なら知らせて止める（警告の確認は保存のときに出す）
    if (policyLevel(environment, "updateRow") === "block") {
      void guard({ env: environment, op: "updateRow" });
      return;
    }
    setError(null);
    setNotice(null);
    setEditing({ rowIndex, row, fields: initFields(edit.columns, row) });
  }

  function setField(i: number, patch: Partial<Field>) {
    setEditing((e) => e && { ...e, fields: e.fields.map((f, j) => (j === i ? { ...f, ...patch, touched: true } : f)) });
  }

  // 編集中の行を保存し、同じ SELECT で読み直す（履歴には残さない）。失敗したら入力を残す
  async function saveEditing() {
    if (!editing || !edit || shown?.kind !== "rows") return;
    const values = collectChanges("update", edit.columns, keyCols, edit.binaryColumns, editing.fields, editing.row);
    if (Object.keys(values).length === 0) {
      setEditing(null);
      return;
    }
    const { database: db, table } = edit;
    const detail = tpl(t.table.updateConfirm, { db, table });
    if (!(await guard({ env: environment, op: "updateRow", detail }))) return;
    setError(null);
    try {
      await api.updateRow(connectionId, db, table, keyRef(edit.columns, keyCols, editing.row), values);
      setEditing(null);
      setNotice(t.table.updateDone);
      const result = await api.executeQuery(connectionId, database, shown.sql);
      setShown({ kind: "rows", result, sql: shown.sql });
    } catch (e) {
      setError(errorText(e));
    }
  }

  return (
    <div style={{ display: "flex", flexDirection: "column", flex: 1, minHeight: 0 }}>
      {/* 入力エリア */}
      <div
        style={{
          padding: "8px 12px",
          borderBottom: "1px solid var(--border)",
          background: "var(--bg2)",
          flexShrink: 0,
          display: "flex",
          flexDirection: "column",
          gap: 6,
        }}
      >
        <div style={{ fontSize: 11, color: "var(--yellow)" }}>{database}</div>
        <textarea
          ref={assist.ref}
          value={query}
          spellCheck={false}
          onChange={assist.onInput}
          onBlur={assist.close}
          onKeyDown={(e) => {
            if (assist.onKeyDown(e)) return;
            if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
              e.preventDefault();
              void action.run(run);
            }
          }}
          placeholder={t.query.placeholder}
          rows={5}
          style={{
            width: "100%",
            fontFamily: "'JetBrains Mono', 'Fira Code', monospace",
            fontSize: 13,
            resize: "vertical",
            background: "var(--bg)",
            color: "var(--text)",
            border: "1px solid var(--border)",
            borderRadius: 4,
            padding: "6px 8px",
            boxSizing: "border-box",
          }}
        />
        {assist.dropdown}
        <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
          <button className="primary" onClick={() => void action.run(run)} disabled={loading || editing !== null}>
            {loading ? "…" : t.common.run}
          </button>
          <button
            disabled={loading || editing !== null}
            onClick={() => {
              setQuery("");
              setShown(null);
              setError(null);
              setEditing(null);
              setNotice(null);
            }}
          >
            {t.common.clear}
          </button>
          <span style={{ fontSize: 10, color: "var(--text-muted)" }}>{t.query.ctrlEnter}</span>
        </div>
      </div>

      {/* エラー */}
      {error && (
        <div
          style={{
            background: "var(--red)",
            color: "var(--bg3)",
            padding: "5px 12px",
            fontSize: 12,
            flexShrink: 0,
            wordBreak: "break-all",
          }}
        >
          {error}
        </div>
      )}

      {/* 結果 */}
      <div style={{ flex: 1, overflow: "auto", minHeight: 0 }}>
        {shown?.kind === "message" && (
          <div
            style={{
              padding: "8px 12px",
              fontSize: 12,
              background: shown.ok ? "var(--green)" : "var(--red)",
              color: "var(--bg3)",
            }}
          >
            {shown.text}
          </div>
        )}

        {shown?.kind === "rows" && (
          <>
            <div
              style={{
                padding: "5px 12px",
                borderBottom: "1px solid var(--border)",
                background: "var(--bg2)",
                fontSize: 12,
                color: "var(--text-sub)",
              }}
            >
              {tpl(t.query.rowCount, { n: shown.result.rows.length })}
              {shown.result.truncated && (
                <span style={{ marginLeft: 8, color: "var(--yellow)" }}>
                  {tpl(t.query.truncated, { max: 5000 })}
                </span>
              )}
              {!edit && (
                <span style={{ marginLeft: 8, fontSize: 11, color: "var(--text-muted)" }}>{t.query.readOnlyHint}</span>
              )}
              {notice && <span style={{ marginLeft: 8, color: "var(--green)" }}>{notice}</span>}
            </div>
            {shown.result.rows.length === 0 ? (
              <div style={{ padding: 24, textAlign: "center", color: "var(--text-muted)" }}>{t.query.noRows}</div>
            ) : (
              <div className="grid-wrap">
                <table className="grid">
                  <thead>
                    <tr>
                      {edit && <th className="act-col" />}
                      {shown.result.columns.map((c, i) => (
                        <th key={i}>
                          {edit && keyCols.includes(edit.columns[i]) ? "🔑 " : ""}
                          {c}
                        </th>
                      ))}
                    </tr>
                  </thead>
                  <tbody>
                    {shown.result.rows.map((row, i) => edit && editing?.rowIndex === i ? (
                      <tr key={i} ref={focusRowEditor} className="editing">
                        <td className="act-col">
                          <RowEditActions pending={loading} onSave={() => void action.run(saveEditing)} onCancel={() => setEditing(null)} />
                        </td>
                        {edit.columns.map((c, j) => (
                          <td key={c}>
                            <RowCellEditor
                              field={editing.fields[j]}
                              mode="update"
                              original={editing.row[j]}
                              isKey={keyCols.includes(c)}
                              isBinary={edit.binaryColumns.includes(c)}
                              pending={loading}
                              onChange={(patch) => setField(j, patch)}
                              onSave={() => void action.run(saveEditing)}
                              onCancel={() => setEditing(null)}
                            />
                          </td>
                        ))}
                      </tr>
                    ) : (
                      <tr key={i}>
                        {edit && (
                          <td className="act-col">
                            <button
                              className="row-btn"
                              title={t.table.editRowTitle}
                              disabled={editing !== null || loading}
                              onClick={() => startEdit(i, row)}
                            >
                              ✎
                            </button>
                          </td>
                        )}
                        {row.map((v, j) =>
                          v === null ? (
                            <td key={j} className="null">
                              NULL
                            </td>
                          ) : (
                            <td key={j} title={String(v)}>
                              {String(v)}
                            </td>
                          ),
                        )}
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </>
        )}
      </div>

    </div>
  );
}

