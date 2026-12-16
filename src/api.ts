// Rust 側コマンドの薄いラッパー。エラーは Rust の Err(String) がそのまま文字列で届く

import { invoke } from "@tauri-apps/api/core";
import { t } from "./i18n";
import type { ConnectionConfig, ObjectCounts, ObjectList, QueryResult, TablePage, TransferResult, UserAccount, RowRef } from "./types";
import type { PolicyMatrix } from "./policy";

export const api = {
  listConnections: () => invoke<ConnectionConfig[]>("list_connections"),
  saveConnection: (config: ConnectionConfig) =>
    invoke<ConnectionConfig>("save_connection", { config }),
  removeConnection: (connectionId: string) => invoke<void>("remove_connection", { connectionId }),
  /** token は段階の知らせ（connect-progress）を見分ける値。connect は接続 ID を使う */
  testConnection: (config: ConnectionConfig, token: string) =>
    invoke<string>("test_connection", { config, token }),
  connect: (connectionId: string) => invoke<void>("connect", { connectionId }),
  disconnect: (connectionId: string) => invoke<void>("disconnect", { connectionId }),
  listDatabases: (connectionId: string) => invoke<string[]>("list_databases", { connectionId }),
  listTables: (connectionId: string, database: string) =>
    invoke<string[]>("list_tables", { connectionId, database }),
  listColumns: (connectionId: string, database: string, table: string) =>
    invoke<string[]>("list_columns", { connectionId, database, table }),
  /** filter は WHERE の条件（空なら全件） */
  fetchTablePage: (connectionId: string, database: string, table: string, filter: string, offset: number, limit: number) =>
    invoke<TablePage>("fetch_table_page", { connectionId, database, table, filter, offset, limit }),
  insertRow: (connectionId: string, database: string, table: string, values: Record<string, string | null>) =>
    invoke<number>("insert_row", { connectionId, database, table, values }),
  updateRow: (
    connectionId: string,
    database: string,
    table: string,
    row: RowRef,
    values: Record<string, string | null>,
  ) => invoke<number>("update_row", { connectionId, database, table, row, values }),
  deleteRow: (connectionId: string, database: string, table: string, row: RowRef) =>
    invoke<number>("delete_row", { connectionId, database, table, row }),
  dropTable: (connectionId: string, database: string, table: string) =>
    invoke<void>("drop_table", { connectionId, database, table }),
  truncateTable: (connectionId: string, database: string, table: string) =>
    invoke<void>("truncate_table", { connectionId, database, table }),
  exportTable: (connectionId: string, database: string, table: string, path: string) =>
    invoke<TransferResult>("export_table", { connectionId, database, table, path }),
  /** commitEvery 行ごとにコミットする（0 なら全体を 1 つのトランザクション） */
  importTable: (connectionId: string, database: string, table: string, path: string, commitEvery: number) =>
    invoke<TransferResult>("import_table", { connectionId, database, table, path, commitEvery }),
  dumpDatabase: (connectionId: string, database: string, path: string) =>
    invoke<TransferResult>("dump_database", { connectionId, database, path }),
  restoreDatabase: (connectionId: string, database: string, path: string) =>
    invoke<TransferResult>("restore_database", { connectionId, database, path }),
  listObjects: (connectionId: string, database: string) =>
    invoke<ObjectList>("list_objects", { connectionId, database }),
  countObjects: (connectionId: string) =>
    invoke<Record<string, ObjectCounts>>("count_objects", { connectionId }),
  showDefinition: (connectionId: string, database: string, kind: string, name: string) =>
    invoke<string>("show_definition", { connectionId, database, kind, name }),
  dropObject: (connectionId: string, database: string, kind: string, name: string) =>
    invoke<void>("drop_object", { connectionId, database, kind, name }),
  listUsers: (connectionId: string) => invoke<UserAccount[]>("list_users", { connectionId }),
  showGrants: (connectionId: string, user: string, host: string) =>
    invoke<string[]>("show_grants", { connectionId, user, host }),
  createUser: (connectionId: string, user: string, host: string, password: string | null) =>
    invoke<void>("create_user", { connectionId, user, host, password }),
  dropUser: (connectionId: string, user: string, host: string) =>
    invoke<void>("drop_user", { connectionId, user, host }),
  grantPrivileges: (
    connectionId: string,
    user: string,
    host: string,
    privileges: string[],
    object: string,
    withGrantOption: boolean,
  ) => invoke<void>("grant_privileges", { connectionId, user, host, privileges, object, withGrantOption }),
  revokePrivileges: (connectionId: string, user: string, host: string, privileges: string[], object: string) =>
    invoke<void>("revoke_privileges", { connectionId, user, host, privileges, object }),
  getPolicy: () => invoke<PolicyMatrix>("get_policy"),
  setPolicy: (policy: PolicyMatrix) => invoke<void>("set_policy", { policy }),
  executeQuery: (connectionId: string, database: string | null, sql: string) =>
    invoke<QueryResult>("execute_query", { connectionId, database, sql }),
};

/**
 * エラーの文字列を、今の言語の文にする。
 * Rust 側は表示文を持たず、「@@種類|引数|引数」の形で返す（種類は辞書の errors のキー）。
 * DB や ssh が返す生の文（英語）は、そのまま出す。
 */
export function translateError(raw: string): string {
  if (!raw.startsWith("@@")) return raw;
  // 原因のエラーは U+001E の後ろに付く。先に訳して、最後の引数として埋め込む
  const causeAt = raw.indexOf("\u001e");
  if (causeAt >= 0) {
    raw = `${raw.slice(0, causeAt)}\u001f${translateError(raw.slice(causeAt + 1))}`;
  }
  // Rust 側は引数を U+001F（単位区切り）でつないで返す
  const [key, ...rest] = raw.slice(2).split("\u001f");
  const dict = t();
  const table = dict.errors as Record<string, string>;
  const template = table[key];
  if (!template) return raw;
  let args = rest;
  if (key === "policyBlocked") {
    // 引数は環境と操作の名前（キー）。表示名に直す
    const envs = dict.env as Record<string, string>;
    const ops = dict.op as Record<string, string>;
    args = [envs[rest[0]] ?? rest[0], ops[rest[1]] ?? rest[1]];
  }
  return template.replace(/\{(\d+)\}/g, (_, i: string) => args[Number(i)] ?? "");
}

export function errorText(e: unknown): string {
  const raw = typeof e === "string" ? e : e instanceof Error ? e.message : String(e);
  return translateError(raw);
}
