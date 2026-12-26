#ifndef TONE_A_H_GUARD
#define TONE_A_H_GUARD
#include <stdlib.h>
static inline int shared_helper(int v) {
    return v + 1;
}
static inline int a_twice(int v) {
    return shared_helper(v) * 2;
}
#endif
