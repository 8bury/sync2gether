#define _GNU_SOURCE
#include "card.h"

#ifdef __linux__
#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <GLES3/gl3.h>
#include <dlfcn.h>
#include <fcntl.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#ifndef EGL_DRM_RENDER_NODE_FILE_EXT
#define EGL_DRM_RENDER_NODE_FILE_EXT 0x3377
#endif

struct card {
    void *library;
    EGLDisplay display;
    EGLContext context;
    int device, width, height;
    GLuint texture, frame;
    PFNEGLGETPROCADDRESSPROC find;
    PFNEGLINITIALIZEPROC initialize;
    PFNEGLTERMINATEPROC terminate;
    PFNEGLCREATECONTEXTPROC create;
    PFNEGLDESTROYCONTEXTPROC destroy;
    PFNEGLMAKECURRENTPROC current;
    PFNGLGETSTRINGPROC text;
    PFNGLGETERRORPROC error;
    PFNGLGENTEXTURESPROC gen_textures;
    PFNGLDELETETEXTURESPROC delete_textures;
    PFNGLBINDTEXTUREPROC bind_texture;
    PFNGLTEXSTORAGE2DPROC storage;
    PFNGLGENFRAMEBUFFERSPROC gen_frames;
    PFNGLDELETEFRAMEBUFFERSPROC delete_frames;
    PFNGLBINDFRAMEBUFFERPROC bind_frame;
    PFNGLFRAMEBUFFERTEXTURE2DPROC attach;
    PFNGLCHECKFRAMEBUFFERSTATUSPROC status;
    PFNGLREADPIXELSPROC read;
    PFNGLCOLORMASKPROC mask;
    PFNGLCLEARCOLORPROC clear_color;
    PFNGLCLEARPROC clear;
    PFNGLDISABLEPROC disable;
};

void *card_find(void *context, const char *name) {
    struct card *c = context;
    void *found = (void *)c->find(name);
    return found ? found : dlsym(c->library, name);
}

static bool load_functions(struct card *c) {
    struct { const char *name; void *slot; } names[] = {
        {"eglInitialize", &c->initialize},
        {"eglTerminate", &c->terminate},
        {"eglCreateContext", &c->create},
        {"eglDestroyContext", &c->destroy},
        {"eglMakeCurrent", &c->current},
        {"glGetString", &c->text},
        {"glGetError", &c->error},
        {"glGenTextures", &c->gen_textures},
        {"glDeleteTextures", &c->delete_textures},
        {"glBindTexture", &c->bind_texture},
        {"glTexStorage2D", &c->storage},
        {"glGenFramebuffers", &c->gen_frames},
        {"glDeleteFramebuffers", &c->delete_frames},
        {"glBindFramebuffer", &c->bind_frame},
        {"glFramebufferTexture2D", &c->attach},
        {"glCheckFramebufferStatus", &c->status},
        {"glReadPixels", &c->read},
        {"glColorMask", &c->mask},
        {"glClearColor", &c->clear_color},
        {"glClear", &c->clear},
        {"glDisable", &c->disable},
    };
    for (size_t i = 0; i < sizeof names / sizeof *names; i++) {
        void *found = card_find(c, names[i].name);
        if (!found) return false;
        memcpy(names[i].slot, &found, sizeof found);
    }
    return true;
}

static int open_device(struct card *c) {
    PFNEGLQUERYDISPLAYATTRIBEXTPROC attribute = (PFNEGLQUERYDISPLAYATTRIBEXTPROC)c->find("eglQueryDisplayAttribEXT");
    PFNEGLQUERYDEVICESTRINGEXTPROC describe = (PFNEGLQUERYDEVICESTRINGEXTPROC)c->find("eglQueryDeviceStringEXT");
    EGLAttrib device = 0;
    if (!attribute || !describe || !attribute(c->display, EGL_DEVICE_EXT, &device) || !device) return -1;
    const char *path = describe((EGLDeviceEXT)device, EGL_DRM_RENDER_NODE_FILE_EXT);
    return path ? open(path, O_RDWR | O_CLOEXEC) : -1;
}

static bool is_real(const struct card *c) {
    const char *name = (const char *)c->text(GL_RENDERER);
    return name && !strstr(name, "llvmpipe") && !strstr(name, "softpipe") && !strstr(name, "SWR");
}

static bool start(struct card *c) {
    c->library = dlopen("libEGL.so.1", RTLD_NOW | RTLD_LOCAL);
    if (!c->library) return false;
    void *find = dlsym(c->library, "eglGetProcAddress");
    memcpy(&c->find, &find, sizeof find);
    if (!c->find || !load_functions(c)) return false;
    PFNEGLGETPLATFORMDISPLAYEXTPROC display = (PFNEGLGETPLATFORMDISPLAYEXTPROC)c->find("eglGetPlatformDisplayEXT");
    if (!display) return false;
    c->display = display(EGL_PLATFORM_SURFACELESS_MESA, EGL_DEFAULT_DISPLAY, NULL);
    if (c->display == EGL_NO_DISPLAY || !c->initialize(c->display, NULL, NULL)) return false;
    const EGLint wanted[] = {EGL_CONTEXT_MAJOR_VERSION, 3, EGL_NONE};
    c->context = c->create(c->display, EGL_NO_CONFIG_KHR, EGL_NO_CONTEXT, wanted);
    if (c->context == EGL_NO_CONTEXT || !card_enter(c) || !is_real(c)) return false;
    c->device = open_device(c);
    return true;
}

struct card *card_open(void) {
    const char *drawing = getenv("SYNC2GETHER_VIDEO_DRAWING");
    if (drawing && !strcmp(drawing, "software")) return NULL;
    struct card *c = calloc(1, sizeof *c);
    if (!c) return NULL;
    c->device = -1;
    if (start(c)) return c;
    card_close(c);
    return NULL;
}

bool card_enter(struct card *c) { return c->current(c->display, EGL_NO_SURFACE, EGL_NO_SURFACE, c->context); }

void card_leave(struct card *c) { c->current(c->display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT); }

int card_device(const struct card *c) { return c->device; }

static void drop_canvas(struct card *c) {
    if (c->frame) c->delete_frames(1, &c->frame);
    if (c->texture) c->delete_textures(1, &c->texture);
    c->frame = c->texture = 0;
    c->width = c->height = 0;
}

unsigned card_canvas(struct card *c, int width, int height) {
    if (c->frame && c->width == width && c->height == height) return c->frame;
    drop_canvas(c);
    c->gen_textures(1, &c->texture);
    c->bind_texture(GL_TEXTURE_2D, c->texture);
    c->storage(GL_TEXTURE_2D, 1, GL_RGBA8, width, height);
    c->bind_texture(GL_TEXTURE_2D, 0);
    c->gen_frames(1, &c->frame);
    c->bind_frame(GL_FRAMEBUFFER, c->frame);
    c->attach(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, c->texture, 0);
    bool ready = c->status(GL_FRAMEBUFFER) == GL_FRAMEBUFFER_COMPLETE;
    c->bind_frame(GL_FRAMEBUFFER, 0);
    if (!ready) {
        drop_canvas(c);
        return 0;
    }
    c->width = width;
    c->height = height;
    return c->frame;
}

bool card_read(struct card *c, uint8_t *pixels) {
    for (int i = 0; i < 16 && c->error() != GL_NO_ERROR; i++) continue;
    c->bind_frame(GL_FRAMEBUFFER, c->frame);
    c->disable(GL_SCISSOR_TEST);
    c->mask(GL_FALSE, GL_FALSE, GL_FALSE, GL_TRUE);
    c->clear_color(0, 0, 0, 1);
    c->clear(GL_COLOR_BUFFER_BIT);
    c->mask(GL_TRUE, GL_TRUE, GL_TRUE, GL_TRUE);
    c->clear_color(0, 0, 0, 0);
    c->read(0, 0, c->width, c->height, GL_RGBA, GL_UNSIGNED_BYTE, pixels);
    c->bind_frame(GL_FRAMEBUFFER, 0);
    return c->error() == GL_NO_ERROR;
}

void card_close(struct card *c) {
    if (c->context) {
        if (card_enter(c)) drop_canvas(c);
        card_leave(c);
        c->destroy(c->display, c->context);
    }
    if (c->display && c->terminate) c->terminate(c->display);
    if (c->device >= 0) close(c->device);
    free(c);
}
#else
struct card *card_open(void) { return NULL; }
void card_close(struct card *c) { (void)c; }
bool card_enter(struct card *c) { return (void)c, false; }
void card_leave(struct card *c) { (void)c; }
int card_device(const struct card *c) { return (void)c, -1; }
void *card_find(void *context, const char *name) { return (void)context, (void)name, NULL; }
unsigned card_canvas(struct card *c, int width, int height) { return (void)c, (void)width, (void)height, 0; }
bool card_read(struct card *c, uint8_t *pixels) { return (void)c, (void)pixels, false; }
#endif
