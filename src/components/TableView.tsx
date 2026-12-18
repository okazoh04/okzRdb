import { useEffect, useState } from "react";
import { open, save } from "@tauri-apps/plugin-dialog";
import { api, errorText } from "../api";
import { envLabel, opLabel, policyLevel } from "../policy";
import { useGuard } from "../PolicyGuard";
import { useI18n } from "../i18n";
import type { OperationKey } from "../policy";
import type { DbKind, EnvironmentTier, RowRef, TablePage } from "../types";
import { keyColumns } from "../types";
import { collectChanges, initFields, keyRef } from "../lib/rowDraft";
import type { CellValue, Field } from "../lib/rowDraft";
import { useSqlAssist } from "../lib/useSqlAssist";
import ConfirmDialog from "./ConfirmDialog";
import { usePendingAction } from "../lib/usePendingAction";
import RowCellEditor, { focusRowEditor, RowEditActions } from "./RowCellEditor";
import { loadImportCommitRows, parseCommitRows } from "../lib/settings";

const PAGE_SIZE = 50;

type Props = {
  connectionId: string;
  environment: EnvironmentTier;
  database: string;
  table: string;
  /** WHERE の補完（引用符・関数）を DB に合わせるのに使う */
  kind: DbKind;
};

// 表の中で編集中の行：追加（先頭の入力行）か、既存の行（その行を入力欄にする）
type Editing =
  | { kind: "insert"; fields: Field[] }
  | { kind: "update"; rowIndex: number; row: CellValue[]; fields: Field[] }
  | null;

// テーブルの中身を 50 行ずつ表示し、表の中で行の追加・編集・削除を行う。
// 書き込みは環境のポリシーで判定する：許可は即実行、警告は確認を出す、禁止は実行しない。
// 親は接続・DB・テーブルごとに key を付けるため、テーブルを変えるとページは先頭に戻る
export default function TableView({ connectionId, environment, database, table, kind }: Props) {
  const { t, tpl } = useI18n();
  const [offset, setOffset] = useState(0);
  // WHERE の条件：入力中の文字列と、検索で確定して表に効いているもの
  const [filterInput, setFilterInput] = useState("");
  const [filter, setFilter] = useState("");
  const [page, setPage] = useState<TablePage | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [reloadKey, setReloadKey] = useState(0);
  const [editing, setEditing] = useState<Editing>(null);
  const assist = useSqlAssist<HTMLInputElement>({
    source: { columns: page?.columns ?? [] },
    kind,
    setValue: setFilterInput,
  });
  const action = usePendingAction();
  const guard = useGuard();
  const [notice, setNotice] = useState<{ ok: boolean; text: string } | null>(null);
  const [busyText, setBusyText] = useState<string | null>(null);
  // インポートの確認（ファイルを選んだ後）。コミットの間隔はこの回だけ変えられる
  const [importAsk, setImportAsk] = useState<{ path: string; commitRows: string } | null>(null);

  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    setError(null);
    api
      .fetchTablePage(connectionId, database, table, filter, offset, PAGE_SIZE)
      .then((p) => {
        if (cancelled) return;
        if (offset > 0 && offset >= p.total) {
          setPage(null);
          setOffset(Math.floor(Math.max(0, p.total - 1) / PAGE_SIZE) * PAGE_SIZE);
          return;
        }
        setPage(p);
      })
      .catch((e) => {
        if (!cancelled) {
          setPage(null);
          setError(errorText(e));
        }
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [connectionId, database, table, filter, offset, reloadKey]);

  const total = page?.total ?? 0;
  const shownFrom = total === 0 ? 0 : offset + 1;
  const shownTo = page ? Math.min(offset + page.rows.length, total) : 0;
  const keyCols = page ? keyColumns(page.rowKey) : [];

  // 条件を確定して先頭のページから読む（同じ条件でも読み直す）。編集中は、行がずれるので受け付けない
  function applyFilter(text: string) {
    if (navigationLocked) return;
    assist.close();
    setFilter(text.trim());
    setOffset(0);
    setReloadKey((k) => k + 1);
  }

  // 編集を始める前に、禁止なら知らせて止める（警告の確認は保存のときに出す）
  function blocked(op: OperationKey): boolean {
    if (policyLevel(environment, op) !== "block") return false;
    void guard({ env: environment, op });
    return true;
  }

  // 書き込みを実行する。ポリシーで判定し（警告なら確認、禁止なら知らせる）、通れば実行する
  async function guarded(op: OperationKey, detail: string, run: () => Promise<void>) {
    await action.run(async () => {
      if (await guard({ env: environment, op, detail })) await run();
    });
  }

  // 成功したら編集を閉じて表を読み直す。失敗したら入力を残す（入れた内容を失わないように）
  async function write(successText: string, fn: () => Promise<unknown>) {
    try {
      await fn();
      setEditing(null);
      setNotice({ ok: true, text: successText });
      setReloadKey((k) => k + 1);
    } catch (e) {
      setNotice({ ok: false, text: errorText(e) });
    }
  }

  // 行を指す。キー（主キーか UNIQUE キー）があればその値、なければ行のハッシュ
  function rowRefOf(rowIndex: number, row: CellValue[]): RowRef {
    if (page?.rowKey.kind === "rowHash") {
      return { kind: "hash", hash: page.rowHashes?.[rowIndex] ?? "" };
    }
    return keyRef(page?.columns ?? [], keyCols, row);
  }

  function startInsert() {
    if (!page || blocked("insertRow")) return;
    setNotice(null);
    setEditing({ kind: "insert", fields: initFields(page.columns, null) });
  }

  function startUpdate(rowIndex: number, row: CellValue[]) {
    if (!page || blocked("updateRow")) return;
    setNotice(null);
    setEditing({ kind: "update", rowIndex, row, fields: initFields(page.columns, row) });
  }

  function setField(i: number, patch: Partial<Field>) {
    setEditing((e) =>
      e ? { ...e, fields: e.fields.map((f, j) => (j === i ? { ...f, ...patch, touched: true } : f)) } : e,
    );
  }

  // 編集中の行を保存する（ポリシーで判定してから）
  function saveEditing() {
    if (!editing || !page) return;
    const cols = page.columns;
    if (editing.kind === "insert") {
      const values = collectChanges("insert", cols, keyCols, page.binaryColumns, editing.fields, null);
      void guarded("insertRow", tpl(t.table.insertConfirm, { db: database, table }), () =>
        write(t.table.insertDone, () => api.insertRow(connectionId, database, table, values)),
      );
      return;
    }
    const values = collectChanges("update", cols, keyCols, page.binaryColumns, editing.fields, editing.row);
    if (Object.keys(values).length === 0) {
      setEditing(null);
      return;
    }
    const ref = rowRefOf(editing.rowIndex, editing.row);
    void guarded("updateRow", tpl(t.table.updateConfirm, { db: database, table }), () =>
      write(t.table.updateDone, () => api.updateRow(connectionId, database, table, ref, values)),
    );
  }

  function askDelete(rowIndex: number, row: CellValue[]) {
    const ref = rowRefOf(rowIndex, row);
    const keyText =
      ref.kind === "hash"
        ? t.table.rowByValues
        : Object.entries(ref.values)
            .map(([k, v]) => `${k} = ${v ?? "NULL"}`)
            .join(", ");
    void guarded("deleteRow", tpl(t.table.deleteConfirm, { db: database, table, key: keyText }), () =>
      write(t.table.deleteDone, () => api.deleteRow(connectionId, database, table, ref)),
    );
  }

  // 全件エクスポート（件数の上限なし）。読み取りなのでポリシーの対象外
  async function exportTable() {
    const path = await save({
      defaultPath: `${table}.ndjson`,
      filters: [{ name: "NDJSON", extensions: ["ndjson"] }],
    });
    if (!path) return;
    setBusyText(t.table.exporting);
    setNotice(null);
    try {
      const r = await api.exportTable(connectionId, database, table, path);
      setNotice({ ok: true, text: tpl(t.table.exportDone, { rows: r.rows }) });
    } catch (e) {
      setNotice({ ok: false, text: errorText(e) });
    } finally {
      setBusyText(null);
    }
  }

  // 全件インポート（既存の行は残し、NDJSON の行を追加する）。ポリシーの「インポート」で判定する。
  // ファイルを選んだ後に必ず確認を出し（警告の確認も兼ねる）、コミットの間隔をこの回だけ変えられるようにする
  async function importTable() {
    if (!(await guard({ env: environment, op: "importTable", detail: tpl(t.table.importConfirm, { db: database, table }) })))
      return;
    const picked = await open({
      multiple: false,
      filters: [{ name: "NDJSON", extensions: ["ndjson", "jsonl"] }],
    });
    if (typeof picked !== "string") return;
    setImportAsk({ path: picked, commitRows: String(loadImportCommitRows()) });
  }

  async function runImport(path: string, commitEvery: number) {
    setImportAsk(null);
    setBusyText(t.table.importing);
    setNotice(null);
    try {
      const r = await api.importTable(connectionId, database, table, path, commitEvery);
      setNotice({ ok: true, text: tpl(t.table.importDone, { rows: r.rows }) });
    } catch (e) {
      setNotice({ ok: false, text: errorText(e) });
    } finally {
      setBusyText(null);
      // 途中でコミットした分は入っているので、失敗しても読み直す
      setReloadKey((k) => k + 1);
    }
  }

  const viewBusy = loading || action.pending || busyText !== null;
  const navigationLocked = viewBusy || editing !== null;

  function cellEditor(i: number, col: string) {
    if (!editing || !page) return null;
    return (
      <RowCellEditor
        field={editing.fields[i]}
        mode={editing.kind}
        original={editing.kind === "update" ? editing.row[i] : null}
        isKey={keyCols.includes(col)}
        isBinary={page.binaryColumns.includes(col)}
        pending={action.pending}
        onChange={(patch) => setField(i, patch)}
        onSave={saveEditing}
        onCancel={() => setEditing(null)}
      />
    );
  }

  const editActions = <RowEditActions pending={action.pending} onSave={saveEditing} onCancel={() => setEditing(null)} />;

  return (
    <div className="table-view">
      <div className="tv-toolbar">
        <span className="tv-title">
          {database}.{table}
        </span>
        <span className={`env-badge ${environment}`}>{envLabel(environment)}</span>
        <span className="tv-count">
          {page ? tpl(t.table.rowsRange, { total, from: shownFrom, to: shownTo }) : ""}
          {loading && <span className="tv-loading"> {t.common.loading}</span>}
          {busyText && <span className="tv-loading"> {busyText}</span>}
        </span>
        <span className="spacer" />
        <button className="primary" onClick={startInsert} disabled={!page || navigationLocked}>
          {t.table.addRow}
        </button>
        <button onClick={() => void exportTable()} disabled={!page || navigationLocked}>
          {t.table.export}
        </button>
        <button onClick={() => void importTable()} disabled={!page || navigationLocked}>
          {t.table.import}
        </button>
        <button onClick={() => setReloadKey((k) => k + 1)} disabled={navigationLocked}>
          {t.common.reload}
        </button>
        <button onClick={() => setOffset((o) => Math.max(0, o - PAGE_SIZE))} disabled={navigationLocked || offset === 0}>
          {t.table.prev}
        </button>
        <button
          onClick={() => setOffset((o) => o + PAGE_SIZE)}
          disabled={navigationLocked || !page || offset + PAGE_SIZE >= total}
        >
          {t.table.next}
        </button>
      </div>

      <div className="tv-filter">
        <span className="tv-filter-label">WHERE</span>
        <input
          disabled={navigationLocked}
          ref={assist.ref}
          dir="ltr"
          value={filterInput}
          spellCheck={false}
          autoComplete="off"
          placeholder="id = 1 AND name LIKE '%abc%'"
          className={error && filter ? "invalid" : undefined}
          onChange={assist.onInput}
          onBlur={assist.close}
          onKeyDown={(e) => {
            if (assist.onKeyDown(e)) return;
            if (e.key === "Enter") applyFilter(filterInput);
          }}
        />
        {assist.dropdown}
        <button className="primary" onClick={() => applyFilter(filterInput)} disabled={navigationLocked}>
          {t.common.search}
        </button>
        <button
          onClick={() => {
            setFilterInput("");
            applyFilter("");
          }}
          disabled={navigationLocked || (filterInput === "" && filter === "")}
        >
          {t.common.clear}
        </button>
      </div>

      {error && <div className="tv-error">{error}</div>}
      {notice && <div className={notice.ok ? "tv-ok" : "tv-error"}>{notice.text}</div>}
      {page?.rowKey.kind === "unique" && (
        <div className="tv-hint">{tpl(t.table.uniqueKeyHint, { name: page.rowKey.name })}</div>
      )}
      {page?.rowKey.kind === "rowHash" && <div className="tv-hint">{t.table.rowHashHint}</div>}

      {page && (
        <div className="grid-wrap">
          <table className="grid">
            <thead>
              <tr>
                <th className="act-col" />
                {page.columns.map((c) => (
                  <th key={c}>
                    {keyCols.includes(c) ? "🔑 " : ""}
                    {c}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {editing?.kind === "insert" && (
                <tr ref={focusRowEditor} className="editing">
                  <td className="act-col">{editActions}</td>
                  {page.columns.map((c, i) => (
                    <td key={c}>{cellEditor(i, c)}</td>
                  ))}
                </tr>
              )}
              {page.rows.length === 0 && editing?.kind !== "insert" && (
                <tr>
                  <td className="grid-empty" colSpan={page.columns.length + 1}>
                    {filter ? t.query.noRows : t.table.noRows}
                  </td>
                </tr>
              )}
              {page.rows.map((row, i) => {
                if (editing?.kind === "update" && editing.rowIndex === i) {
                  return (
                    <tr key={i} ref={focusRowEditor} className="editing">
                      <td className="act-col">{editActions}</td>
                      {page.columns.map((c, j) => (
                        <td key={c}>{cellEditor(j, c)}</td>
                      ))}
                    </tr>
                  );
                }
                return (
                  <tr key={i}>
                    <td className="act-col">
                      <button
                        className="row-btn"
                        title={t.table.editRowTitle}
                        disabled={navigationLocked}
                        onClick={() => startUpdate(i, row)}
                      >
                        ✎
                      </button>
                      <button
                        className="row-btn danger"
                        title={t.table.deleteRowTitle}
                        disabled={navigationLocked}
                        onClick={() => askDelete(i, row)}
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
                );
              })}
            </tbody>
          </table>
        </div>
      )}

      {importAsk && (
        <ConfirmDialog
          title={opLabel("importTable")}
          message={tpl(t.table.importConfirm, { db: database, table })}
          environment={environment}
          canConfirm={parseCommitRows(importAsk.commitRows) !== null}
          onCancel={() => setImportAsk(null)}
          onConfirm={() => {
            const n = parseCommitRows(importAsk.commitRows);
            if (n !== null) void runImport(importAsk.path, n);
          }}
        >
          <div className="field" style={{ marginTop: 10 }}>
            <span className="field-label">{t.table.importFile}</span>
            <div style={{ fontSize: 11, color: "var(--text-sub)", wordBreak: "break-all" }}>{importAsk.path}</div>
          </div>
          <div className="field">
            <span className="field-label">{t.settings.commitRows}</span>
            <input
              value={importAsk.commitRows}
              inputMode="numeric"
              onChange={(e) => setImportAsk({ ...importAsk, commitRows: e.target.value })}
              style={{ width: 120 }}
            />
          </div>
          <div className="field-hint">{t.settings.commitRowsHint}</div>
          {parseCommitRows(importAsk.commitRows) === null && (
            <div className="form-error">{t.settings.commitRowsInvalid}</div>
          )}
        </ConfirmDialog>
      )}

    </div>
  );
}
