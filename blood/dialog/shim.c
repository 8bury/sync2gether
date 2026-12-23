#define _GNU_SOURCE
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#ifndef __linux__
int s2g_dialog_open(const char *title, int subtitles, uint64_t turn, uint8_t *out, size_t size) {
    (void)title, (void)subtitles, (void)turn, (void)out, (void)size;
    return -1;
}
void s2g_dialog_cancel(uint64_t turn) { (void)turn; }
#else
#include <dlfcn.h>
#include <stdatomic.h>
#include <threads.h>
#include <time.h>

typedef struct sd_bus sd_bus;
typedef struct sd_bus_message sd_bus_message;
typedef struct sd_bus_slot sd_bus_slot;
typedef struct { const char *name, *message; int need_free; } sd_bus_error;
typedef int (*handler)(sd_bus_message *, void *, sd_bus_error *);

static struct {
    int (*open)(sd_bus **);
    sd_bus *(*close)(sd_bus *);
    int (*name)(sd_bus *, const char **);
    int (*match)(sd_bus *, sd_bus_slot **, const char *, const char *, const char *, const char *, handler, void *);
    int (*create)(sd_bus *, sd_bus_message **, const char *, const char *, const char *, const char *);
    int (*append)(sd_bus_message *, const char *, ...);
    int (*call)(sd_bus *, sd_bus_message *, uint64_t, sd_bus_error *, sd_bus_message **);
    int (*read)(sd_bus_message *, const char *, ...);
    int (*enter)(sd_bus_message *, char, const char *);
    int (*leave)(sd_bus_message *);
    int (*skip)(sd_bus_message *, const char *);
    sd_bus_message *(*unref)(sd_bus_message *);
    int (*process)(sd_bus *, sd_bus_message **);
    int (*wait)(sd_bus *, uint64_t);
    void (*error_free)(sd_bus_error *);
} bus;

static bool bus_ready;

static void load_symbols(void) {
    void *library = dlopen("libsystemd.so.0", RTLD_NOW | RTLD_LOCAL);
    if (!library) return;
    struct { const char *name; void *slot; } symbols[] = {
        {"sd_bus_open_user", &bus.open},
        {"sd_bus_flush_close_unref", &bus.close},
        {"sd_bus_get_unique_name", &bus.name},
        {"sd_bus_match_signal", &bus.match},
        {"sd_bus_message_new_method_call", &bus.create},
        {"sd_bus_message_append", &bus.append},
        {"sd_bus_call", &bus.call},
        {"sd_bus_message_read", &bus.read},
        {"sd_bus_message_enter_container", &bus.enter},
        {"sd_bus_message_exit_container", &bus.leave},
        {"sd_bus_message_skip", &bus.skip},
        {"sd_bus_message_unref", &bus.unref},
        {"sd_bus_process", &bus.process},
        {"sd_bus_wait", &bus.wait},
        {"sd_bus_error_free", &bus.error_free},
    };
    for (size_t i = 0; i < sizeof symbols / sizeof *symbols; i++) {
        void *found = dlsym(library, symbols[i].name);
        if (!found) return;
        memcpy(symbols[i].slot, &found, sizeof found);
    }
    bus_ready = true;
}

static bool load_bus(void) {
    static once_flag once = ONCE_FLAG_INIT;
    call_once(&once, load_symbols);
    return bus_ready;
}

struct answer {
    bool done;
    char uri[8192];
};

static int read_uris(sd_bus_message *m, struct answer *a) {
    const char *uri = NULL;
    if (bus.enter(m, 'v', "as") < 0 || bus.enter(m, 'a', "s") < 0) return -1;
    if (bus.read(m, "s", &uri) > 0 && strlen(uri) < sizeof a->uri) strcpy(a->uri, uri);
    while (bus.read(m, "s", &uri) > 0) {}
    return bus.leave(m) < 0 || bus.leave(m) < 0 ? -1 : 0;
}

static int responded(sd_bus_message *m, void *data, sd_bus_error *error) {
    (void)error;
    struct answer *a = data;
    uint32_t outcome = 2;
    a->done = true;
    if (bus.read(m, "u", &outcome) < 0 || outcome != 0 || bus.enter(m, 'a', "{sv}") < 0) return 0;
    while (bus.enter(m, 'e', "sv") > 0) {
        const char *key = NULL;
        if (bus.read(m, "s", &key) < 0) return 0;
        int moved = strcmp(key, "uris") == 0 ? read_uris(m, a) : bus.skip(m, "v");
        if (moved < 0 || bus.leave(m) < 0) return 0;
    }
    return 0;
}

static _Atomic uint64_t cancelled;

void s2g_dialog_cancel(uint64_t turn) { atomic_store(&cancelled, turn); }

static int hex(char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return -1;
}

static int path_of(const char *uri, uint8_t *out, size_t size) {
    if (strncmp(uri, "file://", 7) != 0) return 0;
    size_t used = 0;
    for (const char *p = uri + 7; *p; p++) {
        if (used + 1 >= size) return 0;
        int high = *p == '%' ? hex(p[1]) : -1;
        int low = high >= 0 ? hex(p[2]) : -1;
        if (low >= 0) {
            out[used++] = (uint8_t)(high << 4 | low);
            p += 2;
        } else {
            out[used++] = (uint8_t)*p;
        }
    }
    return (int)used;
}

static int ask(sd_bus *b, const char *title, int subtitles, struct answer *a) {
    char token[64], path[512], sender[256];
    const char *name = NULL;
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    snprintf(token, sizeof token, "sync2gether%lld%ld", (long long)now.tv_sec, now.tv_nsec);
    if (bus.name(b, &name) < 0) return -1;
    snprintf(sender, sizeof sender, "%s", name + 1);
    for (char *c = sender; *c; c++) if (*c == '.') *c = '_';
    snprintf(path, sizeof path, "/org/freedesktop/portal/desktop/request/%s/%s", sender, token);
    if (bus.match(b, NULL, "org.freedesktop.portal.Desktop", path, "org.freedesktop.portal.Request", "Response", responded, a) < 0) return -1;
    sd_bus_message *m = NULL, *reply = NULL;
    sd_bus_error error = {0};
    if (bus.create(b, &m, "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", "org.freedesktop.portal.FileChooser", "OpenFile") < 0) return -1;
    int made = subtitles
        ? bus.append(m, "ssa{sv}", "", title, 2, "handle_token", "s", token, "filters", "a(sa(us))", 1, "SRT / WebVTT", 2, 0, "*.srt", 0, "*.vtt")
        : bus.append(m, "ssa{sv}", "", title, 1, "handle_token", "s", token);
    int sent = made < 0 ? made : bus.call(b, m, 0, &error, &reply);
    bus.error_free(&error);
    bus.unref(m);
    bus.unref(reply);
    return sent < 0 ? -1 : 0;
}

int s2g_dialog_open(const char *title, int subtitles, uint64_t turn, uint8_t *out, size_t size) {
    sd_bus *b = NULL;
    if (!load_bus() || bus.open(&b) < 0) return -1;
    struct answer a = {0};
    int result = ask(b, title, subtitles, &a);
    while (result == 0 && !a.done && atomic_load(&cancelled) < turn) {
        int moved = bus.process(b, NULL);
        if (moved < 0) result = -1;
        if (moved == 0) bus.wait(b, 100000);
    }
    bus.close(b);
    return result < 0 ? -1 : path_of(a.uri, out, size);
}
#endif
