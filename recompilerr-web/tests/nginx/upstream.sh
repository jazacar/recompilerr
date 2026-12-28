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
  *mode=part*)
    printf 'HTTP/1.1 206 Partial Content\r\nContent-Type: application/zip\r\nAccept-Ranges: bytes\r\n'
    printf 'ETag: "sample"\r\nContent-Range: bytes 5-%s/900\r\nContent-Length: %s\r\n\r\n%s' \
      "$((${#headers} + 4))" "${#headers}" "$headers"
    ;;
  *mode=large*)
    # Much more than all the buffers on the way
    printf 'HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\nContent-Length: 209715200\r\n\r\n'
    head -c 209715200 /dev/zero
    ;;
  *)
    printf 'HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: %s\n\n' "$headers"
    sleep 1
    printf 'data: last\n\n'
    ;;
esac
