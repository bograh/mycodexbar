#!/bin/sh
# Fake `codex app-server` for tests. Ignores its arguments.
# FAKE_CODEX_MODE: ok (default) | hang | error | noisy | logged_out
mode="${FAKE_CODEX_MODE:-ok}"
dir="$(cd "$(dirname "$0")" && pwd)"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      if [ "$mode" = hang ]; then exec sleep 60; fi
      echo "{\"id\":$id,\"result\":{\"userAgent\":\"fake\"}}" ;;
    *'"method":"account/read"'*)
      if [ "$mode" = noisy ]; then
        echo '{"method":"remoteControl/status/changed","params":{"status":"disabled"}}'
        echo 'this line is not json'
      fi
      if [ "$mode" = logged_out ]; then
        echo "{\"id\":$id,\"result\":{\"account\":null,\"requiresOpenaiAuth\":true}}"
      else
        echo "{\"id\":$id,\"result\":$(tr -d '\n' < "$dir/codex_account.json")}"
      fi ;;
    *'"method":"account/rateLimits/read"'*)
      if [ "$mode" = error ]; then
        echo "{\"id\":$id,\"error\":{\"code\":-32000,\"message\":\"backend unavailable\"}}"
      else
        echo "{\"id\":$id,\"result\":$(tr -d '\n' < "$dir/codex_rate_limits_free.json")}"
      fi ;;
  esac
done
