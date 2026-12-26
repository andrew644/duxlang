#ifndef TONE_B_H_GUARD
#define TONE_B_H_GUARD
#include <stdlib.h>
static inline int shared_helper(int v) {
    return v + 2;
}
static inline int b_twice(int v) {
    return shared_helper(v) * 2;
}
#endif
