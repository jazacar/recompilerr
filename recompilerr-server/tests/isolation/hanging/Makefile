# Never ends, and does not stop when it is asked to
all:
	echo decrypted > "$$RECOMPILERR_TMP_DIR/decrypted-game-data"
	setsid sh -c "trap '' TERM INT HUP; while :; do sleep 1 & sleep 0.2; done" >/dev/null 2>&1 &
	echo PROBE-HANGING
	trap '' TERM; while :; do sleep 1; done
