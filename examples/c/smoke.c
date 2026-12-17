/* C ABI smoke test: drives Phoenix through the callbacks and captures a PPM. */
#include <stdio.h>
#include <string.h>

#include "phoenix.h"

typedef struct SmokeState {
    int updates;
    int draws;
} SmokeState;

static void on_update(void* user_data, const PhxFrameInfo* info) {
    SmokeState* state = (SmokeState*)user_data;
    state->updates++;
    printf("frame %llu (dt=%.4f s, elapsed=%.4f s)\n",
           (unsigned long long)info->frame, info->delta_seconds, info->elapsed_seconds);
}

static void on_draw(void* user_data, PhxDrawList* dl) {
    SmokeState* state = (SmokeState*)user_data;
    state->draws++;
    phx_draw_rect(dl, 0.0f, 0.0f, 320.0f, 180.0f, 0.063f, 0.094f, 0.125f, 1.0f);
    phx_draw_rect(dl, 40.0f + 30.0f * (float)state->draws, 60.0f, 40.0f, 40.0f,
                  1.0f, 0.478f, 0.102f, 1.0f);
    phx_draw_rect(dl, 20.0f, 20.0f, 20.0f, 20.0f, 0.2f, 0.8f, 0.4f, 1.0f);
    phx_draw_line(dl, 10.0f, 160.0f, 310.0f, 160.0f, 2.0f, 1.0f, 1.0f, 1.0f, 1.0f);
}

int main(int argc, char** argv) {
    const char* out_path = argc > 1 ? argv[1] : "target/phoenix-c-smoke.ppm";
    printf("phoenix %s\n", phx_version());

    SmokeState state = {0, 0};
    PhxHostConfig config;
    memset(&config, 0, sizeof(config));
    config.app_name = "phoenix-c-smoke";
    config.logical_width = 320.0f;
    config.logical_height = 180.0f;
    config.max_frames = 3;
    config.update = on_update;
    config.draw = on_draw;
    config.user_data = &state;

    PhxHost* host = phx_host_create(&config);
    if (!host) {
        fprintf(stderr, "failed to create host\n");
        return 1;
    }

    int32_t status = phx_host_run(host);
    printf("status=%d frames=%llu running=%d updates=%d draws=%d\n",
           status, (unsigned long long)phx_host_frame(host),
           phx_host_is_running(host), state.updates, state.draws);

    if (status == PHX_OK) {
        status = phx_host_capture_ppm(host, out_path);
        if (status != PHX_OK) {
            fprintf(stderr, "capture failed: %d\n", status);
        }
    }

    phx_host_destroy(host);
    return status == PHX_OK ? 0 : 1;
}
