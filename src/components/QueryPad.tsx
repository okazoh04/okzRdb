import { useState } from "react";
import { api, errorText } from "../api";
import { envLabel, opLabel, policyLevel } from "../policy";
import { useI18n } from "../i18n";
import type { OperationKey } from "../policy";
import { sqlOperation } from "../lib/sqlOperation";
import type { EnvironmentTier, QueryResult } from "../types";
import ConfirmDialog from "./ConfirmDialog";
import type { QueryLogEntry } from "./QueryLogPanel";

type Props = {
  connectionId: string;
  database: string;
  environment: EnvironmentTier;
  initialQuery: string;
  /** 実行したクエリを履歴に残す（成功・失敗のどちらも） */
  onLog: (entry: QueryLogEntry) => void;
};

const LOG_QUERY_CHARS = 2000;

type Shown =
  | { kind: "rows"; result: QueryResult }
  | { kind: "message"; ok: boolean; text: string }
  | null;

// SQL の入力欄と結果（okzMongo のクエリパッドと同じ並び：入力・実行・結果）
export default function QueryPad({ connectionId, database, environment, initialQuery, onLog }: Props) {
  const { t, tpl } = useI18n();
  const [query, setQuery] = useState(initialQuery);
  const [shown, setShown] = useState<Shown>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [pending, setPending] = useState<{ op: OperationKey; run: () => void } | null>(null);

  async function execute() {
    const sql = query.trim();
    if (!sql) return;

    setLoading(true);
    setError(null);
    setShown(null);
    const started = Date.now();
    try {
      const result = await api.executeQuery(connectionId, database, sql);
      const ms = result.elapsedMs;
      if (result.columns.length > 0) {
        setShown({ kind: "rows", result });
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
    } finally {
      setLoading(false);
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
  function run() {
    const sql = query.trim();
    if (!sql) return;
    const op = sqlOperation(sql);
    if (op === null) {
      void execute();
      return;
    }
    const level = policyLevel(environment, op);
    if (level === "block") {
      setError(tpl(t.policy.blocked, { env: envLabel(environment), op: opLabel(op) }));
      return;
    }
    if (level === "warn") {
      setPending({ op, run: () => void execute() });
      return;
    }
    void execute();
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
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
              e.preventDefault();
              run();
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
        <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
          <button className="primary" onClick={run} disabled={loading}>
            {loading ? "…" : t.common.run}
          </button>
          <button
            onClick={() => {
              setQuery("");
              setShown(null);
              setError(null);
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
            </div>
            {shown.result.rows.length === 0 ? (
              <div style={{ padding: 24, textAlign: "center", color: "var(--text-muted)" }}>{t.query.noRows}</div>
            ) : (
              <div className="grid-wrap">
                <table className="grid">
                  <thead>
                    <tr>
                      {shown.result.columns.map((c, i) => (
                        <th key={i}>{c}</th>
                      ))}
                    </tr>
                  </thead>
                  <tbody>
                    {shown.result.rows.map((row, i) => (
                      <tr key={i}>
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

      {pending && (
        <ConfirmDialog
          title={opLabel(pending.op)}
          message={tpl(t.query.confirm, { db: database, op: opLabel(pending.op) })}
          environment={environment}
          danger={pending.op === "queryDdl"}
          onCancel={() => setPending(null)}
          onConfirm={() => {
            const r = pending.run;
            setPending(null);
            r();
          }}
        />
      )}
    </div>
  );
}

