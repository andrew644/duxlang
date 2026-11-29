#ifndef CHANDLES_H
#define CHANDLES_H

typedef struct Widget_T *Widget;
typedef struct Gadget_T *Gadget;

#define CH_SHIFT 10
#define CH_BASE 2
#define CH_MAKE(major, minor) (((major) << CH_SHIFT) | (minor))
#define CH_BUILD CH_MAKE(CH_BASE, 7)
#define CH_CODE (CH_BUILD + CH_BASE)
#define CH_PLAIN (CH_BASE << 3)

#endif
