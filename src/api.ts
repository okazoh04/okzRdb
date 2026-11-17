// Rust 側コマンドの薄いラッパー。エラーは Rust の Err(String) がそのまま文字列で届く

import { invoke } from "@tauri-apps/api/core";
import type { ConnectionConfig, ObjectCounts, ObjectList, QueryResult, TablePage, TransferResult, UserAccount } from "./types";
import type { PolicyMatrix } from "./policy";

export const api = {
  listConnections: () => invoke<ConnectionConfig[]>("list_connections"),
  saveConnection: (config: ConnectionConfig) =>
    invoke<ConnectionConfig>("save_connection", { config }),
  removeConnection: (connectionId: string) => invoke<void>("remove_connection", { connectionId }),
  testConnection: (config: ConnectionConfig) => invoke<string>("test_connection", { config }),
  connect: (connectionId: string) => invoke<void>("connect", { connectionId }),
  disconnect: (connectionId: string) => invoke<void>("disconnect", { connectionId }),
  listDatabases: (connectionId: string) => invoke<string[]>("list_databases", { connectionId }),
  listTables: (connectionId: string, database: string) =>
    invoke<string[]>("list_tables", { connectionId, database }),
  fetchTablePage: (connectionId: string, database: string, table: string, offset: number, limit: number) =>
    invoke<TablePage>("fetch_table_page", { connectionId, database, table, offset, limit }),
  insertRow: (connectionId: string, database: string, table: string, values: Record<string, string | null>) =>
    invoke<number>("insert_row", { connectionId, database, table, values }),
  updateRow: (
    connectionId: string,
    database: string,
    table: string,
    key: Record<string, string | null>,
    values: Record<string, string | null>,
  ) => invoke<number>("update_row", { connectionId, database, table, key, values }),
  deleteRow: (connectionId: string, database: string, table: string, key: Record<string, string | null>) =>
    invoke<number>("delete_row", { connectionId, database, table, key }),
  exportTable: (connectionId: string, database: string, table: string, path: string) =>
    invoke<TransferResult>("export_table", { connectionId, database, table, path }),
  importTable: (connectionId: string, database: string, table: string, path: string) =>
    invoke<TransferResult>("import_table", { connectionId, database, table, path }),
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

export function errorText(e: unknown): string {
  return typeof e === "string" ? e : e instanceof Error ? e.message : String(e);
}
