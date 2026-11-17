import { api } from "./api";
import type { EnvironmentTier } from "./types";

// okzMongo の環境別ポリシーを MariaDB の操作に合わせたもの。
// 操作の列は「MongoDB の概念 → RDB の概念」で読み替えている
//   ドキュメント追加 → 行の追加 / コレクション → テーブル / DB リストア → データベースのダンプ復元

export type PermissionLevel = "allow" | "warn" | "block";

export type OperationKey =
  | "insertRow"
  | "updateRow"
  | "deleteRow"
  | "dropTable"
  | "truncateTable"
  | "importTable"
  | "restoreDatabase"
  | "queryWrite"
  | "queryDdl"
  | "dropObject"
  | "accountChange";

export type PolicyMatrix = Record<EnvironmentTier, Record<OperationKey, PermissionLevel>>;

export const ENVIRONMENT_TIERS: EnvironmentTier[] = ["production", "staging", "development"];

export const OPERATION_KEYS: OperationKey[] = [
  "insertRow",
  "updateRow",
  "deleteRow",
  "dropTable",
  "truncateTable",
  "importTable",
  "restoreDatabase",
  "queryWrite",
  "queryDdl",
  "dropObject",
  "accountChange",
];

export const DEFAULT_POLICY: PolicyMatrix = {
  production: {
    insertRow: "warn",
    updateRow: "warn",
    deleteRow: "warn",
    dropTable: "block",
    truncateTable: "block",
    importTable: "block",
    restoreDatabase: "block",
    queryWrite: "warn",
    queryDdl: "block",
    dropObject: "block",
    accountChange: "block",
  },
  staging: {
    insertRow: "allow",
    updateRow: "allow",
    deleteRow: "warn",
    dropTable: "warn",
    truncateTable: "warn",
    importTable: "warn",
    restoreDatabase: "warn",
    queryWrite: "allow",
    queryDdl: "warn",
    dropObject: "warn",
    accountChange: "warn",
  },
  development: {
    insertRow: "allow",
    updateRow: "allow",
    deleteRow: "allow",
    dropTable: "allow",
    truncateTable: "allow",
    importTable: "allow",
    restoreDatabase: "allow",
    queryWrite: "allow",
    queryDdl: "allow",
    dropObject: "allow",
    accountChange: "allow",
  },
};

export const PERMISSION_LEVELS: PermissionLevel[] = ["allow", "warn", "block"];

/** 環境・操作の権限を返す */
export function permissionFor(
  policy: PolicyMatrix,
  env: EnvironmentTier,
  op: OperationKey,
): PermissionLevel {
  return policy[env][op];
}

// 表示用のラベルと色（okzMongo と同じ割り当て）
export const ENV_LABEL: Record<EnvironmentTier, string> = {
  production: "本番",
  staging: "検証",
  development: "開発",
};

export const ENV_COLOR: Record<EnvironmentTier, string> = {
  production: "var(--red)",
  staging: "var(--yellow)",
  development: "var(--green)",
};

export const OP_LABEL: Record<OperationKey, string> = {
  insertRow: "行の追加",
  updateRow: "行の更新",
  deleteRow: "行の削除",
  dropTable: "テーブル削除",
  truncateTable: "テーブルの TRUNCATE",
  importTable: "インポート",
  restoreDatabase: "DB リストア",
  queryWrite: "クエリでの書き込み",
  queryDdl: "クエリでの DDL",
  dropObject: "オブジェクトの削除",
  accountChange: "アカウントの変更",
};

export const PERMISSION_LABEL: Record<PermissionLevel, string> = {
  allow: "許可",
  warn: "警告",
  block: "禁止",
};

// ポリシーの正は Rust 側（policy.json）。ここでは画面の表示と事前の確認に使う写しを持つ。
// 禁止の判定は必ずバックエンドで行うので、写しがずれても安全側に止まる
let current: PolicyMatrix = DEFAULT_POLICY;

export function currentPolicy(): PolicyMatrix {
  return current;
}

export async function loadPolicy(): Promise<PolicyMatrix> {
  try {
    current = await api.getPolicy();
  } catch {
    // 読めなければ既定値のまま
  }
  return current;
}

export async function savePolicy(policy: PolicyMatrix): Promise<void> {
  await api.setPolicy(policy);
  current = policy;
}

/** 現在の設定での権限（設定画面で変えた値を反映する） */
export function policyLevel(env: EnvironmentTier, op: OperationKey): PermissionLevel {
  return permissionFor(current, env, op);
}
