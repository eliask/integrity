/*
 * A stand-in for a later compatible library, for check_c.py: linked as libtext_policy_ffi.so.1
 * in front of a copy of the real library, it overrides a few stable calls and gets every other
 * one from the copy, so stable admission works as it does in the real library.
 *
 *   -DTIER=8        ABI 1.2 whose experimental tier 8 replaced tier 7, with tier 8's own calls
 *   -DTIER=0        ABI 1.2 with no experimental tier
 *   -DODD_OUTCOME   every admission reports an outcome no 1.1 header knows
 */
#include <stddef.h>
#include <stdint.h>

#ifndef TIER
#error "define TIER"
#endif

uint32_t tp_abi_version(void) { return (UINT32_C(1) << 16) | UINT32_C(2); }

static const uint32_t tier_table[4];

const void *tp_experimental_api(uint32_t requested_version) {
    return TIER != 0 && requested_version == TIER ? (const void *)tier_table : NULL;
}

#if TIER == 8
/* Tier 8's calls, which no tier-7 program imports. */
uint32_t tp_check_v8_bytes(void) { return 0; }
uint32_t tp_admission_findings_v8(void) { return 0; }
#endif

#ifdef ODD_OUTCOME
uint32_t tp_admission_outcome(const void *admission) { return admission == NULL ? 0 : 3; }
#endif
