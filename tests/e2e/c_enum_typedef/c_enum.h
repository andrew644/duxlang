#ifndef CENUM_H
#define CENUM_H

typedef enum cstatus {
    C_OK,
    C_FAIL = -3,
} cstatus;

static inline cstatus c_flip(int v) {
    return v < 0 ? C_FAIL : C_OK;
}

static inline int c_code(cstatus s) {
    return (int)s;
}

#endif
