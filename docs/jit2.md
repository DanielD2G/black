# ARM64 region ABI

| x64 state | Physical register |
|---|---|
| RAX, RCX, RDX, R8…R11 | x8…x14 |
| RBX, RSP, RBP, RSI, RDI | x19, x20, x21, x22, x29 |
| R12…R15 | x23…x26 |
| XMM0…5, XMM6…13, XMM14…15 | v16…21, v8…15, v30…31 |
| SF, ZF, !CF, OF | NZCV, same as Cpu.nzcv |
| PF, AF | x15 = Cpu.parity, even parity of the low byte and bit 4 of x15 xor (x15 >> 32) |
| Thread's Cpu, guest BASE | x28, x27 |
| Temporaries | x0…x7, x16, x17, v0…7 and v22…29 |

x18 is reserved. x30 counts imports in free flight and carries the balance
with an explicit deadline. RSP is a VA. Links preserve NZCV and deliver
indirect targets in x0. The cache stores logical registers that the publisher
reassigns only once before adding the literals.

The bridge takes RCX, RDX, R8 and R9 from x9…12. It returns RAX in x8. If a
handler can reject the call, it keeps the state to resume it.
AAPCS64 preserves only d8…15. The XMMs can stay in Cpu until the next
vector region. The upper YMM halves remain in Cpu between regions.
The 656-byte host frame stores the state and the exit at SP+0 and +8,
the stack of 256 returns and its cursor at +192 and +200, the x87 helper at +208
416 bytes of work at +224 and the handoff to native imports at +640. The bridge restores FPCR and FPSR on exit.

On linked or mixed entries, the XMMs remain in Cpu until the first
SIMD region. The spill skips the bank if Cpu already has the current copy.

Each publication records its PC range, the exit and sites ordered by
index of the 4-byte ARM word from the entry. Each site gives the x64 IP
and the completed prefix. A preload points to the start of the pair.
The signal stores the fault and hands the IP in x0 to the spill. If SP+216 is
active on an access of a vector fragment, Cpu already contains the state
including the elements retired by gather. Otherwise the physical
registers are spilled. The VM retries at level 1 and removes the record on invalidation.

## Guest threads in parallel

With a second guest thread, each flight alternates between level 1 and the
optimized code instead of returning to the scheduler on each import or cold jump.
A native import reached from optimized code goes through the handoff
at SP+640. If the handler rejects it or there is a pending interrupted wait,
level 1 completes it. The x30 balance bounds the flight and serves as sampling. A
sampled block that crosses to level 1 is left requested for compilation on install.
`BLACK_N2_PARALLEL=0` restores the previous path.

The indirect target table has 8192 two-way buckets. A register jump
queries the table without a per-site cache. An indirect call keeps
one way per site ahead of the table.

With `BLACK_TSO=1`, scalar accesses of unknown alignment use LDAPR,
LDAPUR, STLR and STLUR instead of a barrier. An access that crosses 16 bytes
faults. The handler notes the x64 IP and the region is rebuilt with a barrier
only at that site. From 4096 sites on, the presumption is dropped.
`BLACK_TSO_ALIGNED=0` keeps the barrier on all of them.

PF and AF are only computed if some path reads them. At the end of each region,
up to 24 instructions are decoded after each exit, along both branches. Unknown
code or an exhausted search count as a read. CALL, RET and an indirect
jump discard PF and AF and preserve the other four. A fault may
deliver old PF and AF if the resumed path overwrites them.
`BLACK_N2_FLAGS=0` always computes them. This switch and the previous one are
part of the cache key. `tools/legion-cycle` accepts all three for an
A/B comparison.
