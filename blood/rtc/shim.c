#include <rtc/rtc.h>
#include <stdatomic.h>
#include <stdlib.h>

struct peer {
    _Atomic int channel;
    _Atomic int state;
    _Atomic int gathered;
};

static void on_channel(int pc, int dc, void *ptr) {
    (void)pc;
    struct peer *peer = ptr;
    int none = -1;
    if (!atomic_compare_exchange_strong(&peer->channel, &none, dc)) rtcDeleteDataChannel(dc);
}

static void on_state(int pc, rtcState state, void *ptr) {
    (void)pc;
    atomic_store(&((struct peer *)ptr)->state, (int)state);
}

static void on_gathering(int pc, rtcGatheringState state, void *ptr) {
    (void)pc;
    if (state == RTC_GATHERING_COMPLETE) atomic_store(&((struct peer *)ptr)->gathered, 1);
}

int s2g_rtc_open(const char *stun) {
    struct peer *peer = calloc(1, sizeof *peer);
    if (!peer) return -1;
    atomic_store(&peer->channel, -1);
    rtcInitLogger(RTC_LOG_NONE, NULL);
    rtcConfiguration config = {0};
    config.iceServers = &stun;
    config.iceServersCount = stun && *stun ? 1 : 0;
    int pc = rtcCreatePeerConnection(&config);
    if (pc < 0) {
        free(peer);
        return -1;
    }
    rtcSetUserPointer(pc, peer);
    rtcSetDataChannelCallback(pc, on_channel);
    rtcSetStateChangeCallback(pc, on_state);
    rtcSetGatheringStateChangeCallback(pc, on_gathering);
    return pc;
}

int s2g_rtc_channel(int pc) {
    struct peer *peer = rtcGetUserPointer(pc);
    return peer ? atomic_load(&peer->channel) : -1;
}

int s2g_rtc_state(int pc) {
    struct peer *peer = rtcGetUserPointer(pc);
    return peer ? atomic_load(&peer->state) : RTC_CLOSED;
}

int s2g_rtc_gathered(int pc) {
    struct peer *peer = rtcGetUserPointer(pc);
    return peer ? atomic_load(&peer->gathered) : 0;
}

void s2g_rtc_close(int pc) {
    struct peer *peer = rtcGetUserPointer(pc);
    int channel = peer ? atomic_load(&peer->channel) : -1;
    if (channel >= 0) rtcDeleteDataChannel(channel);
    rtcDeletePeerConnection(pc);
    free(peer);
}

int s2g_rtc_send(int channel, const char *data, size_t size) {
    return rtcSendMessage(channel, data, (int)size);
}

int s2g_rtc_receive(int channel, char *data, size_t size) {
    int length = (int)size;
    int result = rtcReceiveMessage(channel, data, &length);
    if (result < 0) return result;
    return length < 0 ? -length - 1 : length;
}

int s2g_rtc_local_description(int pc, char *data, size_t size) {
    return rtcGetLocalDescription(pc, data, (int)size);
}
