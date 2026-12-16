// Rust 側 (src-tauri/src/db/mod.rs など) の構造体と対応させる

/** 接続先の DB の種類（Rust の `DbKind`） */
export type DbKind = "mariadb" | "postgres";

/** 種類ごとの既定のポート */
export const DEFAULT_PORT: Record<DbKind, number> = { mariadb: 3306, postgres: 5432 };

/** 識別子を引用符で囲む（MariaDB はバッククォート、PostgreSQL は二重引用符） */
export function quoteIdent(kind: DbKind, name: string): string {
  return kind === "postgres" ? `"${name.replace(/"/g, '""')}"` : "`" + name.replace(/`/g, "``") + "`";
}

/** DB の種類の表示名 */
export const DB_KIND_LABEL: Record<DbKind, string> = { mariadb: "MariaDB", postgres: "PostgreSQL" };

/** 接続の段階（Rust の connect.rs の STAGE_*）。SSH トンネル → サーバーへの到達確認 → DB の認証 */
export type ConnectStage = "ssh" | "tcp" | "db";
export type ConnectStageStatus = "start" | "ok" | "error";
export type ConnectProgress = Partial<Record<ConnectStage, ConnectStageStatus>>;

/** 接続先の環境区分。操作ポリシーの列を決める */
export type EnvironmentTier = "production" | "staging" | "development";

export interface ConnectionConfig {
  /** 接続ごとの一意 ID（バックエンドで採番） */
  id: string;
  name: string;
  /** DB の種類。古い接続設定には無いので、バックエンドが MariaDB として補って返す */
  kind: DbKind;
  environment: EnvironmentTier;
  host: string;
  port: number;
  username: string;
  /** 平文で持つのは UI 内だけ。保存時はバックエンドが暗号化する */
  password: string;
  /** MariaDB では既定のデータベース（空なら指定なし）。PostgreSQL では接続するデータベース（空なら postgres）。
   *  PostgreSQL のツリーの 2 段目（Selection.database）はスキーマ */
  database: string | null;
  tls: boolean;
  /** null なら直接接続。値があれば SSH トンネル経由（host / port は SSH サーバーから見た DB の位置） */
  ssh: SshConfig | null;
}

export interface SshConfig {
  host: string;
  port: number;
  username: string;
  /** 暗号化して保存される。鍵ファイルを使うときは空でよい */
  password: string;
  /** 鍵ファイルのパス（空ならパスワード認証） */
  keyFile: string;
  /** 初回接続で記録したフィンガープリント。null は未記録 */
  hostKeyFingerprint: string | null;
}

/** サイドバーで選んでいる位置。接続だけ、DB まで、テーブルまで、のいずれか */
export interface Selection {
  connectionId: string;
  database: string | null;
  table: string | null;
}

/** クエリ結果。値は JSON に写像して返す（BLOB は base64 文字列） */
export interface QueryResult {
  columns: string[];
  rows: (string | number | boolean | null)[][];
  /** 変更系クエリの影響行数（SELECT では null） */
  affectedRows: number | null;
  elapsedMs: number;
  /** 行数の上限で打ち切ったか */
  truncated: boolean;
  /** 表の中で編集できるときの書き込み先。編集できない結果（JOIN・集計・キーの列がない、など）なら null */
  edit: EditTarget | null;
}

/** クエリの結果の書き込み先 */
export interface EditTarget {
  database: string;
  table: string;
  /** 結果の列（順番どおり）に当たる、テーブルの列名 */
  columns: string[];
  rowKey: RowKey;
  binaryColumns: string[];
}

/** テーブルの 1 ページ分（閲覧用） */
/** 行の特定方法。主キー → NOT NULL の UNIQUE キー → 行の全列のハッシュ、の順にバックエンドが選ぶ */
export type RowKey =
  | { kind: "primary"; columns: string[] }
  | { kind: "unique"; name: string; columns: string[] }
  | { kind: "rowHash" };

/** 書き込む行の指定。テーブルの RowKey に合っていなければバックエンドが拒否する */
export type RowRef =
  | { kind: "key"; values: Record<string, string | null> }
  | { kind: "hash"; hash: string };

/** RowKey のキー列（rowHash なら空） */
export function keyColumns(k: RowKey): string[] {
  return k.kind === "rowHash" ? [] : k.columns;
}

export interface TablePage {
  columns: string[];
  rows: (string | number | boolean | null)[][];
  total: number;
  offset: number;
  limit: number;
  /** 行の特定方法（更新・削除で使う） */
  rowKey: RowKey;
  /** rowKey が rowHash のときだけ、各行のハッシュ（rows と同じ順） */
  rowHashes: string[] | null;
  /** バイナリ列（BLOB・BINARY・BIT 系）。表示は base64 で、表の中では編集できない */
  binaryColumns: string[];
}

/** インポート・エクスポート・ダンプ・リストアの結果 */
export interface TransferResult {
  tables: number;
  rows: number;
}

/** テーブル以外のオブジェクトの一覧（1 つの DB 分） */
export interface ObjectList {
  views: string[];
  routines: { name: string; kind: "PROCEDURE" | "FUNCTION" }[];
  triggers: string[];
  events: string[];
  /** 読めなかった種類のエラー文（その種類の一覧は空） */
  errors: string[];
}

/** DB ごとのオブジェクト件数 */
export interface ObjectCounts {
  views: number;
  routines: number;
  triggers: number;
  events: number;
}

/** サーバーのアカウント（ユーザー@ホスト） */
export interface UserAccount {
  user: string;
  host: string;
}
