import { useEffect, useState } from "react";
import { open, save } from "@tauri-apps/plugin-dialog";
import { api, errorText } from "../api";
import { ENV_LABEL, OP_LABEL, policyLevel } from "../policy";
import type { OperationKey } from "../policy";
import type { EnvironmentTier, TablePage } from "../types";
import ConfirmDialog from "./ConfirmDialog";
import RowEditor from "./RowEditor";
import type { CellValue } from "./RowEditor";

const PAGE_SIZE = 50;


type Props = {
  connectionId: string;
  environment: EnvironmentTier;
  database: string;
  table: string;
};

type Editor = { mode: "insert" } | { mode: "update"; row: CellValue[] } | null;

type Pending = {
  op: OperationKey;
  message: string;
  danger?: boolean;
  run: () => Promise<void>;
} | null;

// テーブルの中身を 50 行ずつ表示し、行の追加・編集・削除を行う。
// 書き込みは環境のポリシーで判定する：許可は即実行、警告は確認を出す、禁止は実行しない。
// 親は接続・DB・テーブルごとに key を付けるため、テーブルを変えるとページは先頭に戻る
export default function TableView({ connectionId, environment, database, table }: Props) {
  const [offset, setOffset] = useState(0);
  const [page, setPage] = useState<TablePage | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [reloadKey, setReloadKey] = useState(0);
  const [editor, setEditor] = useState<Editor>(null);
  const [pending, setPending] = useState<Pending>(null);
  const [notice, setNotice] = useState<{ ok: boolean; text: string } | null>(null);
  const [busyText, setBusyText] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    setError(null);
    api
      .fetchTablePage(connectionId, database, table, offset, PAGE_SIZE)
      .then((p) => {
        if (!cancelled) setPage(p);
      })
      .catch((e) => {
        if (!cancelled) setError(errorText(e));
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [connectionId, database, table, offset, reloadKey]);

  const total = page?.total ?? 0;
  const shownFrom = total === 0 ? 0 : offset + 1;
  const shownTo = page ? Math.min(offset + page.rows.length, total) : 0;
  const hasKey = !!page && page.primaryKey.length > 0;

  // ポリシーを確認する。禁止なら理由を出して false を返す
  function allowed(op: OperationKey): boolean {
    const level = policyLevel(environment, op);
    if (level === "block") {
      setNotice({ ok: false, text: `${ENV_LABEL[environment]}環境では「${OP_LABEL[op]}」は禁止されています` });
      return false;
    }
    return true;
  }

  // 書き込みを実行する。警告なら確認を挟む
  function guarded(op: OperationKey, message: string, run: () => Promise<void>, danger = false) {
    if (!allowed(op)) return;
    const level = policyLevel(environment, op);
    if (level === "warn") {
      setPending({ op, message, danger, run });
    } else {
      void run();
    }
  }

  async function write(successText: string, fn: () => Promise<unknown>) {
    try {
      await fn();
      setEditor(null);
      setNotice({ ok: true, text: successText });
      setReloadKey((k) => k + 1);
    } catch (e) {
      setNotice({ ok: false, text: errorText(e) });
    }
  }

  // 主キーの値で行を指す。主キーの列は ページの列名から探す
  function keyOf(row: CellValue[]): Record<string, string | null> {
    const key: Record<string, string | null> = {};
    for (const col of page?.primaryKey ?? []) {
      const idx = page?.columns.indexOf(col) ?? -1;
      const v = idx >= 0 ? row[idx] : null;
      key[col] = v === null ? null : String(v);
    }
    return key;
  }

  // 全件エクスポート（件数の上限なし）。読み取りなのでポリシーの対象外
  async function exportTable() {
    const path = await save({
      defaultPath: `${table}.ndjson`,
      filters: [{ name: "NDJSON", extensions: ["ndjson"] }],
    });
    if (!path) return;
    setBusyText("エクスポート中…");
    setNotice(null);
    try {
      const r = await api.exportTable(connectionId, database, table, path);
      setNotice({ ok: true, text: `エクスポート完了: ${r.rows} 行` });
    } catch (e) {
      setNotice({ ok: false, text: errorText(e) });
    } finally {
      setBusyText(null);
    }
  }

  // 全件インポート（既存の行は残し、NDJSON の行を追加する）。ポリシーの「インポート」で判定する
  function importTable() {
    guarded(
      "importTable",
      `${database}.${table} に NDJSON の行を追加します。既存の行は残ります。`,
      async () => {
        const picked = await open({
          multiple: false,
          filters: [{ name: "NDJSON", extensions: ["ndjson", "jsonl"] }],
        });
        if (typeof picked !== "string") return;
        setBusyText("インポート中…");
        setNotice(null);
        try {
          const r = await api.importTable(connectionId, database, table, picked);
          setNotice({ ok: true, text: `インポート完了: ${r.rows} 行` });
          setReloadKey((k) => k + 1);
        } catch (e) {
          setNotice({ ok: false, text: errorText(e) });
        } finally {
          setBusyText(null);
        }
      },
    );
  }

  function openInsert() {
    if (!allowed("insertRow")) return;
    setNotice(null);
    setEditor({ mode: "insert" });
  }

  function openUpdate(row: CellValue[]) {
    if (!allowed("updateRow")) return;
    setNotice(null);
    setEditor({ mode: "update", row });
  }

  function askDelete(row: CellValue[]) {
    const key = keyOf(row);
    const keyText = Object.entries(key)
      .map(([k, v]) => `${k} = ${v ?? "NULL"}`)
      .join(", ");
    guarded(
      "deleteRow",
      `${database}.${table} の行（${keyText}）を削除します。元に戻せません。`,
      () => write("行を削除しました", () => api.deleteRow(connectionId, database, table, key)),
      true,
    );
  }

  return (
    <div className="table-view">
      <div className="tv-toolbar">
        <span className="tv-title">
          {database}.{table}
        </span>
        <span className={`env-badge ${environment}`}>{ENV_LABEL[environment]}</span>
        <span className="tv-count">
          {page ? `全 ${total} 件（${shownFrom}〜${shownTo} 件目）` : ""}
          {loading && <span className="tv-loading"> 読み込み中…</span>}
          {busyText && <span className="tv-loading"> {busyText}</span>}
        </span>
        <span className="spacer" />
        <button className="primary" onClick={openInsert} disabled={!page}>
          ＋ 行を追加
        </button>
        <button onClick={() => void exportTable()} disabled={!page || busyText !== null}>
          ⬇ エクスポート
        </button>
        <button onClick={importTable} disabled={!page || busyText !== null}>
          ⬆ インポート
        </button>
        <button onClick={() => setReloadKey((k) => k + 1)} disabled={loading}>
          再読込
        </button>
        <button onClick={() => setOffset((o) => Math.max(0, o - PAGE_SIZE))} disabled={loading || offset === 0}>
          ◀ 前へ
        </button>
        <button
          onClick={() => setOffset((o) => o + PAGE_SIZE)}
          disabled={loading || !page || offset + PAGE_SIZE >= total}
        >
          次へ ▶
        </button>
      </div>

      {error && <div className="tv-error">{error}</div>}
      {notice && <div className={notice.ok ? "tv-ok" : "tv-error"}>{notice.text}</div>}
      {page && !hasKey && (
        <div className="tv-hint">このテーブルには主キーがないため、行の編集と削除はできません。</div>
      )}

      {page && (
        <div className="grid-wrap">
          <table className="grid">
            <thead>
              <tr>
                <th className="act-col" />
                {page.columns.map((c) => (
                  <th key={c}>
                    {page.primaryKey.includes(c) ? "🔑 " : ""}
                    {c}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {page.rows.length === 0 && (
                <tr>
                  <td className="grid-empty" colSpan={page.columns.length + 1}>
                    データがありません
                  </td>
                </tr>
              )}
              {page.rows.map((row, i) => (
                <tr key={i}>
                  <td className="act-col">
                    <button
                      className="row-btn"
                      title={hasKey ? "この行を編集" : "主キーがないため編集できません"}
                      disabled={!hasKey}
                      onClick={() => openUpdate(row)}
                    >
                      ✎
                    </button>
                    <button
                      className="row-btn danger"
                      title={hasKey ? "この行を削除" : "主キーがないため削除できません"}
                      disabled={!hasKey}
                      onClick={() => askDelete(row)}
                    >
                      🗑
                    </button>
                  </td>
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

      {editor && page && (
        <RowEditor
          mode={editor.mode}
          columns={page.columns}
          primaryKey={page.primaryKey}
          initial={editor.mode === "update" ? editor.row : null}
          onCancel={() => setEditor(null)}
          onSubmit={(values) => {
            if (editor.mode === "insert") {
              guarded("insertRow", `${database}.${table} に行を追加します。`, () =>
                write("行を追加しました", () => api.insertRow(connectionId, database, table, values)),
              );
            } else {
              const row = editor.row;
              guarded("updateRow", `${database}.${table} の行を更新します。`, () =>
                write("行を更新しました", () =>
                  api.updateRow(connectionId, database, table, keyOf(row), values),
                ),
              );
            }
          }}
        />
      )}

      {pending && (
        <ConfirmDialog
          title={OP_LABEL[pending.op]}
          message={pending.message}
          environment={environment}
          danger={pending.danger}
          onCancel={() => setPending(null)}
          onConfirm={() => {
            const run = pending.run;
            setPending(null);
            void run();
          }}
        />
      )}
    </div>
  );
}
