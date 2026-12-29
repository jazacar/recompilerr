# Uses the toolchains as a real project does
all:
	cargo --version && x86_64-w64-mingw32-gcc --version && opencode --version
	printf 'int main(void) { return 0; }\n' > "$$TMPDIR/game.c"
	cc -g3 -static -o "$$RECOMPILERR_OUT_DIR/game" "$$TMPDIR/game.c"
	test ! -e "$$RECOMPILERR_CACHE_DIR/used" || echo PROBE-CACHE-KEPT
	touch "$$RECOMPILERR_CACHE_DIR/used"
	glslc -c shaders/shadow.vert -o "$$TMPDIR/shadow.spv" && spirv-val "$$TMPDIR/shadow.spv"
	cmake -S shaders -B "$$TMPDIR/shaders" -G Ninja && cmake --build "$$TMPDIR/shaders"
	"$$TMPDIR/shaders/static_shaderc" shaders/shadow.vert && "$$TMPDIR/shaders/shared_shaderc" shaders/shadow.vert
	sh start/check.sh
