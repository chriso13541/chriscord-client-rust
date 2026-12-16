// Pictures for an encoder (nv12.c).
#ifndef CHRISCORD_NV12_H
#define CHRISCORD_NV12_H

#include <stdint.h>

// The tables for one pair of sizes: kept from picture to picture. Zeroed at
// first; nv12_free when it's done with.
struct nv12 {
	int sw, sh, ow, oh;
	int half, mw, mh;    // halved first, and the size that leaves
	int *x0, *y0;        // the first of the two pixels (rows) each is between
	uint8_t *xw, *yw;    // and how much of the second there is in it, of 64
	uint8_t *pick, *mix; // the same for two pixels at a time, for pshufb and pmaddubsw
	uint8_t *rows, *tall, *small[2];
	int have[2];         // which rows small[] are
};

// Makes dst (w x h, both even: w*h bytes of brightness, then w*h/2 of colour)
// from src (sw x sh, 4 bytes a pixel, stride bytes a row; red first if rgb,
// else blue first), keeping its shape, with black round it. -1: out of memory.
int nv12_from(struct nv12 *s, const uint8_t *src, int stride, int sw, int sh, int rgb,
	uint8_t *dst, int w, int h);
void nv12_free(struct nv12 *s);

#endif
