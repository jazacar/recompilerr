#!/usr/bin/env bash
cd "$(dirname "$0")" || exit 1
./export-docker.sh
STATUS=$?
echo ""
read -r -p "Finalizado (código $STATUS). Pulsa Enter para cerrar esta ventana..."
exit $STATUS
