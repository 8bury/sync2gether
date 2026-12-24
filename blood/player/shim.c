#define _GNU_SOURCE
#include "card.h"
#include <limits.h>
#include <mpv/client.h>
#include <mpv/render.h>
#include <mpv/render_gl.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#ifdef _WIN32
#include <windows.h>
#define OPEN(path) ((void *)LoadLibraryA(path))
#define FIND(library, name) ((void *)GetProcAddress((HMODULE)(library), name))
#else
#include <dlfcn.h>
#include <pthread.h>
#include <unistd.h>
#define OPEN(path) dlopen(path, RTLD_NOW | RTLD_LOCAL)
#define FIND(library, name) dlsym(library, name)
#endif

#define AHEAD_NS 250000000LL

enum fault { MISSING = 1, INCOMPATIBLE, START, CONFIG, INIT, RENDERER };

static struct {
    typeof(&mpv_create) create;
    typeof(&mpv_initialize) initialize;
    typeof(&mpv_terminate_destroy) destroy;
    typeof(&mpv_set_option_string) option;
    typeof(&mpv_command) command;
    typeof(&mpv_get_property) get;
    typeof(&mpv_free) release;
    typeof(&mpv_wait_event) wait;
    typeof(&mpv_render_context_create) render_create;
    typeof(&mpv_render_context_render) render;
    typeof(&mpv_render_context_update) update;
    typeof(&mpv_render_context_get_info) info;
    typeof(&mpv_render_context_set_update_callback) callback;
    typeof(&mpv_render_context_free) render_free;
    typeof(&mpv_get_time_ns) time_ns;
} api;

static void *beside_program(const char *name) {
    char path[PATH_MAX + 64] = {0};
#ifdef __linux__
    ssize_t size = readlink("/proc/self/exe", path, PATH_MAX);
    if (size <= 0) return NULL;
    char *slash = strrchr(path, '/');
    if (!slash) return NULL;
    snprintf(slash + 1, sizeof path - (size_t)(slash + 1 - path), "%s", name);
#else
    snprintf(path, sizeof path, "@executable_path/%s", name);
#endif
    return OPEN(path);
}

static void *open_library(void) {
    const char *custom = getenv("SYNC2GETHER_LIBMPV");
    void *library = custom && *custom ? OPEN(custom) : NULL;
#if defined(__APPLE__)
    const char *beside[] = {"../Frameworks/libmpv.2.dylib", "../Frameworks/libmpv.dylib", "libmpv.2.dylib"};
    const char *names[] = {"libmpv.2.dylib", "libmpv.dylib", "/opt/homebrew/lib/libmpv.2.dylib", "/usr/local/lib/libmpv.2.dylib"};
#elif defined(_WIN32)
    const char *beside[] = {"libmpv-2.dll"};
    const char *names[] = {"libmpv-2.dll", "mpv-2.dll", "libmpv.dll"};
#else
    const char *beside[] = {"libmpv.so.2", "../lib/libmpv.so.2"};
    const char *names[] = {"libmpv.so.2", "libmpv.so"};
#endif
    for (size_t i = 0; !library && i < sizeof beside / sizeof *beside; i++) library = beside_program(beside[i]);
    for (size_t i = 0; !library && i < sizeof names / sizeof *names; i++) library = OPEN(names[i]);
    return library;
}

static int load_api(void) {
    void *library = open_library();
    if (!library) return MISSING;
    struct { const char *name; void *slot; } symbols[] = {
        {"mpv_create", &api.create},
        {"mpv_initialize", &api.initialize},
        {"mpv_terminate_destroy", &api.destroy},
        {"mpv_set_option_string", &api.option},
        {"mpv_command", &api.command},
        {"mpv_get_property", &api.get},
        {"mpv_free", &api.release},
        {"mpv_wait_event", &api.wait},
        {"mpv_render_context_create", &api.render_create},
        {"mpv_render_context_render", &api.render},
        {"mpv_render_context_update", &api.update},
        {"mpv_render_context_get_info", &api.info},
        {"mpv_render_context_set_update_callback", &api.callback},
        {"mpv_render_context_free", &api.render_free},
        {"mpv_get_time_ns", &api.time_ns},
    };
    for (size_t i = 0; i < sizeof symbols / sizeof *symbols; i++) {
        void *found = FIND(library, symbols[i].name);
        if (!found) return INCOMPATIBLE;
        memcpy(symbols[i].slot, &found, sizeof found);
    }
    return 0;
}

struct player {
    mpv_handle *mpv;
    mpv_render_context *render;
    struct card *card;
    bool entered;
    atomic_bool changed;
#ifdef _WIN32
    CRITICAL_SECTION lock;
    CONDITION_VARIABLE cond;
#else
    pthread_mutex_t lock;
    pthread_cond_t cond;
#endif
};

static int64_t monotonic_ns(void) {
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    return (int64_t)now.tv_sec * 1000000000LL + (int64_t)now.tv_nsec;
}

static void gate_init(struct player *p) {
#ifdef _WIN32
    InitializeCriticalSection(&p->lock);
    InitializeConditionVariable(&p->cond);
#else
    pthread_mutex_init(&p->lock, NULL);
    pthread_cond_init(&p->cond, NULL);
#endif
}

static void gate_drop(struct player *p) {
#ifdef _WIN32
    DeleteCriticalSection(&p->lock);
#else
    pthread_cond_destroy(&p->cond);
    pthread_mutex_destroy(&p->lock);
#endif
}

static void gate_open(struct player *p) {
#ifdef _WIN32
    EnterCriticalSection(&p->lock);
    atomic_store(&p->changed, true);
    WakeAllConditionVariable(&p->cond);
    LeaveCriticalSection(&p->lock);
#else
    pthread_mutex_lock(&p->lock);
    atomic_store(&p->changed, true);
    pthread_cond_broadcast(&p->cond);
    pthread_mutex_unlock(&p->lock);
#endif
}

static bool gate_wait(struct player *p, uint64_t timeout_ns) {
    if (timeout_ns == 0 || atomic_load(&p->changed)) return atomic_load(&p->changed);
#ifdef _WIN32
    DWORD ms = timeout_ns > 2000000000ull ? 2000000000u : (DWORD)((timeout_ns + 999999ull) / 1000000ull);
    EnterCriticalSection(&p->lock);
    if (!atomic_load(&p->changed)) SleepConditionVariableCS(&p->cond, &p->lock, ms);
    LeaveCriticalSection(&p->lock);
#else
    struct timespec until;
    clock_gettime(CLOCK_REALTIME, &until);
    until.tv_sec += (time_t)(timeout_ns / 1000000000ull);
    until.tv_nsec += (long)(timeout_ns % 1000000000ull);
    if (until.tv_nsec >= 1000000000L) {
        until.tv_sec += 1;
        until.tv_nsec -= 1000000000L;
    }
    pthread_mutex_lock(&p->lock);
    while (!atomic_load(&p->changed)) {
        if (pthread_cond_timedwait(&p->cond, &p->lock, &until) != 0) break;
    }
    pthread_mutex_unlock(&p->lock);
#endif
    return atomic_load(&p->changed);
}

static void wake(void *data) {
    gate_open((struct player *)data);
}

static int prepare_card(struct player *p) {
    int advanced = 1;
    mpv_opengl_init_params start = {card_find, p->card};
    mpv_opengl_drm_params_v2 device = {.fd = -1, .render_fd = card_device(p->card)};
    mpv_render_param params[] = {
        {MPV_RENDER_PARAM_API_TYPE, MPV_RENDER_API_TYPE_OPENGL},
        {MPV_RENDER_PARAM_OPENGL_INIT_PARAMS, &start},
        {MPV_RENDER_PARAM_ADVANCED_CONTROL, &advanced},
        {device.render_fd >= 0 ? MPV_RENDER_PARAM_DRM_DISPLAY_V2 : MPV_RENDER_PARAM_INVALID, &device},
        {0},
    };
    return api.render_create(&p->render, p->mpv, params);
}

static int prepare_software(struct player *p) {
    int advanced = 1;
    mpv_render_param params[] = {
        {MPV_RENDER_PARAM_API_TYPE, MPV_RENDER_API_TYPE_SW},
        {MPV_RENDER_PARAM_ADVANCED_CONTROL, &advanced},
        {0},
    };
    return api.render_create(&p->render, p->mpv, params);
}

static int prepare_render(struct player *p) {
    p->card = card_open();
    if (p->card && prepare_card(p) >= 0) {
        card_leave(p->card);
        return 0;
    }
    if (p->card) card_close(p->card);
    p->card = NULL;
    p->render = NULL;
    return prepare_software(p);
}

static void enter(struct player *p) {
    if (p->card && !p->entered) p->entered = card_enter(p->card);
}

static int configure(struct player *p, const char *hwdec) {
    const char *options[][2] = {
        {"vo", "libmpv"},
        {"config", "no"},
        {"terminal", "no"},
        {"input-default-bindings", "no"},
        {"input-vo-keyboard", "no"},
        {"keep-open", "yes"},
        {"pause", "yes"},
        {"hwdec", hwdec},
        {"video-timing-offset", "0.05"},
        {"network-timeout", "0"},
    };
    const char *scripts[] = {
        "load-scripts", "osc", "ytdl", "load-stats-overlay", "load-osd-console", "load-console",
        "load-auto-profiles", "load-select", "load-commands", "load-context-menu", "load-positioning",
    };
    for (size_t i = 0; i < sizeof options / sizeof *options; i++)
        if (api.option(p->mpv, options[i][0], options[i][1]) < 0) return CONFIG;
    for (size_t i = 0; i < sizeof scripts / sizeof *scripts; i++) api.option(p->mpv, scripts[i], "no");
    api.option(p->mpv, "deinterlace", "auto");
    const char *output = getenv("SYNC2GETHER_AUDIO_OUTPUT");
    if (output && *output) api.option(p->mpv, "ao", output);
    if (api.initialize(p->mpv) < 0) return INIT;
    if (prepare_render(p) < 0) return RENDERER;
    api.callback(p->render, wake, p);
    return 0;
}

uint64_t s2g_mpv_open(const char *hwdec, int *fault, size_t size) {
    if (size < 1) return 0;
    *fault = load_api();
    if (*fault) return 0;
    struct player *p = calloc(1, sizeof *p);
    if (p) p->mpv = api.create();
    if (!p || !p->mpv) {
        free(p);
        *fault = START;
        return 0;
    }
    atomic_init(&p->changed, true);
    gate_init(p);
    *fault = configure(p, hwdec);
    if (*fault) {
        api.destroy(p->mpv);
        gate_drop(p);
        free(p);
        return 0;
    }
    return (uint64_t)(uintptr_t)p;
}

static struct player *player(uint64_t raw) { return (struct player *)(uintptr_t)raw; }

void s2g_mpv_close_render(uint64_t raw) {
    struct player *p = player(raw);
    if (!p->render) return;
    enter(p);
    api.callback(p->render, NULL, NULL);
    api.render_free(p->render);
    p->render = NULL;
    if (p->card) card_close(p->card);
    p->card = NULL;
}

int s2g_mpv_on_card(uint64_t raw) { return player(raw)->card != NULL; }

void s2g_mpv_close(uint64_t raw) {
    s2g_mpv_close_render(raw);
    struct player *p = player(raw);
    api.destroy(p->mpv);
    gate_drop(p);
    free(p);
}

int s2g_mpv_command(uint64_t raw, const char *a, const char *b, const char *c, const char *d) {
    const char *arguments[] = {a, *b ? b : NULL, *c ? c : NULL, *d ? d : NULL, NULL};
    return api.command(player(raw)->mpv, arguments);
}

double s2g_mpv_number(uint64_t raw, const char *name) {
    double value = 0;
    if (api.get(player(raw)->mpv, name, MPV_FORMAT_DOUBLE, &value) < 0) return 0;
    return value > 0 && value < 1e300 ? value : 0;
}

int s2g_mpv_flag(uint64_t raw, const char *name) {
    int value = 0;
    if (api.get(player(raw)->mpv, name, MPV_FORMAT_FLAG, &value) < 0) return 0;
    return value;
}

size_t s2g_mpv_text(uint64_t raw, const char *name, uint8_t *out, size_t size) {
    char *value = NULL;
    if (api.get(player(raw)->mpv, name, MPV_FORMAT_STRING, &value) < 0 || !value) return 0;
    size_t length = strlen(value);
    if (length > size) length = 0;
    memcpy(out, value, length);
    api.release(value);
    return length;
}

int s2g_mpv_event(uint64_t raw) {
    const mpv_event *event = api.wait(player(raw)->mpv, 0);
    if (event->event_id == MPV_EVENT_END_FILE && event->data) {
        const mpv_event_end_file *end = event->data;
        if (end->error >= 0) return 1000;
    }
    return event->event_id;
}

int s2g_mpv_has_frame(uint64_t raw) {
    struct player *p = player(raw);
    if (!atomic_exchange(&p->changed, false)) return 0;
    enter(p);
    return (api.update(p->render) & MPV_RENDER_UPDATE_FRAME) != 0;
}

int s2g_mpv_wait(uint64_t raw, uint64_t timeout_ns) { return gate_wait(player(raw), timeout_ns) ? 1 : 0; }

void s2g_mpv_nudge(uint64_t raw) { gate_open(player(raw)); }

int64_t s2g_mpv_frame_due(uint64_t raw) {
    struct player *p = player(raw);
    if (!atomic_exchange(&p->changed, false)) return -1;
    enter(p);
    if (!(api.update(p->render) & MPV_RENDER_UPDATE_FRAME)) return -1;
    mpv_render_frame_info info = {0};
    mpv_render_param param = {MPV_RENDER_PARAM_NEXT_FRAME_INFO, &info};
    if (api.info(p->render, param) < 0) return 0;
    if (!(info.flags & MPV_RENDER_FRAME_INFO_PRESENT) || info.target_time <= 0) return 0;
    int64_t now = api.time_ns(p->mpv);
    int64_t ahead = info.target_time - now;
    if (ahead > AHEAD_NS || ahead < -AHEAD_NS) ahead = info.target_time * 1000 - now;
    if (ahead > AHEAD_NS) return 0;
    return monotonic_ns() + ahead;
}

static int draw_on_card(struct player *p, uint8_t *pixels, int width, int height) {
    enter(p);
    int no_wait = 0;
    mpv_opengl_fbo canvas = {(int)card_canvas(p->card, width, height), width, height, 0};
    if (!canvas.fbo) return -1;
    mpv_render_param params[] = {
        {MPV_RENDER_PARAM_OPENGL_FBO, &canvas},
        {MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME, &no_wait},
        {0},
    };
    int result = api.render(p->render, params);
    return card_read(p->card, pixels) ? result : -1;
}

int s2g_mpv_draw(uint64_t raw, uint8_t *pixels, size_t size, int width, int height) {
    if (width < 1 || height < 1 || (size_t)width * (size_t)height * 4 > size) return -1;
    if (player(raw)->card) return draw_on_card(player(raw), pixels, width, height);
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
    int result = api.render(player(raw)->render, params);
    for (size_t i = 3; i < (size_t)width * (size_t)height * 4; i += 4) pixels[i] = 255;
    return result;
}
