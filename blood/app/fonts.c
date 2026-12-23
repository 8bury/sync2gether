#define _GNU_SOURCE
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>

static const unsigned char regular[] = {
#embed "../../assets/fonts/Geist-Regular.ttf"
};
static const unsigned char medium[] = {
#embed "../../assets/fonts/Geist-Medium.ttf"
};
static const unsigned char mono[] = {
#embed "../../assets/fonts/GeistMono-Regular.ttf"
};

static int open_file(char *path, size_t room) {
#ifdef __linux__
    int fd = memfd_create("sync2gether-font", MFD_CLOEXEC);
    if (fd >= 0) snprintf(path, room, "/proc/self/fd/%d", fd);
    return fd;
#else
    const char *dir = getenv("TMPDIR");
    snprintf(path, room, "%s/sync2gether-font-XXXXXX", dir && *dir ? dir : "/tmp");
    return mkstemp(path);
#endif
}

int32_t s2g_app_font(int32_t which, uint8_t *path, uint64_t room) {
    const unsigned char *data = which == 0 ? regular : which == 1 ? medium : mono;
    size_t size = which == 0 ? sizeof regular : which == 1 ? sizeof medium : sizeof mono;
    char name[1024];
    int fd = open_file(name, sizeof name);
    if (fd < 0) return 0;
    for (size_t at = 0; at < size;) {
        ssize_t n = write(fd, data + at, size - at);
        if (n <= 0) {
            close(fd);
            return 0;
        }
        at += (size_t)n;
    }
    size_t length = strlen(name);
    if (length > room) {
        close(fd);
        return 0;
    }
    memcpy(path, name, length);
    return (int32_t)length;
}
