// The sound of flights on the ground, by the graphics card: the operations of `math.rs`, `noise.rs` and `exposure.rs`, one by one
// and in the same order, for the same bits. What changes there changes here: the program checks it at each run, and a test does.
// The names in capitals that are not defined here are given by `gpu.rs`.
#pragma OPENCL EXTENSION cl_khr_fp64 : enable
#pragma OPENCL EXTENSION cl_khr_int64_base_atomics : enable
#pragma OPENCL FP_CONTRACT OFF

// As `Source::packed` and `gpu.rs` write them.
typedef struct { float origin, slope, changes[8]; } Table;
typedef struct {
    float way[3], length, unit[3], per_metre, ground[2], cosine, per_cosine;
    Table lamax[2], sel[2];
    float thrust, thrust_change, speed_change, thrusts, speeds[2], slower, bank[2], installation[3];
    uint kind;
    // The first column of the map and the altitude of the first end, from it and to it.
    float east, from;
    uint air, slot, pass_map, first_row, rows, spans;
} Segment;
// The columns of a row within reach, and the row from the first end.
typedef struct { ushort first, end; float north; } Span;
// Cells that hear some segments of a flight, and the maps of its energies.
typedef struct { uint segments, list, count, column, row, maps[MAPS]; } Tile;

// The bits of `kind`.
#define VERTICAL 1u
#define TURNS 2u
#define JET 4u
#define TAKE_OFF 8u
#define LANDING 16u

#define PI_F 3.14159274101257324219f
#define NEAREST_M 30.0f
#define REFERENCE_SPEED 82.31f

// math.rs

float max_of(float a, float b) { return a > b ? a : b; }
float min_of(float a, float b) { return a < b ? a : b; }

float log10_of(float x) {
    uint bits = as_uint(x);
    int e = as_int(bits - 0x3f3504f3u) >> 23;
    float m = as_float(bits - ((uint)e << 23));
    float s = (m - 1.0f) / (m + 1.0f);
    float z = s * s;
    float series = 1.0f + z * (1.0f / 3.0f + z * (1.0f / 5.0f + z * (1.0f / 7.0f)));
    return (float)e * LOG10_2 + 2.0f * s * series * LOG10_E;
}
float exp_of(float x) {
    x = x > -87.0f ? x : -87.0f;
    x = x < 87.0f ? x : 87.0f;
    float k = x * PER_LN_2 + 12582912.0f;
    float whole = k - 12582912.0f;
    float r = x - whole * 0.6933594f - whole * -2.1219444e-4f;
    float series = 1.0f / 24.0f + r * (1.0f / 120.0f + r * (1.0f / 720.0f));
    float power = 1.0f + r * (1.0f + r * (1.0f / 2.0f + r * (1.0f / 6.0f + r * series)));
    return as_float(as_uint(power) + (as_uint(k) << 23));
}
float atan2_of(float y, float x) {
    float rise = fabs(y), run = fabs(x);
    bool steep = rise > run;
    float least = steep ? run : rise, most = steep ? rise : run;
    float t = most > 0.0f ? least / most : 0.0f;
    float z = t * t;
    float p = -0.006343974f;
    p = p * z + 0.029852263f;
    p = p * z + -0.06689081f;
    p = p * z + 0.10394262f;
    p = p * z + -0.1417643f;
    p = p * z + 0.19993468f;
    p = p * z + -0.33333267f;
    p = p * z + 1.0f;
    float a = t * p;
    a = steep ? HALF_PI - a : a;
    a = x < 0.0f ? PI_F - a : a;
    return y < 0.0f ? -a : a;
}

// noise.rs

float energy_of(float db) { return exp_of(db * PER_DB); }

float2 rising(float height, float away) {
    float d = sqrt(height * height + away * away);
    return d == 0.0f ? (float2)(0.0f, 1.0f) : (float2)(height / d, away / d);
}
float2 plus(float2 a, float2 b) { return (float2)(a.x * b.y + a.y * b.x, a.y * b.y - a.x * b.x); }

float installation(const float3 i, float2 d) {
    if (d.x < 0.0f) d = (float2)(0.0f, 1.0f);
    float s = d.x, c = d.y;
    float ds = 2.0f * s * c, dc = c * c - s * s;
    float spread = i.x * c * c + s * s;
    float pattern = i.z * ds * ds + dc * dc;
    return 10.0f * (i.y * log10_of(spread) - log10_of(pattern));
}
float attenuation(float2 angle, float away) {
    float e = atan2_of(angle.x, angle.y) * DEGREES;
    float near = 1.0f;
    if (away <= 914.0f) near = 1.089f * (1.0f - exp_of(-0.00274f * away));
    float low = 1.137f - 0.0229f * e + 9.72f * exp_of(-0.142f * e);
    low = e <= 50.0f ? low : 0.0f;
    return near * low;
}

// The arc cosine, the logarithm and the exponential of the crate `libm`, for the values met here. They come from FreeBSD:
//
// Copyright (C) 1993, 2004 by Sun Microsystems, Inc. All rights reserved.
// Developed at SunSoft and SunPro, a Sun Microsystems, Inc. business. Permission to use, copy, modify, and distribute this
// software is freely granted, provided that this notice is preserved.

double acos_ratio(double z) {
    double p = z * (1.66666666666666657415e-01 + z * (-3.25565818622400915405e-01 + z * (2.01212532134862925881e-01
        + z * (-4.00555345006794114027e-02 + z * (7.91534994289814532176e-04 + z * 3.47933107596021167570e-05)))));
    double q = 1.0 + z * (-2.40339491173441421878e+00 + z * (2.02094576023350569471e+00
        + z * (-6.88283971605453293030e-01 + z * 7.70381505559019352791e-02)));
    return p / q;
}
// Behind only: from -1 to 0.
double acos_of(double x) {
    const double hi = 1.57079632679489655800e+00, lo = 6.12323399573676603587e-17;
    double a = fabs(x);
    if (a >= 1.0) return 2.0 * hi;
    if (a < 0.5) {
        if ((uint)(as_ulong(a) >> 32) <= 0x3c600000u) return hi;
        return hi - (x - (lo - x * acos_ratio(x * x)));
    }
    double z = (1.0 + x) * 0.5;
    double s = sqrt(z);
    double w = acos_ratio(z) * s - lo;
    return 2.0 * (hi - (s + w));
}
double log_of(double x) {
    ulong ui = as_ulong(x);
    uint hx = (uint)(ui >> 32);
    int k = 0;
    hx += 0x3ff00000u - 0x3fe6a09eu;
    k += (int)(hx >> 20) - 0x3ff;
    hx = (hx & 0x000fffffu) + 0x3fe6a09eu;
    x = as_double(((ulong)hx << 32) | (ui & 0xffffffffUL));
    double f = x - 1.0;
    double hfsq = 0.5 * f * f;
    double s = f / (2.0 + f);
    double z = s * s;
    double w = z * z;
    double t1 = w * (3.999999999940941908e-01 + w * (2.222219843214978396e-01 + w * 1.531383769920937332e-01));
    double t2 = z * (6.666666666666735130e-01 + w * (2.857142874366239149e-01 + w * (1.818357216161805012e-01 + w * 1.479819860511658591e-01)));
    double r = t2 + t1;
    double dk = (double)k;
    return s * (hfsq + r) + dk * 1.90821492927058770002e-10 - hfsq + f + dk * 6.93147180369123816490e-01;
}
// From 1.5 ln 2 to some hundreds.
double exp_of_double(double x) {
    int k = (int)(1.44269504088896338700e+00 * x + 0.5);
    double hi = x - (double)k * 6.93147180369123816490e-01;
    double lo = (double)k * 1.90821492927058770002e-10;
    x = hi - lo;
    double xx = x * x;
    double c = x - xx * (1.66666666666666019037e-01 + xx * (-2.77777777770155933842e-03 + xx * (6.61375632143793436117e-05
        + xx * (-1.65339022054652515390e-06 + xx * 4.13813679705723846039e-08))));
    double y = 1.0 + (x * c / (2.0 - c) - lo + hi);
    return y * as_double((ulong)(0x3ff + k) << 52);
}
double start_of_roll(bool jet, double azimuth) {
    if (jet) {
        double radians = azimuth * RADIANS_D;
        double ln = log_of(radians);
        return 2329.44 - 8.0573 * azimuth + 11.51 * exp_of_double(radians) - 3.4601 * azimuth / ln
            - 17403338.3 * ln / (azimuth * azimuth);
    }
    double s = 1.30506872e19;
    s = s / azimuth + -7.90084471e17;
    s = s / azimuth + 2.02271504e16;
    s = s / azimuth + -2.83584442e14;
    s = s / azimuth + 2.34928567e12;
    s = s / azimuth + -11491573931.0;
    s = s / azimuth + 30722162.0;
    s = s / azimuth + -34643.898;
    return s;
}

__constant float LOGS[8] = {LOGS_OF};
__constant float LEVELS[LEVEL_COUNT] = {LEVELS_OF};

float table(__global const Table *t, float log, const float *beyond) {
    float level = t->origin + t->slope * log;
#pragma unroll
    for (int i = 0; i < 8; i++) level += t->changes[i] * beyond[i];
    return level;
}
float reading(float square, float *beyond) {
    float log = log10_of(max_of(square, NEAREST_M * NEAREST_M)) / 2.0f;
#pragma unroll
    for (int i = 0; i < 8; i++) beyond[i] = max_of(log - LOGS[i], 0.0f);
    return log;
}
float between(float one, float two, float w) { return one + w * (two - one); }

float2 read(__global const Segment *s, float along, float distance2, float across2, float2 shifts) {
    uint kind = s->kind;
    float position = min_of(max_of(along * s->per_metre, 0.0f), 1.0f);
    float thrust = sqrt(max_of(s->thrust * s->thrust + position * s->thrust_change, 0.0f)) + s->thrust;
    float weight = position * s->thrusts / max_of(thrust, 1.17549435e-38f);
    weight = min_of(weight, 1.0f);
    bool turns = kind & TURNS;
    float beyond[8];
    float log = reading(distance2, beyond);
    float a = table(&s->lamax[0], log, beyond), b = table(&s->lamax[1], log, beyond);
    float level = (turns ? min_of(a, b) : between(a, b, weight)) + shifts.x;

    // The same place where the nearest point is on the segment.
    if (across2 != distance2) {
        log = reading(across2, beyond);
        a = table(&s->lamax[0], log, beyond);
        b = table(&s->lamax[1], log, beyond);
    }
    float c = table(&s->sel[0], log, beyond), d = table(&s->sel[1], log, beyond);
    float quieter = d + s->slower < c ? 1.0f : 0.0f;
    weight = turns ? quieter : weight;
    float v0 = s->speeds[0], v1 = s->speeds[1];
    float speed = turns ? between(v0, v1, quieter)
        : (kind & (TAKE_OFF | LANDING)) ? (v0 + v1) / 2.0f
        : sqrt(max_of(v0 * v0 + position * s->speed_change, 0.0f));
    float sel = between(c, d, weight);
    float scale = 2.0f / PI_F * REFERENCE_SPEED * energy_of(sel - between(a, b, weight));
    float from = -along / scale, to = (s->length - along) / scale, span = s->length / scale;
    float quotients = span * (1.0f - from * to) / ((1.0f + from * from) * (1.0f + to * to));
    float angle = atan2_of(span, 1.0f + from * to);
    float fraction = max_of((quotients + angle) / PI_F, 1e-15f);
    float energy = energy_of(sel + shifts.y) * (REFERENCE_SPEED / speed) * fraction;
    return (float2)(level, energy);
}

float2 hear(__global const Segment *s, float east, float north, float up, float gain) {
    uint kind = s->kind;
    float ux = s->unit[0], uy = s->unit[1], uz = s->unit[2], length = s->length;
    float along = east * ux + north * uy + up * uz;
    float3 inst = (float3)(s->installation[0], s->installation[1], s->installation[2]);
    if (((kind & TAKE_OFF) && along < 0.0f) || ((kind & LANDING) && along > length)) {
        float end = 0.0f;
        if (kind & LANDING) {
            end = length;
            east -= s->way[0];
            north -= s->way[1];
            up -= s->way[2];
        }
        float distance = max_of(sqrt(east * east + north * north + up * up), NEAREST_M);
        float away = sqrt(max_of(distance * distance - up * up, 0.0f));
        float2 angle = rising(max_of(-up, 0.0f), away);
        float behind = 0.0f;
        if (kind & TAKE_OFF) {
            double cosine = clamp((double)(along / distance), -1.0, 1.0);
            double azimuth = acos_of(cosine) * DEGREES_D;
            behind = (float)start_of_roll(kind & JET, azimuth) * min_of(762.0f / distance, 1.0f);
        }
        float shift = gain + installation(inst, angle) - attenuation(angle, away) + behind;
        float square = distance * distance;
        return read(s, end, square, square, (float2)(shift, shift));
    }
    float nearest = min_of(max_of(along, 0.0f), length);
    float beyond = along - nearest;
    bool abreast = beyond == 0.0f, vertical = kind & VERTICAL;
    float climbed = uz * nearest;
    float height = (along >= length ? s->way[2] : climbed) - up;
    float above = max_of(height, 0.0f);
    float x = east - ux * nearest, y = north - uy * nearest;
    float to_nearest = sqrt(x * x + y * y);
    float gx = s->ground[0], gy = s->ground[1];
    float side = gx * north - gy * east;
    float ahead = gx * east + gy * north;
    float over = ahead * uz - up * s->cosine;
    float away = vertical ? to_nearest : fabs(side);
    float across2 = away * away + over * over;
    float foot = vertical ? above : over;
    float2 angle = height < 0.0f ? (float2)(0.0f, 1.0f) : rising(foot, away);
    float bank = side > 0.0f ? s->bank[0] : -s->bank[0];
    gain = gain + installation(inst, plus(angle, (float2)(bank, s->bank[1])));
    // Abreast, both are the same. The cells of a tile are computed together: those of the two cases share what they can.
    float2 seen = abreast ? angle : (float2)(above, to_nearest);
    float level = gain - attenuation(seen, abreast ? away : to_nearest);
    float energy = level;
    if (!abreast) energy = gain - attenuation((float2)(above * s->per_cosine, away), away);
    return read(s, along, across2 + beyond * beyond, across2, (float2)(level, energy));
}

// exposure.rs

void end_pass(float highest, uint pass_map, float *sums, uint cell, __global const Tile *tile, __global ulong *energies,
                     __global uint *passes) {
    if (highest >= FAINTEST)
        for (int m = 0; m < MAPS; m++)
            if (sums[m] > 0.0f)
                atom_add(&energies[(ulong)tile->maps[m] * CELLS + cell], convert_ulong(round(sums[m])));
    for (int l = 0; l < LEVEL_COUNT; l++)
        if (highest >= LEVELS[l]) atomic_inc(&passes[((ulong)pass_map * CELLS + cell) * LEVEL_COUNT + l]);
    for (int m = 0; m < MAPS; m++) sums[m] = 0.0f;
}

// Each cell of a tile follows the passes of a flight, segment after segment.
__kernel __attribute__((reqd_work_group_size(SIDE, SIDE, 1)))
void add_tiles(__global const Tile *tiles, __global const uint *list, __global const Segment *segments,
               __global const Span *spans, __global const uint *airs, __global const float *grounds,
               __global const float *gains, __global ulong *energies, __global uint *passes) {
    __global const Tile *tile = &tiles[get_global_id(0) / SIDE];
    uint column = tile->column * SIDE + get_local_id(0), row = tile->row * SIDE + get_local_id(1);
    if (row >= ROWS || column >= COLUMNS) return;
    uint cell = row * COLUMNS + column;
    float ground = grounds[cell];
    float highest = -INFINITY, lowest = -INFINITY;
    uint pass_map = 0;
    float sums[MAPS] = {0.0f};
    for (uint i = 0; i < tile->count; i++) {
        __global const Segment *s = &segments[tile->segments + list[tile->list + i]];
        uint line = row - s->first_row;
        if (line >= s->rows) continue;
        Span span = spans[s->spans + line];
        if (column < span.first || column >= span.end) continue;
        float gain = gains[(ulong)airs[s->air] * CELLS + cell];
        float2 heard = hear(s, s->east + (float)(int)column * SIDE_M, span.north, ground - s->from, gain);
        float level = heard.x;
        if (highest - lowest > SEPARATION && level - lowest > SEPARATION) {
            end_pass(highest, pass_map, sums, cell, tile, energies, passes);
            highest = lowest = -INFINITY;
        }
        sums[s->slot] += s->length == 0.0f ? 0.0f : heard.y;
        if (level > highest) {
            highest = lowest = level;
            pass_map = s->pass_map;
        } else if (level < lowest) {
            lowest = level;
        }
    }
    end_pass(highest, pass_map, sums, cell, tile, energies, passes);
}
