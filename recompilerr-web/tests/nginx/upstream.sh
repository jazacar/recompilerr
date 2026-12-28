#!/bin/sh
# Answers one HTTP request on stdin/stdout, in place of recompilerr-server (run by `nc -e`).
cr="$(printf '\r')"

read -r _ uri _
headers=''
while read -r line; do
  line="${line%"$cr"}"
  [ -n "$line" ] || break
  headers="$headers$line|"
done

case "$uri" in
  *mode=cut*)
    # Announces more bytes than it sends
    printf 'HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 1000\r\n\r\ndata: first\n\n'
    ;;
  *)
    printf 'HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: %s\n\n' "$headers"
    sleep 1
    printf 'data: last\n\n'
    ;;
esac
