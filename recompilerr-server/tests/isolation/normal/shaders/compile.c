/* Compiles a shader while it runs, as many games do. */
#include <shaderc/shaderc.h>
#include <stdio.h>
#include <vulkan/vulkan.h>

int main(int argc, char **argv) {
    static char source[4096];
    FILE *file = fopen(argc > 1 ? argv[1] : "shadow.vert", "rb");
    if (!file) return 2;
    size_t size = fread(source, 1, sizeof source, file);
    fclose(file);
    uint32_t version = 0;
    vkEnumerateInstanceVersion(&version);
    shaderc_compiler_t compiler = shaderc_compiler_initialize();
    shaderc_compilation_result_t result = shaderc_compile_into_spv(
        compiler, source, size, shaderc_glsl_vertex_shader, "vs", "main", NULL);
    int failed = shaderc_result_get_compilation_status(result) != shaderc_compilation_status_success;
    printf("Vulkan loader 1.%u: %s\n", VK_API_VERSION_MINOR(version),
           failed ? shaderc_result_get_error_message(result) : "PROBE-SHADER-COMPILED");
    return failed;
}
