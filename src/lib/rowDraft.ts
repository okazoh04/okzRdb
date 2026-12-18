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

/** 新規行は未入力で開き、変更した非バイナリ列だけを送る。 */
export function insertValues(columns: string[], binaryColumns: string[], fields: Field[]): Record<string, string | null> {
  return Object.fromEntries(columns.flatMap((column, i) => {
    const field = fields[i];
    return field.touched && !binaryColumns.includes(column) ? [[column, field.isNull ? null : field.value]] : [];
  }));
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
