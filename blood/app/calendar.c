#define _GNU_SOURCE
#include <stdint.h>
#include <time.h>

int64_t s2g_app_today(void) {
    time_t now = time(NULL);
    struct tm local;
    if (!localtime_r(&now, &local)) return now / 86400;
    return (now + local.tm_gmtoff) / 86400;
}
