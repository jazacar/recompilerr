# Uses the toolchains as a real project does
all:
	cargo --version && x86_64-w64-mingw32-gcc --version && opencode --version
	printf 'int main(void) { return 0; }\n' > "$$TMPDIR/game.c"
	cc -g3 -static -o "$$RECOMPILERR_OUT_DIR/game" "$$TMPDIR/game.c"
	test ! -e "$$RECOMPILERR_CACHE_DIR/used" || echo PROBE-CACHE-KEPT
	touch "$$RECOMPILERR_CACHE_DIR/used"
