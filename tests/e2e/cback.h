#ifndef CBACK_H
#define CBACK_H

typedef int (*cb_int)(int);

typedef struct cb_messenger {
    cb_int announce;
    int volume;
} cb_messenger;

static int cb_saved;
static cb_int cb_slot;

static inline int cb_call_it(cb_int f, int x) { return f(x) + 1; }

static inline int cb_shout(cb_messenger m, int x) { return m.announce(x) * m.volume; }

static inline void cb_remember(cb_int f) { cb_slot = f; cb_saved = 1; }

static inline cb_int cb_recalled(void) { return cb_saved ? cb_slot : (cb_int)0; }

#endif
