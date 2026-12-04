// 画面の設定（端末ごとの好み）。localStorage に保存する

const IMPORT_COMMIT_ROWS_KEY = "okzrdb-import-commit-rows";

/** インポートでコミットする間隔（行）の既定値 */
export const DEFAULT_IMPORT_COMMIT_ROWS = 1000;

/** 入力を間隔の行数にする。0 は「分けない（全体を 1 つのトランザクション）」。読めなければ null */
export function parseCommitRows(text: string): number | null {
  if (!/^\d+$/.test(text.trim())) return null;
  const n = Number(text.trim());
  return Number.isSafeInteger(n) ? n : null;
}

export function loadImportCommitRows(): number {
  const n = parseCommitRows(localStorage.getItem(IMPORT_COMMIT_ROWS_KEY) ?? "");
  return n ?? DEFAULT_IMPORT_COMMIT_ROWS;
}

export function saveImportCommitRows(n: number) {
  localStorage.setItem(IMPORT_COMMIT_ROWS_KEY, String(n));
}
