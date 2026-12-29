/* Uses the Vulkan device, and draws a red window with a green square through OpenGL. Never ends. */
#include <SDL2/SDL.h>
#include <SDL2/SDL_opengl.h>
#include <stdio.h>
#include <string.h>
#include <vulkan/vulkan.h>

int main(void) {
    VkInstance vulkan;
    VkInstanceCreateInfo info = {.sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO};
    if (vkCreateInstance(&info, NULL, &vulkan)) return 3;
    uint32_t count = 1;
    VkPhysicalDevice device;
    vkEnumeratePhysicalDevices(vulkan, &count, &device);
    VkPhysicalDeviceProperties properties;
    if (!count) return 4;
    vkGetPhysicalDeviceProperties(device, &properties);
    if (SDL_Init(SDL_INIT_VIDEO | SDL_INIT_AUDIO)) { puts(SDL_GetError()); return 5; }
    SDL_Window *window = SDL_CreateWindow("probe", 0, 0, 640, 400, SDL_WINDOW_OPENGL);
    SDL_GLContext context = SDL_GL_CreateContext(window);
    if (!context) { puts(SDL_GetError()); return 6; }
    printf("PROBE-GAME-DRAWS with %s and %s\n", properties.deviceName, glGetString(GL_RENDERER));
    fflush(stdout);
    fclose(fopen("created-by-the-game", "w"));
    for (;;) {
        glDisable(GL_SCISSOR_TEST);
        glClearColor(1, 0, 0, 1);
        glClear(GL_COLOR_BUFFER_BIT);
        glEnable(GL_SCISSOR_TEST);
        glScissor(100, 100, 100, 100);
        glClearColor(0, 1, 0, 1);
        glClear(GL_COLOR_BUFFER_BIT);
        SDL_GL_SwapWindow(window);
        SDL_Delay(20);
    }
}
