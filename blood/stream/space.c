#include <stdint.h>
#include <sys/stat.h>
#include <sys/statvfs.h>

int64_t s2g_space_free(const char *path) {
    struct statvfs seen;
    if (statvfs(path, &seen) != 0) return -1;
    return (int64_t)seen.f_bavail * (int64_t)seen.f_frsize;
}

int64_t s2g_space_taken(const char *path) {
    struct stat seen;
    if (stat(path, &seen) != 0) return -1;
    return (int64_t)seen.st_blocks * 512;
}
