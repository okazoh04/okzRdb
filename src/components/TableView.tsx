import { useEffect, useState } from "react";
import { api, errorText } from "../api";
import type { TablePage } from "../types";

const PAGE_SIZE = 50;

type Props = {
  connectionId: string;
  database: string;
  table: string;
};

// テーブルの中身を 50 行ずつ表示する（閲覧専用）。
// 親は接続・DB・テーブルごとに key を付けるため、テーブルを変えるとページは先頭に戻る
export default function TableView({ connectionId, database, table }: Props) {
  const [offset, setOffset] = useState(0);
  const [page, setPage] = useState<TablePage | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [reloadKey, setReloadKey] = useState(0);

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

  return (
    <div className="table-view">
      <div className="tv-toolbar">
        <span className="tv-title">
          {database}.{table}
        </span>
        <span className="tv-count">
          {page ? `全 ${total} 件（${shownFrom}〜${shownTo} 件目）` : ""}
          {loading && <span className="tv-loading"> 読み込み中…</span>}
        </span>
        <span className="spacer" />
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

      {page && (
        <div className="grid-wrap">
          <table className="grid">
            <thead>
              <tr>
                {page.columns.map((c) => (
                  <th key={c}>{c}</th>
                ))}
              </tr>
            </thead>
            <tbody>
              {page.rows.length === 0 && (
                <tr>
                  <td className="grid-empty" colSpan={Math.max(1, page.columns.length)}>
                    データがありません
                  </td>
                </tr>
              )}
              {page.rows.map((row, i) => (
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
    </div>
  );
}
