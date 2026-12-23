#include <mpv/client.h>
#include <mpv/render.h>
#include <stdint.h>
#include <stdlib.h>

struct player {
    mpv_handle *mpv;
    mpv_render_context *render;
};

struct player *s2g_mpv_open(const char *hwdec) {
    struct player *p = calloc(1, sizeof *p);
    if (!p) return NULL;
    p->mpv = mpv_create();
    if (!p->mpv) {
        free(p);
        return NULL;
    }
    const char *options[][2] = {
        {"vo", "libmpv"},      {"config", "no"},     {"terminal", "no"}, {"input-default-bindings", "no"},
        {"input-vo-keyboard", "no"}, {"keep-open", "yes"}, {"pause", "yes"},   {"hwdec", hwdec},
        {"video-timing-offset", "0"},
    };
    for (size_t i = 0; i < sizeof options / sizeof *options; i++) mpv_set_option_string(p->mpv, options[i][0], options[i][1]);
    int advanced = 0;
    mpv_render_param params[] = {
        {MPV_RENDER_PARAM_API_TYPE, MPV_RENDER_API_TYPE_SW},
        {MPV_RENDER_PARAM_ADVANCED_CONTROL, &advanced},
        {0},
    };
    if (mpv_initialize(p->mpv) < 0 || mpv_render_context_create(&p->render, p->mpv, params) < 0) {
        mpv_terminate_destroy(p->mpv);
        free(p);
        return NULL;
    }
    return p;
}

void s2g_mpv_close(struct player *p) {
    mpv_render_context_free(p->render);
    mpv_terminate_destroy(p->mpv);
    free(p);
}

int s2g_mpv_load(struct player *p, const char *path) {
    return mpv_command(p->mpv, (const char *[]){"loadfile", path, NULL});
}

int s2g_mpv_set(struct player *p, const char *name, const char *value) {
    return mpv_set_property_string(p->mpv, name, value);
}

double s2g_mpv_number(struct player *p, const char *name) {
    double value = -1;
    if (mpv_get_property(p->mpv, name, MPV_FORMAT_DOUBLE, &value) < 0) return -1;
    return value;
}

int s2g_mpv_has_frame(struct player *p) {
    return (mpv_render_context_update(p->render) & MPV_RENDER_UPDATE_FRAME) != 0;
}

int s2g_mpv_draw(struct player *p, uint8_t *pixels, size_t size, int width, int height) {
    if (width < 1 || height < 1 || (size_t)width * height * 4 > size) return -1;
    size_t stride = (size_t)width * 4;
    int no_wait = 0;
    mpv_render_param params[] = {
        {MPV_RENDER_PARAM_SW_SIZE, (int[]){width, height}},
        {MPV_RENDER_PARAM_SW_FORMAT, "rgb0"},
        {MPV_RENDER_PARAM_SW_STRIDE, &stride},
        {MPV_RENDER_PARAM_SW_POINTER, pixels},
        {MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME, &no_wait},
        {0},
    };
    int result = mpv_render_context_render(p->render, params);
    for (size_t i = 3; i < (size_t)width * height * 4; i += 4) pixels[i] = 255;
    return result;
}
