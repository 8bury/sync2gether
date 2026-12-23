#define _GNU_SOURCE
#include <arpa/inet.h>
#include <ifaddrs.h>
#include <net/if.h>
#include <netinet/in.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>
#include <sys/socket.h>

size_t s2g_lan_interfaces(uint32_t *out, size_t size) {
    struct ifaddrs *first = NULL;
    size_t used = 0;
    if (getifaddrs(&first) != 0) return 0;
    for (struct ifaddrs *i = first; i && used + 2 <= size; i = i->ifa_next) {
        if (!i->ifa_addr || i->ifa_addr->sa_family != AF_INET || !(i->ifa_flags & IFF_UP)) continue;
        const struct sockaddr_in *ip = (const void *)i->ifa_addr;
        const struct sockaddr_in *all = (const void *)i->ifa_broadaddr;
        bool broadcasts = (i->ifa_flags & IFF_BROADCAST) && all;
        out[used++] = ntohl(ip->sin_addr.s_addr);
        out[used++] = broadcasts ? ntohl(all->sin_addr.s_addr) : 0;
    }
    freeifaddrs(first);
    return used / 2;
}

int s2g_lan_receiver(int fd) {
    int on = 1;
    int failed = setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &on, sizeof on);
    failed |= setsockopt(fd, SOL_SOCKET, SO_REUSEPORT, &on, sizeof on);
    return failed;
}

int s2g_lan_sender(int fd, uint32_t ip) {
    int on = 1;
    unsigned char ttl = 1;
    unsigned char loop = 1;
    struct in_addr from = {htonl(ip)};
    setsockopt(fd, IPPROTO_IP, IP_MULTICAST_IF, &from, sizeof from);
    int failed = setsockopt(fd, IPPROTO_IP, IP_MULTICAST_TTL, &ttl, sizeof ttl);
    failed |= setsockopt(fd, IPPROTO_IP, IP_MULTICAST_LOOP, &loop, sizeof loop);
    failed |= setsockopt(fd, SOL_SOCKET, SO_BROADCAST, &on, sizeof on);
    return failed;
}
