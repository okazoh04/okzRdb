#!/usr/bin/env bash
# 動作確認用の MariaDB・PostgreSQL と SSH サーバーを、podman の pod（ネットワークを共有するコンテナの組）で起動・停止する。
#
#   scripts/test-db.sh start   起動（初回は pod を作る。準備ができるまで待つ）
#   scripts/test-db.sh stop    停止（コンテナとデータは残す）
#   scripts/test-db.sh status  状態を表示
#   scripts/test-db.sh shell   mariadb クライアントで接続
#   scripts/test-db.sh psql    psql で PostgreSQL に接続
#   scripts/test-db.sh clean   停止して pod とデータ・テスト用の鍵を消す
#
# MariaDB : 127.0.0.1:${OKZRDB_TEST_PORT:-3306}  ユーザー root  パスワード okzrdb-test  DB okzrdb_test
# PostgreSQL: 127.0.0.1:${OKZRDB_TEST_PG_PORT:-5432}  ユーザー postgres  パスワード okzrdb-test  DB okzrdb_test
# SSH     : 127.0.0.1:${OKZRDB_TEST_SSH_PORT:-2222}  ユーザー okz  パスワード okzrdb-test
#           鍵認証用の鍵: ~/.cache/okzrdb-test/id_ed25519
#           SSH サーバーから見た DB は 127.0.0.1:3306 / 127.0.0.1:5432（pod の中でネットワークを共有するため）
# どちらも 127.0.0.1 だけで待ち受けるので、外からはつながらない。
# toolbox の中から実行した場合は、ホストの podman を使う（toolbox はホストとネットワークを共有する）。
set -euo pipefail

POD="okzrdb-test"
DB="okzrdb-test-mariadb"
SSHD="okzrdb-test-sshd"
PG="okzrdb-test-postgres"
PG_IMAGE="${OKZRDB_TEST_PG_IMAGE:-docker.io/library/postgres:17}"
DB_IMAGE="${OKZRDB_TEST_IMAGE:-docker.io/library/mariadb:11}"
SSHD_IMAGE="docker.io/library/alpine:3"
PORT="${OKZRDB_TEST_PORT:-3306}"
SSH_PORT="${OKZRDB_TEST_SSH_PORT:-2222}"
PG_PORT="${OKZRDB_TEST_PG_PORT:-5432}"
PASSWORD="okzrdb-test"
VOLUME="okzrdb-test-data"
PG_VOLUME="okzrdb-test-pgdata"
KEY_DIR="${XDG_CACHE_HOME:-$HOME/.cache}/okzrdb-test"

if command -v podman >/dev/null 2>&1; then
  PODMAN=(podman)
elif command -v flatpak-spawn >/dev/null 2>&1; then
  PODMAN=(flatpak-spawn --host podman)
else
  echo "podman が見つかりません" >&2
  exit 1
fi

pod_exists() { "${PODMAN[@]}" pod exists "$POD"; }
running() { [ "$("${PODMAN[@]}" inspect -f '{{.State.Running}}' "$1" 2>/dev/null)" = "true" ]; }

# sshd のコンテナで動かすスクリプト。初回だけ openssh を入れ、ユーザーを作る
SSHD_SCRIPT='
set -e
if ! command -v sshd >/dev/null; then
  apk add --no-cache openssh >/dev/null
  ssh-keygen -A >/dev/null
  adduser -D okz
  echo "okz:'"$PASSWORD"'" | chpasswd 2>/dev/null
  mkdir -p /home/okz/.ssh
  cp /keys/id_ed25519.pub /home/okz/.ssh/authorized_keys
  chown -R okz:okz /home/okz/.ssh
  chmod 700 /home/okz/.ssh
  chmod 600 /home/okz/.ssh/authorized_keys
fi
exec /usr/sbin/sshd -D -e -p 2222 -o PasswordAuthentication=yes -o AllowTcpForwarding=yes
'

create() {
  mkdir -p "$KEY_DIR"
  if [ ! -f "$KEY_DIR/id_ed25519" ]; then
    ssh-keygen -q -t ed25519 -N "" -C okzrdb-test -f "$KEY_DIR/id_ed25519"
  fi
  "${PODMAN[@]}" pod create --name "$POD" \
    -p "127.0.0.1:${PORT}:3306" \
    -p "127.0.0.1:${SSH_PORT}:2222" \
    -p "127.0.0.1:${PG_PORT}:5432" >/dev/null
  "${PODMAN[@]}" run -d --pod "$POD" --name "$DB" \
    -v "${VOLUME}:/var/lib/mysql" \
    -e MARIADB_ROOT_PASSWORD="$PASSWORD" \
    -e MARIADB_DATABASE=okzrdb_test \
    "$DB_IMAGE" >/dev/null
  "${PODMAN[@]}" run -d --pod "$POD" --name "$PG" \
    -v "${PG_VOLUME}:/var/lib/postgresql/data" \
    -e POSTGRES_PASSWORD="$PASSWORD" \
    -e POSTGRES_DB=okzrdb_test \
    "$PG_IMAGE" >/dev/null
  "${PODMAN[@]}" run -d --pod "$POD" --name "$SSHD" \
    -v "${KEY_DIR}:/keys:ro,z" \
    "$SSHD_IMAGE" sh -c "$SSHD_SCRIPT" >/dev/null
}

wait_ready() {
  printf "準備ができるまで待っています"
  for _ in $(seq 1 120); do
    # 初期化中の仮サーバーは TCP を受け付けないので、TCP でログインできたら準備完了とみなす
    if "${PODMAN[@]}" exec "$DB" mariadb -h127.0.0.1 -uroot -p"$PASSWORD" -e "SELECT 1" >/dev/null 2>&1 \
      && "${PODMAN[@]}" exec "$PG" pg_isready -h 127.0.0.1 -U postgres >/dev/null 2>&1 \
      && "${PODMAN[@]}" exec "$SSHD" sh -c 'nc -z 127.0.0.1 2222' >/dev/null 2>&1; then
      echo " OK"
      return 0
    fi
    printf "."
    sleep 1
  done
  echo
  echo "120 秒待っても起動しませんでした。ログ: ${PODMAN[*]} logs $DB / $PG / $SSHD" >&2
  return 1
}

cmd_start() {
  # PostgreSQL を足す前に作った pod には、PostgreSQL のコンテナとポートが無い。
  # pod のポートは後から足せないので作り直す（データのボリュームと鍵は残る）
  if pod_exists && ! "${PODMAN[@]}" container exists "$PG"; then
    echo "PostgreSQL を足すため、pod を作り直します（データは残ります）"
    "${PODMAN[@]}" pod rm -f "$POD" >/dev/null
  fi
  if pod_exists; then
    "${PODMAN[@]}" pod start "$POD" >/dev/null
  else
    create
  fi
  wait_ready
  echo "MariaDB: 127.0.0.1:${PORT}  ユーザー: root  パスワード: ${PASSWORD}  DB: okzrdb_test"
  echo "PostgreSQL: 127.0.0.1:${PG_PORT}  ユーザー: postgres  パスワード: ${PASSWORD}  DB: okzrdb_test"
  echo "SSH    : 127.0.0.1:${SSH_PORT}  ユーザー: okz  パスワード: ${PASSWORD}  鍵: ${KEY_DIR}/id_ed25519"
  echo "         SSH 経由の DB の接続先: 127.0.0.1:3306（MariaDB）/ 127.0.0.1:5432（PostgreSQL）"
}

cmd_stop() {
  if pod_exists && running "$DB"; then
    "${PODMAN[@]}" pod stop "$POD" >/dev/null
    echo "停止しました"
  else
    echo "起動していません"
  fi
}

cmd_status() {
  if ! pod_exists; then
    echo "pod がありません（start で作ります）"
    return
  fi
  for c in "$DB" "$PG" "$SSHD"; do
    if running "$c"; then echo "$c: 起動中"; else echo "$c: 停止中"; fi
  done
}

cmd_shell() {
  running "$DB" || { echo "起動していません" >&2; exit 1; }
  "${PODMAN[@]}" exec -it "$DB" mariadb -uroot -p"$PASSWORD" okzrdb_test
}

cmd_psql() {
  running "$PG" || { echo "起動していません" >&2; exit 1; }
  "${PODMAN[@]}" exec -it "$PG" psql -U postgres okzrdb_test
}

cmd_clean() {
  pod_exists && "${PODMAN[@]}" pod rm -f "$POD" >/dev/null
  for v in "$VOLUME" "$PG_VOLUME"; do
    "${PODMAN[@]}" volume exists "$v" && "${PODMAN[@]}" volume rm "$v" >/dev/null
  done
  rm -rf "$KEY_DIR"
  echo "pod とデータ・テスト用の鍵を消しました"
}

case "${1:-}" in
  start) cmd_start ;;
  stop) cmd_stop ;;
  status) cmd_status ;;
  shell) cmd_shell ;;
  psql) cmd_psql ;;
  clean) cmd_clean ;;
  *)
    echo "使い方: $0 {start|stop|status|shell|psql|clean}" >&2
    exit 1
    ;;
esac
