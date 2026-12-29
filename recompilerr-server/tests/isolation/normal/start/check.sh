#!/bin/sh
# Tries packages that work and packages that do not, as the build agent does with a finished one.
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
package="$TMPDIR/package"
mkdir -p "$package"
cd "$package"

# $1: launcher, $2: seconds, the rest: texts that the answer must have
expect() {
    launcher="$1" seconds="$2"; shift 2
    printf '#!/bin/sh\ncd "$(dirname "$0")"\n%s\n' "$launcher" > start.sh
    chmod +x start.sh
    answer="$(recompilerr-try-start --seconds "$seconds" "$package/start.sh")"
    for text in "$@"; do
        case "$answer" in
            *"$text"*) ;;
            *) printf 'PROBE-START-CHECK-FAILED: no "%s" in:\n%s\n' "$text" "$answer"; exit 1 ;;
        esac
    done
    if pgrep -f "Xvfb|probe-leftover" > /dev/null; then echo "PROBE-START-CHECK-FAILED: processes left"; exit 1; fi
}

cc "$here/game.c" -o game -lSDL2 -lGL -lvulkan
expect 'setsid sh -c "trap \"\" TERM; while :; do sleep 1; done" probe-leftover & exec ./game' 6 \
    "PROBE-GAME-DRAWS with llvmpipe" "still running after 6s" "Screen: 3 colors" "Deleted 1 file(s)"
test ! -e created-by-the-game

echo 'void missing(void) {}' > missing.c
echo 'void missing(void); int main(void) { missing(); }' > broken.c
cc -shared missing.c -o libmissing.so
cc broken.c -L. -lmissing -o broken
rm libmissing.so
expect 'exec ./broken' 6 "libmissing.so: cannot open shared object file" "exit code 127" "Screen: EMPTY"
expect 'kill -SEGV $$' 6 "CRASHED" "SIGSEGV"
echo PROBE-START-CHECKED
