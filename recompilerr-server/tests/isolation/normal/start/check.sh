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

# The game damages the file of the screen: exit code 2, as any other try that could not be made
for size in 0 5000; do
    printf '#!/bin/sh\ntruncate -s %s "$HOME/../Xvfb_screen0"; sleep 30\n' "$size" > start.sh
    code=0
    answer="$(recompilerr-try-start --seconds 2 "$package/start.sh" 2>&1)" || code=$?
    case "$code $answer" in
        "2 "*"could not be tried"*) ;;
        *) printf 'PROBE-START-CHECK-FAILED: exit code %s with a damaged screen:\n%s\n' "$code" "$answer"; exit 1 ;;
    esac
done
echo PROBE-START-CHECKED
