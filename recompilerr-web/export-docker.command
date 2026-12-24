#!/usr/bin/env bash
cd "$(dirname "$0")" || exit 1
./export-docker.sh
STATUS=$?
echo ""
read -r -p "Finished (exit code $STATUS). Press Enter to close this window..."
exit $STATUS
