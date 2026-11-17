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
  | "queryDdl";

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
  },
};

export const PERMISSION_LEVELS: PermissionLevel[] = ["allow", "warn", "block"];

/** 本番など「書き込みが危険な環境」かどうかの判定に使う */
export function permissionFor(
  policy: PolicyMatrix,
  env: EnvironmentTier,
  op: OperationKey,
): PermissionLevel {
  return policy[env][op];
}
