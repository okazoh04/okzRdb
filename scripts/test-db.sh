#!/usr/bin/env bash
# 動作確認用の MariaDB を podman のコンテナで起動・停止する。
#
#   scripts/test-db.sh start   起動（初回はコンテナを作る。準備ができるまで待つ）
#   scripts/test-db.sh stop    停止（コンテナとデータは残す）
#   scripts/test-db.sh status  状態を表示
#   scripts/test-db.sh shell   mariadb クライアントで接続
#   scripts/test-db.sh clean   停止してコンテナとデータを消す
#
# 接続先: 127.0.0.1:${OKZRDB_TEST_PORT:-3306}  ユーザー root  パスワード okzrdb-test
# 127.0.0.1 だけで待ち受けるので、外からはつながらない。
# toolbox の中から実行した場合は、ホストの podman を使う（toolbox はホストとネットワークを共有する）。
set -euo pipefail

NAME="okzrdb-test-mariadb"
IMAGE="${OKZRDB_TEST_IMAGE:-docker.io/library/mariadb:11}"
PORT="${OKZRDB_TEST_PORT:-3306}"
PASSWORD="okzrdb-test"
VOLUME="okzrdb-test-data"

if command -v podman >/dev/null 2>&1; then
  PODMAN=(podman)
elif command -v flatpak-spawn >/dev/null 2>&1; then
  PODMAN=(flatpak-spawn --host podman)
else
  echo "podman が見つかりません" >&2
  exit 1
fi

exists() { "${PODMAN[@]}" container exists "$NAME"; }
running() { [ "$("${PODMAN[@]}" inspect -f '{{.State.Running}}' "$NAME" 2>/dev/null)" = "true" ]; }

wait_ready() {
  printf "準備ができるまで待っています"
  for _ in $(seq 1 60); do
    # 初期化中の仮サーバーは TCP を受け付けないので、TCP でログインできたら準備完了とみなす
    if "${PODMAN[@]}" exec "$NAME" mariadb -h127.0.0.1 -uroot -p"$PASSWORD" -e "SELECT 1" >/dev/null 2>&1; then
      echo " OK"
      return 0
    fi
    printf "."
    sleep 1
  done
  echo
  echo "60 秒待っても起動しませんでした。ログ: ${PODMAN[*]} logs $NAME" >&2
  return 1
}

cmd_start() {
  if running; then
    echo "起動済みです"
  elif exists; then
    "${PODMAN[@]}" start "$NAME" >/dev/null
  else
    "${PODMAN[@]}" run -d --name "$NAME" \
      -p "127.0.0.1:${PORT}:3306" \
      -v "${VOLUME}:/var/lib/mysql" \
      -e MARIADB_ROOT_PASSWORD="$PASSWORD" \
      -e MARIADB_DATABASE=okzrdb_test \
      "$IMAGE" >/dev/null
  fi
  wait_ready
  echo "接続先: 127.0.0.1:${PORT}  ユーザー: root  パスワード: ${PASSWORD}  DB: okzrdb_test"
}

cmd_stop() {
  if running; then
    "${PODMAN[@]}" stop "$NAME" >/dev/null
    echo "停止しました"
  else
    echo "起動していません"
  fi
}

cmd_status() {
  if running; then
    echo "起動中（127.0.0.1:${PORT}）"
  elif exists; then
    echo "停止中"
  else
    echo "コンテナがありません（start で作ります）"
  fi
}

cmd_shell() {
  running || { echo "起動していません" >&2; exit 1; }
  "${PODMAN[@]}" exec -it "$NAME" mariadb -uroot -p"$PASSWORD" okzrdb_test
}

cmd_clean() {
  exists && "${PODMAN[@]}" rm -f "$NAME" >/dev/null
  "${PODMAN[@]}" volume exists "$VOLUME" && "${PODMAN[@]}" volume rm "$VOLUME" >/dev/null
  echo "コンテナとデータを消しました"
}

case "${1:-}" in
  start) cmd_start ;;
  stop) cmd_stop ;;
  status) cmd_status ;;
  shell) cmd_shell ;;
  clean) cmd_clean ;;
  *)
    echo "使い方: $0 {start|stop|status|shell|clean}" >&2
    exit 1
    ;;
esac
