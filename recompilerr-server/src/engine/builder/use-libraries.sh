# Added by Recompilerr. The start script of the game reads this file first.
# Each folder next to it has one library that the graphics drivers and other parts of the system
# load too. They need the copy of the system, so the one of this package is only used if the system
# has none, or one that is older than what the game needs.

# Prints the folders to add to LD_LIBRARY_PATH, each one with ":" at its end
recompilerr_libraries() (
    here="$RECOMPILERR_PACKAGE/recompilerr-fallback"
    loader=/lib64/ld-linux-x86-64.so.2
    tab=$(printf '\t')
    added=
    all=
    for folder in "$here"/*/; do
        folder=${folder%/}
        all="$all${folder##*/}:"
    done
    [ -x "$loader" ] && [ -r "$here/programs.txt" ] || exit 0
    while :; do
        # Like ldd: lists the libraries of each program without starting it. Preloading them all once
        # also finds the missing ones that the game only opens while it runs.
        report=$(
            preload=$all
            while IFS= read -r file; do
                LC_ALL=C LD_TRACE_LOADED_OBJECTS=1 LD_WARN=yes LD_PRELOAD="$preload" \
                    LD_LIBRARY_PATH="$added$RECOMPILERR_PACKAGE/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" \
                    "$loader" "$RECOMPILERR_PACKAGE/$file" 2>&1 </dev/null || :
                preload=
            done <"$here/programs.txt"
        )
        found=
        for folder in "$here"/*/; do
            folder=${folder%/}
            library=${folder##*/}
            case "$added" in *"/$library:"*) continue ;; esac
            case "$report" in
                *"$tab$library => not found"* | *"/$library: version "* | *"'$library' from LD_PRELOAD cannot"*)
                    added="$added$folder:"
                    found=yes
                    ;;
            esac
        done
        [ -n "$found" ] || break
    done
    printf '%s' "$added"
)

recompilerr_added=$(recompilerr_libraries) || recompilerr_added=
if [ -n "$recompilerr_added" ]; then
    # Without a previous value, a ":" at the end would add the current folder
    LD_LIBRARY_PATH="${recompilerr_added%:}${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    export LD_LIBRARY_PATH
fi
unset recompilerr_added
