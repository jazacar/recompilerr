# Never ends, and does not stop when it is asked to
all:
	echo decrypted > "$$RECOMPILERR_TMP_DIR/decrypted-game-data"
	setsid sh -c "trap '' TERM INT HUP; while :; do sleep 1 & sleep 0.2; done" >/dev/null 2>&1 &
	printf '#!/bin/sh\ntrap "" TERM INT HUP; while :; do sleep 1; done\n' > "$$RECOMPILERR_OUT_DIR/game.sh"
	chmod +x "$$RECOMPILERR_OUT_DIR/game.sh"
	recompilerr-try-start --seconds 300 "$$RECOMPILERR_OUT_DIR/game.sh" &
	for i in 1 2 3 4 5 6 7 8 9 10; do test -e /tmp/.X11-unix/X0 && break; sleep 0.5; done; test -e /tmp/.X11-unix/X0
	echo PROBE-HANGING
	trap '' TERM; while :; do sleep 1; done
