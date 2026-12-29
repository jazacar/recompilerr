cmake_minimum_required(VERSION 3.22)
project(shaders C CXX)

find_package(Vulkan 1.4 REQUIRED COMPONENTS glslc glslangValidator shaderc_combined SPIRV-Tools)
find_package(glslang CONFIG REQUIRED)
find_package(SPIRV-Tools-opt CONFIG REQUIRED)
find_package(PkgConfig REQUIRED)
pkg_check_modules(SHADERC REQUIRED IMPORTED_TARGET shaderc)

# The two usual ways to link shaderc
add_executable(static_shaderc compile.c)
target_link_libraries(static_shaderc Vulkan::Vulkan Vulkan::shaderc_combined)
set_target_properties(static_shaderc PROPERTIES LINKER_LANGUAGE CXX)
add_executable(shared_shaderc compile.c)
target_link_libraries(shared_shaderc Vulkan::Vulkan PkgConfig::SHADERC)
