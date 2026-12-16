// 行の編集（表の中の入力欄）で使う、入力状態と変更の計算

import type { RowRef } from "../types";

export type CellValue = string | number | boolean | null;

/** 1 セル分の入力状態 */
export type Field = { value: string; isNull: boolean; touched: boolean };

/** 表示用に切り詰めた値か（先頭だけなので、編集すると全体を壊す） */
export function isTruncated(v: CellValue | undefined): boolean {
  if (typeof v !== "string") return false;
  return /^<\d+ bytes>$/.test(v) || (v.endsWith("…") && [...v].length === 1001);
}

/** 行の元の値から、入力状態を作る（追加のときは row を null にする） */
export function initFields(columns: string[], row: CellValue[] | null): Field[] {
  return columns.map((_, i) => {
    const v = row ? row[i] : null;
    return { value: v === null || v === undefined ? "" : String(v), isNull: v === null, touched: false };
  });
}

/**
 * 送る変更を作る。
 * 追加：触った列だけ（触らない列は DB の既定値に任せる）。
 * 更新：元の値から変えた列だけ。キーの列（行の特定に使う列）と、切り詰めた値の列は送らない。
 * バイナリ列はどちらでも送らない（表示の base64 を文字列のまま書くと壊れるため）。
 */
export function collectChanges(
  mode: "insert" | "update",
  columns: string[],
  keyColumns: string[],
  binaryColumns: string[],
  fields: Field[],
  original: CellValue[] | null,
): Record<string, string | null> {
  const out: Record<string, string | null> = {};
  columns.forEach((col, i) => {
    const f = fields[i];
    if (binaryColumns.includes(col)) return;
    if (mode === "insert") {
      if (!f.touched) return;
      out[col] = f.isNull ? null : f.value;
      return;
    }
    if (keyColumns.includes(col) || isTruncated(original ? original[i] : null)) return;
    const before = original && original[i] !== null && original[i] !== undefined ? String(original[i]) : null;
    const next = f.isNull ? null : f.value;
    if (next !== before) out[col] = next;
  });
  return out;
}

/** キーの列の値で行を指す */
export function keyRef(columns: string[], keyColumns: string[], row: CellValue[]): RowRef {
  const values: Record<string, string | null> = {};
  for (const col of keyColumns) {
    const v = row[columns.indexOf(col)] ?? null;
    values[col] = v === null ? null : String(v);
  }
  return { kind: "key", values };
}
