#ifndef CFLAGS_H
#define CFLAGS_H

#define CF_READ (1u << 0)
#define CF_WRITE (1u << 1)
#define CF_HIGH (1u << 4)
#define CF_LOW 0xffu
#define CF_FLAG(bit) (1u << (bit))
#define CF_JOIN(a, b) ((a) | (b))
#define CF_CLEAR(x, m) ((x) & ~(m))

static inline unsigned cf_ledger(unsigned flags) {
    return (flags & ~CF_READ) ^ CF_HIGH;
}

#endif
