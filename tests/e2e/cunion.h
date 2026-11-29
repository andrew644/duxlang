#ifndef CUNION_H
#define CUNION_H

union cvalue {
    unsigned int uints[2];
    int ints[2];
    float floats[2];
    double doubles[2];
};

struct cclear {
    union cvalue colour;
    double depth;
};

static inline int cvalue_size(void) { return (int)sizeof(union cvalue); }
static inline int cclear_size(void) { return (int)sizeof(struct cclear); }

static inline union cvalue cmix(float a, float b) {
    union cvalue v;
    v.floats[0] = a;
    v.floats[1] = b;
    return v;
}

static inline double cdoubles_first(union cvalue v) { return v.doubles[0]; }

static inline void cdarken(union cvalue *v) { v->uints[0] &= 0xff000000u; }

static inline unsigned int cbits(struct cclear c) { return c.colour.uints[0]; }

static inline double cdepth_at_16(struct cclear c) {
    double d;
    __builtin_memcpy(&d, (char *)&c + 16, 8);
    return d;
}

#endif
