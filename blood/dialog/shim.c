#define _GNU_SOURCE
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#ifndef __linux__
int s2g_dialog_open(const char *title, int wanted, uint64_t turn, uint8_t *out, size_t size) {
    (void)title, (void)wanted, (void)turn, (void)out, (void)size;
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
    int (*begin)(sd_bus_message *, char, const char *);
    int (*end)(sd_bus_message *);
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
        {"sd_bus_message_open_container", &bus.begin},
        {"sd_bus_message_close_container", &bus.end},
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
    uint8_t *out;
    size_t size, used;
};

enum { FILM, SUBTITLE, VIDEOS, VIDEO, FOLDER };

static int hex(char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return -1;
}

static void add_path(struct answer *a, const char *uri) {
    if (strncmp(uri, "file://", 7) != 0) return;
    size_t used = a->used;
    for (const char *p = uri + 7; *p; p++) {
        if (used + 1 >= a->size) return;
        int high = *p == '%' ? hex(p[1]) : -1;
        int low = high >= 0 ? hex(p[2]) : -1;
        a->out[used++] = low >= 0 ? (uint8_t)(high << 4 | low) : (uint8_t)*p;
        if (low >= 0) p += 2;
    }
    a->out[used++] = 0;
    a->used = used;
}

static int read_uris(sd_bus_message *m, struct answer *a) {
    const char *uri = NULL;
    if (bus.enter(m, 'v', "as") < 0 || bus.enter(m, 'a', "s") < 0) return -1;
    while (bus.read(m, "s", &uri) > 0) add_path(a, uri);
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

static int describe(sd_bus_message *m, const char *title, int wanted, const char *token) {
    const char *subtitles[] = {"*.srt", "*.vtt", "*.SRT", "*.VTT"};
    const char *videos[] = {"*.mkv", "*.mp4", "*.avi", "*.mov", "*.webm", "*.m4v", "*.mpeg", "*.mpg", "*.ts", "*.m2ts", "*.wmv", "*.flv",
                            "*.MKV", "*.MP4", "*.AVI", "*.MOV", "*.WEBM", "*.M4V", "*.MPEG", "*.MPG", "*.TS", "*.M2TS", "*.WMV", "*.FLV"};
    bool texts = wanted == SUBTITLE, filtered = texts || wanted == VIDEOS || wanted == VIDEO;
    if (bus.append(m, "ss", "", title) < 0 || bus.begin(m, 'a', "{sv}") < 0) return -1;
    if (bus.append(m, "{sv}", "handle_token", "s", token) < 0) return -1;
    if (wanted == VIDEOS && bus.append(m, "{sv}", "multiple", "b", 1) < 0) return -1;
    if (wanted == FOLDER && bus.append(m, "{sv}", "directory", "b", 1) < 0) return -1;
    if (filtered) {
        const char **patterns = texts ? subtitles : videos;
        size_t count = texts ? sizeof subtitles / sizeof *subtitles : sizeof videos / sizeof *videos;
        if (bus.begin(m, 'e', "sv") < 0 || bus.append(m, "s", "filters") < 0 || bus.begin(m, 'v', "a(sa(us))") < 0) return -1;
        if (bus.begin(m, 'a', "(sa(us))") < 0 || bus.begin(m, 'r', "sa(us)") < 0) return -1;
        if (bus.append(m, "s", texts ? "SRT / WebVTT" : "Video") < 0 || bus.begin(m, 'a', "(us)") < 0) return -1;
        for (size_t i = 0; i < count; i++) if (bus.append(m, "(us)", 0, patterns[i]) < 0) return -1;
        for (int i = 0; i < 5; i++) if (bus.end(m) < 0) return -1;
    }
    return bus.end(m);
}

static int ask(sd_bus *b, const char *title, int wanted, struct answer *a) {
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
    int made = describe(m, title, wanted, token);
    int sent = made < 0 ? made : bus.call(b, m, 0, &error, &reply);
    bus.error_free(&error);
    bus.unref(m);
    bus.unref(reply);
    return sent < 0 ? -1 : 0;
}

int s2g_dialog_open(const char *title, int wanted, uint64_t turn, uint8_t *out, size_t size) {
    sd_bus *b = NULL;
    if (!load_bus() || bus.open(&b) < 0) return -1;
    struct answer a = {.out = out, .size = size};
    int result = ask(b, title, wanted, &a);
    while (result == 0 && !a.done && atomic_load(&cancelled) < turn) {
        int moved = bus.process(b, NULL);
        if (moved < 0) result = -1;
        if (moved == 0) bus.wait(b, 100000);
    }
    bus.close(b);
    return result < 0 ? -1 : (int)a.used;
}
#endif
