# Loses a process for lack of memory, tries again with less and ends well
all:
	echo "PROBE-LIMIT $$RECOMPILERR_MEMORY_LIMIT_MB"
	python3 use_memory.py 1024 && exit 1; test $$? = 137 && python3 use_memory.py 32
	printf 'int main(void) { return 0; }\n' > "$$TMPDIR/game.c"
	cc -g3 -static -o "$$RECOMPILERR_OUT_DIR/game" "$$TMPDIR/game.c"
