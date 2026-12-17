/*
 * Phoenix Engine — stable C ABI (libphoenix_ffi).
 *
 * Platform shells (console SDK entry points, Android JNI glue, tools) drive
 * the engine through this header. All functions are panic-safe and validate
 * their arguments. The host runs the headless backend in this skeleton; the
 * same callbacks will be used by windowed/console backends.
 */
#ifndef PHOENIX_H
#define PHOENIX_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define PHX_OK                   0
#define PHX_ERR_INVALID_ARGUMENT (-1)
#define PHX_ERR_PANIC            (-2)
#define PHX_ERR_BACKEND          (-3)
#define PHX_ERR_IO               (-4)

typedef struct PhxHost PhxHost;
typedef struct PhxDrawList PhxDrawList;

typedef struct PhxFrameInfo {
    uint64_t frame;
    float delta_seconds;
    float elapsed_seconds;
} PhxFrameInfo;

typedef void (*PhxUpdateFn)(void* user_data, const PhxFrameInfo* info);
typedef void (*PhxDrawFn)(void* user_data, PhxDrawList* draw_list);

typedef struct PhxHostConfig {
    const char* app_name;       /* NULL or NUL-terminated UTF-8 */
    float logical_width;        /* <= 0 or non-finite -> 320 */
    float logical_height;       /* <= 0 or non-finite -> 180 */
    uint64_t max_frames;        /* 0 = unlimited */
    uint64_t arena_bytes;       /* 0 = default (4 MiB) */
    PhxUpdateFn update;         /* may be NULL */
    PhxDrawFn draw;             /* may be NULL */
    void* user_data;            /* passed back to callbacks */
} PhxHostConfig;

/* Returns the engine version as a static NUL-terminated string. */
const char* phx_version(void);

/* Creates a host. Returns NULL on failure. */
PhxHost* phx_host_create(const PhxHostConfig* config);

/* Destroys a host. Passing NULL is a no-op. */
void phx_host_destroy(PhxHost* host);

/* Runs frames until quit or max_frames. Returns a PHX_* status. */
int32_t phx_host_run(PhxHost* host);

/* Runs one frame with an explicit delta (seconds >= 0). Returns a PHX_* status. */
int32_t phx_host_step(PhxHost* host, float delta_seconds);

/* Returns 1 while running, 0 otherwise. */
int32_t phx_host_is_running(const PhxHost* host);

/* Returns the number of completed frames. */
uint64_t phx_host_frame(const PhxHost* host);

/* Writes the last captured frame as a binary PPM (P6) image. */
int32_t phx_host_capture_ppm(PhxHost* host, const char* path);

/*
 * Draw calls — only valid inside the draw callback, with the draw_list
 * pointer received by it. Colours are straight-alpha RGBA in 0..1 and
 * coordinates are logical pixels.
 */
void phx_draw_rect(PhxDrawList* draw_list, float x, float y, float w, float h,
                   float r, float g, float b, float a);
void phx_draw_line(PhxDrawList* draw_list, float ax, float ay, float bx, float by,
                   float width, float r, float g, float b, float a);

#ifdef __cplusplus
}
#endif

#endif /* PHOENIX_H */
