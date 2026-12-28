// Mathematics that the card has no instruction for, or not one that is exact enough. Compiled for the card and put into each
// shader that needs it. "exact": in double precision, right to the last bit or nearly. "fast": single precision, a few bits less.
#define F __attribute__((always_inline))
#define LN2 0.693147180559945309417
#define PI 3.14159265358979323846

#define POLY(x, ...) ({ const double c_[] = {__VA_ARGS__}; double r_ = c_[0]; _Pragma("unroll") for (unsigned i_ = 1; i_ < sizeof c_ / 8; i_++) r_ = __builtin_fma(r_, x, c_[i_]); r_; })

static F double exp2d(double x) {
	x = __builtin_fmin(__builtin_fmax(x, -2000), 2000); double n = __builtin_rint(x), t = (x - n) * LN2;
	return __builtin_ldexp(POLY(t, 1 / 39916800., 1 / 3628800., 1 / 362880., 1 / 40320., 1 / 5040., 1 / 720., 1 / 120., 1 / 24., 1 / 6., .5, 1., 1.), (int)n);
}
static F double log2d(double x) {
	double m = __builtin_amdgcn_frexp_mant(x); int e = __builtin_amdgcn_frexp_exp(x); _Bool low = m < 0.70710678118654752; m = low ? m * 2 : m; e -= low;
	double s = (m - 1) / (m + 1), z = s * s;
	return e + s * POLY(z, 1 / 17., 1 / 15., 1 / 13., 1 / 11., 1 / 9., 1 / 7., 1 / 5., 1 / 3., 1.) * (2 / LN2);
}
static F double sine(double x, int quarter) { // x in quarters of a turn
	double n = __builtin_rint(x), r = (x - n) * (PI / 2), z = r * r; int q = (int)(n - 4 * __builtin_floor(n / 4)) + quarter;
	double s = r * POLY(z, 1 / 6227020800., -1 / 39916800., 1 / 362880., -1 / 5040., 1 / 120., -1 / 6., 1.), c = POLY(z, -1 / 87178291200., 1 / 479001600., -1 / 3628800., 1 / 40320., -1 / 720., 1 / 24., -.5, 1.);
	s = q & 1 ? c : s; return q & 2 ? -s : s;
}
static F double arc(double x) { // of a positive number up to 1
	_Bool big = x > 0.41421356237309505; double t = big ? (x - 1) / (x + 1) : x, z = t * t;
	return (big ? PI / 4 : 0) + t * POLY(z, 1 / 25., -1 / 23., 1 / 21., -1 / 19., 1 / 17., -1 / 15., 1 / 13., -1 / 11., 1 / 9., -1 / 7., 1 / 5., -1 / 3., 1.);
}
static F double arc2(double y, double x) {
	double a = __builtin_fabs(x), b = __builtin_fabs(y); _Bool over = b > a; double most = over ? b : a, least = over ? a : b;
	double r = most == 0 ? 0 : most == __builtin_inf() ? (least == most ? PI / 4 : 0) : arc(least / most);
	r = over ? PI / 2 - r : r; r = __builtin_copysign(1., x) < 0 ? PI - r : r; r = __builtin_copysign(r, y); return x != x || y != y ? __builtin_nan("") : r;
}
static F _Bool odd(float y) { float a = __builtin_fabsf(y); return a < 16777216.f && ((int)a & 1); }
static F _Bool whole(float y) { return __builtin_rintf(y) == y; }
static F float signed_power(float r, float x, float y) { // r = |x| to the power of y
	r = x < 0 ? (whole(y) ? (odd(y) ? -r : r) : __builtin_nanf("")) : r; return y == 0 || x == 1 ? 1 : r;
}

#define ONE(name, ...) F float card_##name(float x) { return __VA_ARGS__; }
#define TWO(name, ...) F float card_##name(float x, float y) { return __VA_ARGS__; }
ONE(exp2, exp2d(x)) ONE(exp, exp2d(x * (1 / LN2))) ONE(exp10, exp2d(x * 3.32192809488736234787))
ONE(log2, x > 0 ? x == __builtin_inff() ? x : log2d(x) : x == 0 ? -__builtin_inff() : __builtin_nanf(""))
ONE(log, x > 0 ? x == __builtin_inff() ? x : log2d(x) * LN2 : x == 0 ? -__builtin_inff() : __builtin_nanf(""))
ONE(log10, x > 0 ? x == __builtin_inff() ? x : log2d(x) * 0.30102999566398119521 : x == 0 ? -__builtin_inff() : __builtin_nanf(""))
ONE(sin, x == 0 ? x : sine(x * (2 / PI), 0)) ONE(cos, sine(x * (2 / PI), 1)) ONE(tan, x == 0 ? x : sine(x * (2 / PI), 0) / sine(x * (2 / PI), 1))
ONE(sinpi, x == 0 ? x : sine(2 * (double)x, 0)) ONE(cospi, sine(2 * (double)x, 1)) ONE(tanpi, x == 0 ? x : sine(2 * (double)x, 0) / sine(2 * (double)x, 1))
ONE(atan, arc2(x, 1)) TWO(atan2, arc2(x, y))
ONE(asin, arc2(x, __builtin_sqrt((1 - (double)x) * (1 + (double)x)))) ONE(acos, arc2(__builtin_sqrt((1 - (double)x) * (1 + (double)x)), x))
ONE(sinh, ({ double e = exp2d(x * (1 / LN2)); __builtin_fabsf(x) < 1e-4f ? x : (float)((e - 1 / e) / 2); }))
ONE(cosh, ({ double e = exp2d(x * (1 / LN2)); (float)((e + 1 / e) / 2); }))
ONE(tanh, ({ double e = exp2d(x * (2 / LN2)); __builtin_fabsf(x) < 1e-4f ? x : x > 20 ? 1 : (float)((e - 1) / (e + 1)); }))
ONE(asinh, ({ double a = __builtin_fabs((double)x); float r = log2d(a + __builtin_sqrt(a * a + 1)) * LN2; a < 1e-4 ? x : __builtin_copysignf(r, x); }))
ONE(acosh, x >= 1 ? (float)(log2d(x + __builtin_sqrt((double)x * x - 1)) * LN2) : __builtin_nanf(""))
ONE(atanh, __builtin_fabsf(x) < 1e-4f ? x : (float)(log2d((1 + (double)x) / (1 - (double)x)) * (LN2 / 2)))
F float card_powr(float x, float y) { return x > 0 ? (float)exp2d(y * log2d(x)) : x == 0 ? y > 0 ? 0 : y < 0 ? __builtin_inff() : __builtin_nanf("") : __builtin_nanf(""); }
F float card_pow(float x, float y) { float a = __builtin_fabsf(x); return signed_power(a == 0 ? y > 0 ? 0 : __builtin_inff() : (float)exp2d(y * log2d(a)), x, y); }

extern float times(float, float) __asm__("llvm.amdgcn.fmul.legacy"); // 0 times anything is 0
// the card's own instructions are good enough here
static F float e2(float x) { return __builtin_elementwise_exp2(x); }
static F float l2(float x) { return __builtin_elementwise_log2(x); }
ONE(fast_exp2, e2(x)) ONE(fast_exp, e2(x * 1.44269504f)) ONE(fast_exp10, e2(x * 3.32192809f)) ONE(fast_log2, l2(x)) ONE(fast_log, l2(x) * 0.693147181f) ONE(fast_log10, l2(x) * 0.301029996f)
ONE(fast_sin, __builtin_amdgcn_sinf(__builtin_amdgcn_fractf(x * 0.159154943f))) ONE(fast_cos, __builtin_amdgcn_cosf(__builtin_amdgcn_fractf(x * 0.159154943f))) ONE(fast_tan, card_fast_sin(x) / card_fast_cos(x))
ONE(fast_sinpi, __builtin_amdgcn_sinf(__builtin_amdgcn_fractf(x * 0.5f))) ONE(fast_cospi, __builtin_amdgcn_cosf(__builtin_amdgcn_fractf(x * 0.5f))) ONE(fast_tanpi, card_fast_sinpi(x) / card_fast_cospi(x))
TWO(fast_powr, e2(times(y, l2(x)))) TWO(fast_pow, signed_power(e2(times(y, l2(__builtin_fabsf(x)))), x, y))
static F float arcf(float t) { float z = t * t; return t * (((((-0.0603413032f * z + 0.105732015f) * z - 0.142400422f) * z + 0.199982145f) * z - 0.333333076f) * z + 0.999999999f); }
F float card_fast_atan2(float y, float x) {
	float a = __builtin_fabsf(x), b = __builtin_fabsf(y), most = __builtin_fmaxf(a, b), least = __builtin_fminf(a, b), q = most == 0 ? 0 : least / most;
	_Bool big = q > 0.414213562f; float r = arcf(big ? (q - 1) / (q + 1) : q) + (big ? 0.785398163f : 0); r = b > a ? 1.57079633f - r : r; r = x < 0 ? 3.14159265f - r : r; return __builtin_copysignf(r, y);
}
ONE(fast_atan, card_fast_atan2(x, 1)) ONE(fast_asin, card_fast_atan2(x, __builtin_sqrtf((1 - x) * (1 + x)))) ONE(fast_acos, card_fast_atan2(__builtin_sqrtf((1 - x) * (1 + x)), x))
ONE(fast_sinh, ({ float z = x * x, e = card_fast_exp(x); __builtin_fabsf(x) < 0.5f ? x * (1 + z / 6 * (1 + z / 20 * (1 + z / 42))) : (e - 1 / e) * 0.5f; }))
ONE(fast_cosh, ({ float e = card_fast_exp(x); (e + 1 / e) * 0.5f; }))
ONE(fast_tanh, ({ float s = card_fast_sinh(__builtin_fmaxf(__builtin_fminf(x, 20), -20)); s / __builtin_sqrtf(1 + s * s); }))
ONE(fast_asinh, ({ float a = __builtin_fabsf(x), z = a * a; __builtin_copysignf(a < 0.1f ? a * (1 - z / 6 * (1 - z * 9 / 20)) : card_fast_log(a + __builtin_sqrtf(z + 1)), x); }))
ONE(fast_acosh, card_fast_log(x + __builtin_sqrtf(x * x - 1)))
ONE(fast_atanh, ({ float z = x * x; __builtin_fabsf(x) < 0.1f ? x * (1 + z / 3 * (1 + z * 3 / 5)) : 0.5f * card_fast_log((1 + x) / (1 - x)); }))
ONE(to_linear, x <= 0.04045f ? x / 12.92f : card_fast_powr((x + 0.055f) / 1.055f, 2.4f))
ONE(to_srgb, x <= 0.0031308f ? x * 12.92f : 1.055f * card_fast_powr(x, 1 / 2.4f) - 0.055f)
