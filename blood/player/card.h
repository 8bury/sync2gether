#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

struct card;

struct card *card_open(void);
void card_close(struct card *c);
bool card_enter(struct card *c);
void card_leave(struct card *c);
int card_device(const struct card *c);
void *card_find(void *context, const char *name);
unsigned card_canvas(struct card *c, int width, int height);
bool card_read(struct card *c, uint8_t *pixels);
