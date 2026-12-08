//! Clean-up of a finished module before it is written: the lowering emits
//! one instruction after another as the console code names them, and
//! nothing stands between it and the driver's compiler. Every pass here is
//! exact: the module computes the same values and has the same effects for
//! every input.
//!
//! - [`DEAD`]: instructions without an effect whose result nothing reads
//!   are left out (the lowering computes every dword of every register a
//!   console instruction writes; a guarded write reads the register's old
//!   value whether anything reads the new one or not).
//! - [`FOLD`]: integer arithmetic on constants is done here, and identities
//!   (`x + 0`, `x & -1`, a select between a value and itself, a cast there
//!   and back, a join of one value) give their operand. Float arithmetic is
//!   left alone: `x + 0.0` and `x * 1.0` are not `x` for every `x`.
//! - [`REUSE`]: an instruction without an effect whose operands are those
//!   of an earlier one that every path to it has run gives that one's
//!   result (a descriptor handle made again in each block, an index clamped
//!   again, a register read as a float again).
//! - [`FACTS`]: in the blocks only one side of a branch leads to, the
//!   branch's condition is that side's constant, and so is what the
//!   condition was made of (both terms of an `and` that held, the opposite
//!   comparison). The lowering branches on a lane's condition and then
//!   guards each instruction behind the branch with the same condition.
//! - [`LOADS`]: within a block, a read of the same place as an earlier read
//!   gives that one's result while no store, atomic, barrier or other call
//!   with an effect stands between them (another thread's unsynchronised
//!   store may fall between any two reads or before both: the title's code
//!   cannot tell which).
//! - [`FIXED`]: a read of a buffer the program cannot change gives the
//!   result of the same read in a block above it (one every path to it has
//!   run), as a value without an effect does: in a program that stores to
//!   no buffer, every buffer read; in any program, the reads of the host's
//!   own tables (the lists of view slots, the views' shifts and strides).
//!   The handles and bounds made from a slot so read are then one value
//!   for [`REUSE`]. A read whose first place is inside a branch or a loop
//!   stays there. Not by the view's kind alone: a program can hold a
//!   writable view of memory its read-only views lie in (one of the whole
//!   graphics heap, where its constants are).
//!
//! Which passes run is `emit::shader_opt()` (`LARP_SHADER_OPT`), part of
//! the translation and so of the shader cache's key.

use std::collections::HashMap;

use super::{
    Attr, Bin, Cast, Const, Func, MdDef, Module, Op, Term, Ty, TypeDef, V, for_each_operand, pred,
    successors,
};
use crate::emit::shader::{ROOT_CBV_SPACE, SLOT_SHIFTS, SLOT_STRIDES, SLOT_TABLES};

/// Dead-code elimination.
pub const DEAD: u32 = 1;
/// Constants folded, identities removed.
pub const FOLD: u32 = 2;
/// One instruction for one value.
pub const REUSE: u32 = 4;
/// What a branch taken says about its condition.
pub const FACTS: u32 = 8;
/// One read for one place within a block, while nothing is stored.
pub const LOADS: u32 = 16;
/// One read for one place of a buffer the program cannot change, over the
/// blocks above it.
pub const FIXED: u32 = 64;
/// Not a pass over the module: the lowering of a first-lane read in a
/// wave64 program run as two host waves skips the exchange that asks which
/// half has a lane where every lane is in EXEC (`lower.rs`,
/// `v_readfirstlane_b32`).
pub const FIRST: u32 = 32;
/// The passes over the module.
pub const MODULE: u32 = DEAD | FOLD | REUSE | FACTS | LOADS | FIXED;
/// Every pass.
pub const ALL: u32 = MODULE | FIRST;

/// What the instructions a module writes use, of the features a shader
/// declares by flag (the validator's "flags must match usage").
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Usage {
    /// A wave or quad operation.
    pub wave_ops: bool,
    /// A 64-bit integer, as a result or an operand.
    pub int64: bool,
    /// A typed load of several components from a UAV.
    pub typed_uav_loads: bool,
    /// A handle from the view heap.
    pub heap_views: bool,
    /// A handle from the sampler heap.
    pub heap_samplers: bool,
    /// A 64-bit atomic.
    pub atomic64: bool,
}

/// What makes two instructions without an effect the same value.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Key {
    Bin(u8, u8, V, V),
    Cast(u8, Ty, V),
    Cmp(u8, V, V),
    Select(V, V, V),
    Extract(V, u32),
    Call(u32, Vec<V>),
    Gep(Ty, V, Vec<V>),
    Load(V),
}

/// Unsigned range and known-zero bit summary for 32-bit integers (`opt_v2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct IntInfo {
    /// Bit `k` is 1 when bit `k` of the runtime value is known to be 0.
    zeros: u32,
    /// Inclusive unsigned upper bound.
    max: u32,
}

impl IntInfo {
    const UNKNOWN: Self = Self {
        zeros: 0,
        max: u32::MAX,
    };

    fn exact(k: u32) -> Self {
        Self { zeros: !k, max: k }
    }

    fn join(a: Self, b: Self) -> Self {
        Self {
            zeros: a.zeros & b.zeros,
            max: a.max.max(b.max),
        }
    }

    fn normalized(self) -> Self {
        let max = self.max.min(!self.zeros);
        let mask_hi = u32::MAX.checked_shr(max.leading_zeros()).unwrap_or(0);
        let zeros = self.zeros | !mask_hi;
        Self { zeros, max }
    }
}

/// Memory/side-effect domain invalidated by an [`Effect::Writes`] instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WriteDomain {
    None,
    Lds,
    Res,
    Lanes,
    LdsAndRes,
    All,
}

/// The blocks reached from the entry, each after the blocks that dominate
/// it, and each block's children in the dominator tree.
struct Tree {
    order: Vec<usize>,
    children: Vec<Vec<usize>>,
    /// Per block: the reached blocks that branch to it, once per edge.
    preds: Vec<Vec<usize>>,
}

/// The comparison that holds exactly when `p` does not (floats 0-15,
/// integers 32-41).
fn opposite(p: u8) -> u8 {
    match p {
        0..=15 => 15 - p,
        pred::EQ => pred::NE,
        pred::NE => pred::EQ,
        pred::IUGT => pred::IULE,
        pred::IULE => pred::IUGT,
        pred::IUGE => pred::IULT,
        pred::IULT => pred::IUGE,
        pred::SGT => pred::SLE,
        pred::SLE => pred::SGT,
        pred::SGE => pred::SLT,
        _ => pred::SGE,
    }
}

/// What holds in the block being walked: values that are a known bit there,
/// and comparisons (by their operands) with a known outcome.
#[derive(Default)]
struct Facts {
    bits: HashMap<V, bool>,
    compares: HashMap<(u8, V, V), bool>,
}

/// The facts a block added, to forget when its part of the tree is done.
#[derive(Default)]
struct Learned {
    bits: Vec<V>,
    compares: Vec<(u8, V, V)>,
}

fn mask(bits: u32) -> u64 {
    if bits >= 64 { !0 } else { (1 << bits) - 1 }
}

/// `x` of `bits` bits as a signed number.
fn signed(bits: u32, x: u64) -> i64 {
    if bits < 64 && x >> (bits - 1) & 1 != 0 {
        (x | !mask(bits)) as i64
    } else {
        x as i64
    }
}

/// What `v` stands for after the replacements so far.
fn resolve(repl: &[Option<V>], mut v: V) -> V {
    while let V::Inst(i) = v {
        match repl[i as usize] {
            Some(r) => v = r,
            None => break,
        }
    }
    v
}

/// Replaces every value `op` reads by `f` of it.
fn map_operands(op: &mut Op, mut f: impl FnMut(V) -> V) {
    match op {
        Op::Bin(_, a, b) | Op::Cmp(_, a, b) | Op::Store(a, b) | Op::AtomicRmw(_, a, b) => {
            *a = f(*a);
            *b = f(*b);
        }
        Op::Cast(_, v) | Op::Extract(v, _) | Op::Load(v) => *v = f(*v),
        Op::Select(a, b, c) | Op::CmpXchg(a, b, c) => {
            *a = f(*a);
            *b = f(*b);
            *c = f(*c);
        }
        Op::Call(_, args) => args.iter_mut().for_each(|a| *a = f(*a)),
        Op::Phi(inc) => inc.iter_mut().for_each(|x| x.0 = f(x.0)),
        Op::Gep(_, p, idx) => {
            *p = f(*p);
            idx.iter_mut().for_each(|i| *i = f(*i));
        }
    }
}

/// What a call does besides returning its result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Effect {
    /// Nothing, and the result depends on the arguments alone for the whole
    /// run of the shader (arithmetic, handles, inputs, constant buffers,
    /// resource sizes).
    Pure,
    /// Nothing, but the result depends on memory a store may change
    /// (buffer and texture reads).
    Reads,
    /// Nothing, but the result depends on which lanes run the instruction
    /// (wave and quad operations).
    Lanes,
    /// Stores, atomics, barriers, outputs, discards: always kept.
    Writes,
}

pub(super) fn effect(f: &Func) -> Effect {
    let name = f.name.strip_prefix("dx.op.").unwrap_or(&f.name);
    match f.attr {
        Some(Attr::ReadNone) => Effect::Pure,
        // A shader cannot write a constant buffer or resize a resource.
        Some(Attr::ReadOnly)
            if name.starts_with("cbufferLoadLegacy") || name.starts_with("getDimensions") =>
        {
            Effect::Pure
        }
        Some(Attr::ReadOnly) if name.starts_with("wave") => Effect::Lanes,
        Some(Attr::ReadOnly) => Effect::Reads,
        // Declared with the attribute of calls that have effects, and have
        // none: they read the other lanes' values.
        _ if name.starts_with("wave") || name.starts_with("quad") => Effect::Lanes,
        _ => Effect::Writes,
    }
}

impl Module {
    /// Runs the clean-up passes named in `passes` ([`ALL`]: every one).
    pub(crate) fn optimise(&mut self, passes: u32) {
        if passes & (FOLD | REUSE | FACTS | LOADS | FIXED) != 0 {
            // Values merged in one round can make two joins the same in
            // the next (a loop's registers that only go round), and a
            // branch that goes one way leaves blocks with one way in.
            let rounds = if crate::emit::opt_v2_bit(crate::emit::OPT_V2_OPT_SIMPLIFY) { 8 } else { 4 };
            for _ in 0..rounds {
                let mut changed = self.merge(passes);
                if passes & FOLD != 0 {
                    changed |= self.prune();
                }
                if !changed {
                    break;
                }
            }
            if passes & LOADS != 0 && crate::emit::opt_v2_bit(crate::emit::OPT_V2_OPT_VEC_LOADS) && self.vectorize_raw_loads() {
                self.merge(passes);
                if passes & FOLD != 0 {
                    self.prune();
                }
            }
        }
        if passes & DEAD != 0 {
            self.drop_dead();
        }
    }

    /// Per function: what a call of it does.
    pub(super) fn effects(&self) -> Vec<Effect> {
        self.funcs.iter().map(effect).collect()
    }

    /// The blocks reached from the entry.
    pub(super) fn reached(&self) -> Vec<bool> {
        let mut seen = vec![false; self.blocks.len()];
        if self.blocks.is_empty() {
            return seen;
        }
        let mut stack = vec![0usize];
        seen[0] = true;
        while let Some(b) = stack.pop() {
            for &s in successors(self.blocks[b].term).iter() {
                if !seen[s] {
                    seen[s] = true;
                    stack.push(s);
                }
            }
        }
        seen
    }

    fn dominator_tree(&self) -> Tree {
        let n = self.blocks.len();
        let succs = |b: usize| successors(self.blocks[b].term);
        // Reverse postorder, as `write` lays the blocks out.
        let mut seen = vec![false; n];
        let mut post = Vec::new();
        let mut stack = vec![(0usize, 0usize)];
        seen[0] = true;
        while let Some(top) = stack.last_mut() {
            let (b, k) = *top;
            top.1 += 1;
            match succs(b).get(k) {
                Some(&s) if !seen[s] => {
                    seen[s] = true;
                    stack.push((s, 0));
                }
                Some(_) => {}
                None => {
                    post.push(b);
                    stack.pop();
                }
            }
        }
        post.reverse();
        let order = post;
        let mut number = vec![usize::MAX; n];
        for (k, &b) in order.iter().enumerate() {
            number[b] = k;
        }
        let mut preds = vec![Vec::new(); n];
        for &b in &order {
            for &s in succs(b).iter() {
                preds[s].push(b);
            }
        }
        // Immediate dominators (Cooper, Harvey and Kennedy's iteration).
        let mut idom = vec![usize::MAX; n];
        idom[0] = 0;
        let mut changed = true;
        while changed {
            changed = false;
            for &b in &order[1..] {
                let mut new = usize::MAX;
                for &p in &preds[b] {
                    if idom[p] == usize::MAX {
                        continue;
                    }
                    if new == usize::MAX {
                        new = p;
                        continue;
                    }
                    let (mut x, mut y) = (p, new);
                    while x != y {
                        while number[x] > number[y] {
                            x = idom[x];
                        }
                        while number[y] > number[x] {
                            y = idom[y];
                        }
                    }
                    new = x;
                }
                if idom[b] != new {
                    idom[b] = new;
                    changed = true;
                }
            }
        }
        let mut children = vec![Vec::new(); n];
        for &b in &order[1..] {
            children[idom[b]].push(b);
        }
        Tree {
            order,
            children,
            preds,
        }
    }

    /// Notes that `v` (an i1) is `holds` in the block being walked, and what
    /// follows from it for the values `v` was made of.
    fn learn(&self, v: V, holds: bool, facts: &mut Facts, learned: &mut Learned, depth: u32) {
        let V::Inst(i) = v else { return };
        if facts.bits.contains_key(&v) {
            return;
        }
        facts.bits.insert(v, holds);
        learned.bits.push(v);
        if depth == 0 {
            return;
        }
        match self.insts[i as usize].op {
            // Both terms of an `and` that holds hold; neither of an `or`
            // that does not.
            Op::Bin(Bin::And, a, b) if holds => {
                self.learn(a, true, facts, learned, depth - 1);
                self.learn(b, true, facts, learned, depth - 1);
            }
            Op::Bin(Bin::Or, a, b) if !holds => {
                self.learn(a, false, facts, learned, depth - 1);
                self.learn(b, false, facts, learned, depth - 1);
            }
            Op::Bin(Bin::Xor, a, b) => {
                let (x, k) = match (self.int_k(a), self.int_k(b)) {
                    (None, Some((1, k))) => (a, k),
                    (Some((1, k)), None) => (b, k),
                    _ => return,
                };
                self.learn(x, holds != (k != 0), facts, learned, depth - 1);
            }
            // The opposite comparison of the same operands.
            Op::Cmp(p, a, b) => {
                let key = (opposite(p), a, b);
                if let std::collections::hash_map::Entry::Vacant(e) = facts.compares.entry(key) {
                    e.insert(!holds);
                    learned.compares.push(key);
                }
            }
            _ => {}
        }
    }

    fn int_bits(&self, ty: Ty) -> Option<u32> {
        match self.types[ty.0 as usize] {
            TypeDef::Int(bits) => Some(bits),
            _ => None,
        }
    }

    /// An integer constant's width and value (the bits of that width).
    fn int_k(&self, v: V) -> Option<(u32, u64)> {
        let V::Const(i) = v else { return None };
        let (ty, Const::Int(x)) = &self.consts[i as usize] else {
            return None;
        };
        let bits = self.int_bits(*ty)?;
        Some((bits, *x as u64 & mask(bits)))
    }

    /// The constant `x` of the integer type `ty`, kept sign-extended as
    /// [`Module::i32`] and [`Module::bool`] keep theirs.
    fn k(&mut self, ty: Ty, bits: u32, x: u64) -> V {
        self.int_const(ty, signed(bits, x & mask(bits)))
    }

    /// The value instruction `i` is known to have without it, if any: a
    /// constant or an earlier value. May instead give `i` simpler operands
    /// (`changed` says so).
    fn simplify(&mut self, i: u32, infos: &[IntInfo], changed: &mut bool) -> Option<V> {
        let opt_v2 = crate::emit::opt_v2_bit(crate::emit::OPT_V2_OPT_SIMPLIFY);
        let ty = self.insts[i as usize].ty;
        let flags = self.insts[i as usize].flags;
        match self.insts[i as usize].op.clone() {
            Op::Bin(op, a, b) => {
                if opt_v2 && matches!(self.types[ty.0 as usize], TypeDef::Float) {
                    let neg_of = |v: V| -> Option<V> {
                        let V::Inst(j) = v else { return None };
                        let inner = &self.insts[j as usize];
                        if inner.flags != flags {
                            return None;
                        }
                        let Op::Bin(Bin::Sub, z, x) = inner.op else {
                            return None;
                        };
                        let V::Const(c) = z else { return None };
                        matches!(self.consts[c as usize].1, Const::Float(0x8000_0000)).then_some(x)
                    };
                    let is_neg_zero = |v: V| -> bool {
                        let V::Const(c) = v else { return false };
                        matches!(self.consts[c as usize].1, Const::Float(0x8000_0000))
                    };
                    match op {
                        Bin::Sub if is_neg_zero(a) => {
                            if let Some(x) = neg_of(b) {
                                return Some(x);
                            }
                        }
                        Bin::Sub => {
                            if let Some(nb) = neg_of(b) {
                                self.insts[i as usize].op = Op::Bin(Bin::Add, a, nb);
                                *changed = true;
                                return None;
                            }
                        }
                        Bin::Add => {
                            if let Some(nb) = neg_of(b) {
                                self.insts[i as usize].op = Op::Bin(Bin::Sub, a, nb);
                                *changed = true;
                                return None;
                            }
                            if let Some(na) = neg_of(a) {
                                self.insts[i as usize].op = Op::Bin(Bin::Sub, b, na);
                                *changed = true;
                                return None;
                            }
                        }
                        _ => {}
                    }
                    return None;
                }
                // Floats: `x + 0.0`, `x * 1.0` and the like are not `x` for
                // every `x` (a negative zero, a signalling NaN).
                let bits = self.int_bits(ty)?;
                let (ka, kb) = (self.int_k(a).map(|k| k.1), self.int_k(b).map(|k| k.1));
                let all = mask(bits);
                if let (Some(x), Some(y)) = (ka, kb) {
                    // A shift by the width or more and a division by zero
                    // have no defined result: left as they are.
                    let amount = u32::try_from(y).ok().filter(|&y| y < bits);
                    let r = match op {
                        Bin::Add => x.wrapping_add(y),
                        Bin::Sub => x.wrapping_sub(y),
                        Bin::Mul => x.wrapping_mul(y),
                        Bin::And => x & y,
                        Bin::Or => x | y,
                        Bin::Xor => x ^ y,
                        Bin::Shl => x << amount?,
                        Bin::LShr => x >> amount?,
                        Bin::AShr => (signed(bits, x) >> amount?) as u64,
                        Bin::UDiv if y != 0 => x / y,
                        Bin::URem if y != 0 => x % y,
                        _ => return None,
                    };
                    return Some(self.k(ty, bits, r));
                }
                match (op, ka, kb) {
                    (
                        Bin::Add | Bin::Sub | Bin::Or | Bin::Xor | Bin::Shl | Bin::LShr | Bin::AShr,
                        _,
                        Some(0),
                    ) => Some(a),
                    (Bin::Add | Bin::Or | Bin::Xor, Some(0), _) => Some(b),
                    (Bin::Mul | Bin::UDiv, _, Some(1)) => Some(a),
                    (Bin::Mul, Some(1), _) => Some(b),
                    (Bin::Mul | Bin::And, _, Some(0)) => Some(b),
                    (Bin::Mul | Bin::And, Some(0), _) => Some(a),
                    (Bin::And, _, Some(m)) if m == all => Some(a),
                    (Bin::And, Some(m), _) if m == all => Some(b),
                    (Bin::Or, _, Some(m)) if m == all => Some(b),
                    (Bin::Or, Some(m), _) if m == all => Some(a),
                    (Bin::And | Bin::Or, _, _) if a == b => Some(a),
                    _ => None,
                }
            }
            Op::Cmp(p, a, b) if p <= pred::TRUE => {
                // Two float constants compare one way (`v_mul_legacy` asks
                // whether its constant factor is zero).
                let (V::Const(x), V::Const(y)) = (a, b) else {
                    return None;
                };
                let (Const::Float(x), Const::Float(y)) =
                    (&self.consts[x as usize].1, &self.consts[y as usize].1)
                else {
                    return None;
                };
                let (x, y) = (f32::from_bits(*x), f32::from_bits(*y));
                let unordered = x.is_nan() || y.is_nan();
                // Bits 0-2 of a predicate: equal, greater, less; bit 3:
                // or unordered.
                let holds = if unordered {
                    p & 8 != 0
                } else {
                    (p & 1 != 0 && x == y) || (p & 2 != 0 && x > y) || (p & 4 != 0 && x < y)
                };
                Some(self.bool(holds))
            }
            Op::Cmp(p, a, b) => {
                if !(pred::EQ..=pred::SLE).contains(&p) {
                    return None;
                }
                let holds = |x: u64, y: u64, bits: u32| {
                    let (sx, sy) = (signed(bits, x), signed(bits, y));
                    match p {
                        pred::EQ => x == y,
                        pred::NE => x != y,
                        pred::IUGT => x > y,
                        pred::IUGE => x >= y,
                        pred::IULT => x < y,
                        pred::IULE => x <= y,
                        pred::SGT => sx > sy,
                        pred::SGE => sx >= sy,
                        pred::SLT => sx < sy,
                        _ => sx <= sy,
                    }
                };
                if let (Some((bits, x)), Some((_, y))) = (self.int_k(a), self.int_k(b)) {
                    return Some(self.bool(holds(x, y, bits)));
                }
                if a == b {
                    return Some(self.bool(holds(0, 0, 32)));
                }
                // A bit widened and tested again is the bit.
                if p == pred::NE
                    && self.int_k(b).is_some_and(|k| k.1 == 0)
                    && let V::Inst(z) = a
                    && let Op::Cast(Cast::ZExt, x) = self.insts[z as usize].op
                    && self.type_of(x) == ty
                {
                    return Some(x);
                }
                if opt_v2 && matches!(p, pred::EQ | pred::NE) {
                    let fold_sel = |sel_v: V, k_v: V| -> Option<(bool, bool, V)> {
                        let V::Inst(si) = sel_v else { return None };
                        let Op::Select(c, t, f) = self.insts[si as usize].op else {
                            return None;
                        };
                        let (_, k1) = self.int_k(t)?;
                        let (_, k2) = self.int_k(f)?;
                        let (_, k3) = self.int_k(k_v)?;
                        let th = if p == pred::EQ { k1 == k3 } else { k1 != k3 };
                        let fh = if p == pred::EQ { k2 == k3 } else { k2 != k3 };
                        Some((th, fh, c))
                    };
                    if let Some((th, fh, c)) = fold_sel(a, b).or_else(|| fold_sel(b, a)) {
                        match (th, fh) {
                            (true, true) => return Some(self.bool(true)),
                            (false, false) => return Some(self.bool(false)),
                            (true, false) => return Some(c),
                            (false, true) => {
                                let t = self.bool(true);
                                self.insts[i as usize].op = Op::Bin(Bin::Xor, c, t);
                                *changed = true;
                                return None;
                            }
                        }
                    }
                }
                None
            }
            Op::Select(mut c, mut t, mut f) => {
                if let Some((_, c)) = self.int_k(c) {
                    return Some(if c != 0 { t } else { f });
                }
                if self.int_bits(ty) == Some(1)
                    && self.int_k(t).is_some_and(|k| k.1 == 1)
                    && self.int_k(f).is_some_and(|k| k.1 == 0)
                {
                    return Some(c);
                }
                let mut inner = false;
                if opt_v2
                    && let V::Inst(ci) = c
                    && let Op::Bin(Bin::Xor, x, y) = self.insts[ci as usize].op
                {
                    let inverted = if self.int_k(y) == Some((1, 1)) {
                        Some(x)
                    } else if self.int_k(x) == Some((1, 1)) {
                        Some(y)
                    } else {
                        None
                    };
                    if let Some(nc) = inverted {
                        (c, t, f) = (nc, f, t);
                        inner = true;
                    }
                }
                // Under the same condition an inner select is one of its
                // operands (two guarded writes of one register in a row).
                while let V::Inst(x) = t
                    && let Op::Select(c2, t2, _) = self.insts[x as usize].op
                    && c2 == c
                {
                    (t, inner) = (t2, true);
                }
                while let V::Inst(x) = f
                    && let Op::Select(c2, _, f2) = self.insts[x as usize].op
                    && c2 == c
                {
                    (f, inner) = (f2, true);
                }
                if t == f {
                    return Some(t);
                }
                if self.int_bits(ty) == Some(1)
                    && self.int_k(t).is_some_and(|k| k.1 == 1)
                    && self.int_k(f).is_some_and(|k| k.1 == 0)
                {
                    return Some(c);
                }
                if inner {
                    self.insts[i as usize].op = Op::Select(c, t, f);
                    *changed = true;
                }
                None
            }
            Op::Cast(op, x) => {
                let from = self.type_of(x);
                let through = match x {
                    V::Inst(y) => match self.insts[y as usize].op {
                        Op::Cast(op2, z) => Some((op2, z)),
                        _ => None,
                    },
                    _ => None,
                };
                match op {
                    Cast::Bitcast => {
                        if from == ty {
                            return Some(x);
                        }
                        // There and back: the bits are the same.
                        if let Some((Cast::Bitcast, z)) = through
                            && self.type_of(z) == ty
                        {
                            return Some(z);
                        }
                        if opt_v2 {
                            let to_float = matches!(self.types[ty.0 as usize], TypeDef::Float);
                            let to_i32 = self.int_bits(ty) == Some(32);
                            let from_float = matches!(self.types[from.0 as usize], TypeDef::Float);
                            let from_i32 = self.int_bits(from) == Some(32);
                            if ((from_i32 && to_float) || (from_float && to_i32))
                                && let V::Inst(si) = x
                                && let Op::Select(c, a, b) = self.insts[si as usize].op
                            {
                                let mut as_ty = |v: V| -> Option<V> {
                                    match v {
                                        V::Inst(k) => match self.insts[k as usize].op {
                                            Op::Cast(Cast::Bitcast, inner)
                                                if self.type_of(inner) == ty =>
                                            {
                                                Some(inner)
                                            }
                                            _ => None,
                                        },
                                        V::Const(ci) => match self.consts[ci as usize].1 {
                                            Const::Int(bits) if to_float => {
                                                Some(self.f32(bits as u32))
                                            }
                                            Const::Float(bits) if to_i32 => {
                                                Some(self.int_const(ty, i64::from(bits as i32)))
                                            }
                                            Const::Undef => Some(self.undef(ty)),
                                            _ => None,
                                        },
                                        _ => None,
                                    }
                                };
                                if let (Some(fa), Some(fb)) = (as_ty(a), as_ty(b)) {
                                    if fa == fb {
                                        return Some(fa);
                                    }
                                    self.insts[i as usize].op = Op::Select(c, fa, fb);
                                    *changed = true;
                                    return None;
                                }
                            }
                        }
                        let V::Const(c) = x else { return None };
                        let to_float = matches!(self.types[ty.0 as usize], TypeDef::Float);
                        match self.consts[c as usize].1 {
                            Const::Int(bits) if to_float && self.int_bits(from) == Some(32) => {
                                Some(self.f32(bits as u32))
                            }
                            Const::Float(bits) if self.int_bits(ty) == Some(32) => {
                                Some(self.int_const(ty, i64::from(bits as i32)))
                            }
                            _ => None,
                        }
                    }
                    Cast::ZExt | Cast::SExt | Cast::Trunc => {
                        let to = self.int_bits(ty)?;
                        if let Some((bits, k)) = self.int_k(x) {
                            let k = if op == Cast::SExt {
                                signed(bits, k) as u64
                            } else {
                                k
                            };
                            return Some(self.k(ty, to, k));
                        }
                        // Widened and narrowed again.
                        if op == Cast::Trunc
                            && let Some((Cast::ZExt | Cast::SExt, z)) = through
                            && self.type_of(z) == ty
                        {
                            return Some(z);
                        }
                        None
                    }
                    _ => None,
                }
            }
            Op::Call(f, args) if opt_v2 => {
                let name = self.funcs[f as usize].name.as_str();
                if name == "dx.op.binary.i32" && args.len() == 3 {
                    let opcode = self.int_k(args[0])?.1;
                    let (a, b) = (args[1], args[2]);
                    if !matches!(opcode, 37..=40) {
                        return None;
                    }
                    if a == b {
                        return Some(a);
                    }
                    if let (Some((32, x)), Some((32, y))) = (self.int_k(a), self.int_k(b)) {
                        let (xu, yu) = (x as u32, y as u32);
                        let r = match opcode {
                            37 => (xu as i32).max(yu as i32) as u32,
                            38 => (xu as i32).min(yu as i32) as u32,
                            39 => xu.max(yu),
                            40 => xu.min(yu),
                            _ => unreachable!(),
                        };
                        return Some(self.i32(r));
                    }
                    if opcode == 40 {
                        if let Some((32, k)) = self.int_k(b) {
                            if k == 0 {
                                return Some(b);
                            }
                            if self.int_info(infos, a).max <= k as u32 {
                                return Some(a);
                            }
                        }
                        if let Some((32, k)) = self.int_k(a) {
                            if k == 0 {
                                return Some(a);
                            }
                            if self.int_info(infos, b).max <= k as u32 {
                                return Some(b);
                            }
                        }
                    } else if opcode == 39 {
                        if let Some((32, k)) = self.int_k(b) {
                            if k == 0 {
                                return Some(a);
                            }
                            if k as u32 == u32::MAX {
                                return Some(b);
                            }
                        }
                        if let Some((32, k)) = self.int_k(a) {
                            if k == 0 {
                                return Some(b);
                            }
                            if k as u32 == u32::MAX {
                                return Some(a);
                            }
                        }
                    }
                    return None;
                }
                if name == "dx.op.unaryBits.i32" && args.len() == 2 {
                    let opcode = self.int_k(args[0])?.1;
                    let (32, x) = self.int_k(args[1])? else {
                        return None;
                    };
                    let xu = x as u32;
                    let r = match opcode {
                        31 => xu.count_ones(),
                        32 => {
                            if xu == 0 {
                                u32::MAX
                            } else {
                                xu.trailing_zeros()
                            }
                        }
                        33 => {
                            if xu == 0 {
                                u32::MAX
                            } else {
                                xu.leading_zeros()
                            }
                        }
                        34 => {
                            if xu == 0 || xu == u32::MAX {
                                u32::MAX
                            } else {
                                let m = if (xu as i32) < 0 { !xu } else { xu };
                                m.leading_zeros()
                            }
                        }
                        _ => return None,
                    };
                    return Some(self.i32(r));
                }
                None
            }
            Op::Load(ptr) if opt_v2 => {
                let V::Inst(g) = ptr else { return None };
                let Op::Gep(_, V::Global(gid), idxs) = &self.insts[g as usize].op else {
                    return None;
                };
                if idxs.len() != 2 || self.int_k(idxs[0]).is_none_or(|k| k.1 != 0) {
                    return None;
                }
                let (_, idx) = self.int_k(idxs[1])?;
                let init = self.globals[*gid as usize].init?;
                let Const::Aggregate(elems) = &self.consts[init as usize].1 else {
                    return None;
                };
                let elem = *elems.get(usize::try_from(idx).ok()?)?;
                (self.consts[elem as usize].0 == ty).then_some(V::Const(elem))
            }
            _ => None,
        }
    }

    /// What kind of instruction `i` is for merging.
    fn class(&self, effects: &[Effect], i: u32) -> Effect {
        match &self.insts[i as usize].op {
            Op::Bin(..)
            | Op::Cast(..)
            | Op::Cmp(..)
            | Op::Select(..)
            | Op::Extract(..)
            | Op::Gep(..) => Effect::Pure,
            Op::Load(p) => {
                // A constant table reads the same whatever is stored.
                let base = match *p {
                    V::Inst(g) => match &self.insts[g as usize].op {
                        Op::Gep(_, base, _) => *base,
                        _ => *p,
                    },
                    _ => *p,
                };
                match base {
                    V::Global(g) if self.globals[g as usize].init.is_some() => Effect::Pure,
                    _ => Effect::Reads,
                }
            }
            Op::Store(..) | Op::AtomicRmw(..) | Op::CmpXchg(..) => Effect::Writes,
            Op::Phi(_) => Effect::Lanes,
            Op::Call(f, _) => effects[*f as usize],
        }
    }

    /// Whether the program holds a store to a buffer or an atomic (texture
    /// stores change no buffer).
    fn stores_to_buffers(&self) -> bool {
        self.blocks.iter().flat_map(|blk| &blk.body).any(|&i| {
            let Op::Call(f, _) = &self.insts[i as usize].op else {
                return false;
            };
            let name = self.funcs[*f as usize].name.as_str();
            let name = name.strip_prefix("dx.op.").unwrap_or(name);
            name.starts_with("bufferStore") || name.starts_with("rawBufferStore") || name.starts_with("atomic")
        })
    }

    /// Root binding slot in [`ROOT_CBV_SPACE`] for a class-0 SRV handle `h`, if statically known.
    fn root_srv_binding_slot(&self, h: V) -> Option<u32> {
        let call = |v: V, name: &str| -> Option<&[V]> {
            let V::Inst(a) = v else { return None };
            let Op::Call(f, args) = &self.insts[a as usize].op else {
                return None;
            };
            (self.funcs[*f as usize].name == name).then_some(&args[..])
        };
        let annotated = call(h, "dx.op.annotateHandle")?;
        let made = call(*annotated.get(1)?, "dx.op.createHandleFromBinding")?;
        let V::Const(bind) = *made.get(1)? else {
            return None;
        };
        let Const::Aggregate(fields) = &self.consts[bind as usize].1 else {
            return None;
        };
        let field = |n: usize| match self.consts[*fields.get(n)? as usize].1 {
            Const::Int(x) => Some(x as u64 & 0xffff_ffff),
            _ => None,
        };
        if field(2)? == u64::from(ROOT_CBV_SPACE) && field(3)? == 0 {
            u32::try_from(field(0)?).ok()
        } else {
            None
        }
    }

    /// True if `v` is an element loaded from the host's `SLOT_SHIFTS` root SRV table
    /// (always in `{0, 4, 8, 12}`).
    fn is_slot_shifts_val(&self, v: V) -> bool {
        let V::Inst(i) = v else { return false };
        let extract = match self.insts[i as usize].op {
            Op::Cast(Cast::Bitcast, V::Inst(ex)) => ex,
            Op::Extract(..) => i,
            _ => return false,
        };
        let Op::Extract(V::Inst(ld), ch) = self.insts[extract as usize].op else {
            return false;
        };
        if ch > 3 {
            return false;
        }
        let Op::Call(f, args) = &self.insts[ld as usize].op else {
            return false;
        };
        let fname = self.funcs[*f as usize].name.as_str();
        if fname != "dx.op.rawBufferLoad.f32" && fname != "dx.op.rawBufferLoad.i32" {
            return false;
        }
        args.get(1).and_then(|&h| self.root_srv_binding_slot(h)) == Some(u32::from(SLOT_SHIFTS))
    }

    fn int_info(&self, infos: &[IntInfo], v: V) -> IntInfo {
        match v {
            V::Const(_) => match self.int_k(v) {
                Some((bits, k)) if bits <= 32 => IntInfo::exact(k as u32),
                _ => IntInfo::UNKNOWN,
            },
            V::Inst(i) => infos[i as usize],
            _ => IntInfo::UNKNOWN,
        }
    }

    fn compute_int_info(&self, infos: &[IntInfo], i: u32) -> IntInfo {
        let inst = &self.insts[i as usize];
        if self.int_bits(inst.ty) != Some(32) {
            return IntInfo::UNKNOWN;
        }
        if self.is_slot_shifts_val(V::Inst(i)) {
            return IntInfo {
                zeros: !0xCu32,
                max: 12,
            }
            .normalized();
        }
        match &inst.op {
            Op::Bin(op, a, b) => {
                let ia = self.int_info(infos, *a);
                let ib = self.int_info(infos, *b);
                match op {
                    Bin::And => IntInfo {
                        zeros: ia.zeros | ib.zeros,
                        max: ia.max.min(ib.max),
                    },
                    Bin::Or | Bin::Xor => IntInfo {
                        zeros: ia.zeros & ib.zeros,
                        max: ia.max.saturating_add(ib.max),
                    },
                    Bin::LShr => {
                        let Some((32, s)) = self.int_k(*b) else {
                            return IntInfo::UNKNOWN;
                        };
                        let Ok(s) = u32::try_from(s) else {
                            return IntInfo::UNKNOWN;
                        };
                        if s >= 32 {
                            return IntInfo::UNKNOWN;
                        }
                        let hi = if s == 0 { 0 } else { !0u32 << (32 - s) };
                        IntInfo {
                            zeros: (ia.zeros >> s) | hi,
                            max: ia.max >> s,
                        }
                    }
                    Bin::Shl => {
                        let Some((32, s)) = self.int_k(*b) else {
                            return IntInfo::UNKNOWN;
                        };
                        let Ok(s) = u32::try_from(s) else {
                            return IntInfo::UNKNOWN;
                        };
                        if s >= 32 {
                            return IntInfo::UNKNOWN;
                        }
                        let lo = if s == 0 { 0 } else { (1u32 << s) - 1 };
                        IntInfo {
                            zeros: (ia.zeros << s) | lo,
                            max: u32::try_from(u64::from(ia.max) << s).unwrap_or(u32::MAX),
                        }
                    }
                    Bin::Add => {
                        let tz = ia.zeros.trailing_ones().min(ib.zeros.trailing_ones());
                        let lo = if tz >= 32 { u32::MAX } else { (1u32 << tz) - 1 };
                        IntInfo {
                            zeros: lo,
                            max: ia.max.saturating_add(ib.max),
                        }
                    }
                    Bin::Mul => {
                        let tz = ia
                            .zeros
                            .trailing_ones()
                            .saturating_add(ib.zeros.trailing_ones())
                            .min(32);
                        let lo = if tz >= 32 { u32::MAX } else { (1u32 << tz) - 1 };
                        IntInfo {
                            zeros: lo,
                            max: ia.max.saturating_mul(ib.max),
                        }
                    }
                    Bin::UDiv => {
                        let Some((32, d)) = self.int_k(*b) else {
                            return IntInfo::UNKNOWN;
                        };
                        let d = d as u32;
                        if d == 0 {
                            return IntInfo::UNKNOWN;
                        }
                        IntInfo {
                            zeros: 0,
                            max: ia.max / d,
                        }
                    }
                    Bin::URem => {
                        let Some((32, d)) = self.int_k(*b) else {
                            return IntInfo::UNKNOWN;
                        };
                        let d = d as u32;
                        if d == 0 {
                            return IntInfo::UNKNOWN;
                        }
                        IntInfo {
                            zeros: 0,
                            max: ia.max.min(d - 1),
                        }
                    }
                    _ => IntInfo::UNKNOWN,
                }
                .normalized()
            }
            Op::Cast(Cast::ZExt, x) => {
                if let Some(from_bits) = self.int_bits(self.type_of(*x))
                    && from_bits < 32
                {
                    let m = (1u32 << from_bits) - 1;
                    IntInfo { zeros: !m, max: m }.normalized()
                } else {
                    IntInfo::UNKNOWN
                }
            }
            Op::Select(_, t, f) => {
                IntInfo::join(self.int_info(infos, *t), self.int_info(infos, *f)).normalized()
            }
            Op::Call(f, args) => {
                let name = self.funcs[*f as usize].name.as_str();
                if name == "dx.op.binary.i32" && args.len() == 3 {
                    let Some((_, op)) = self.int_k(args[0]) else {
                        return IntInfo::UNKNOWN;
                    };
                    let ia = self.int_info(infos, args[1]);
                    let ib = self.int_info(infos, args[2]);
                    match op {
                        40 => IntInfo {
                            zeros: ia.zeros & ib.zeros,
                            max: ia.max.min(ib.max),
                        }
                        .normalized(),
                        39 => IntInfo {
                            zeros: ia.zeros & ib.zeros,
                            max: ia.max.max(ib.max),
                        }
                        .normalized(),
                        _ => IntInfo::UNKNOWN,
                    }
                } else if name == "dx.op.unaryBits.i32" && args.len() == 2 {
                    if self.int_k(args[0]).is_some_and(|k| k.1 == 31) {
                        IntInfo {
                            zeros: !63u32,
                            max: 32,
                        }
                        .normalized()
                    } else {
                        IntInfo::UNKNOWN
                    }
                } else {
                    IntInfo::UNKNOWN
                }
            }
            _ => IntInfo::UNKNOWN,
        }
    }

    fn write_domain(&self, i: u32) -> WriteDomain {
        match &self.insts[i as usize].op {
            Op::Store(..) | Op::AtomicRmw(..) | Op::CmpXchg(..) => WriteDomain::Lds,
            Op::Call(f, _) => {
                let name = self.funcs[*f as usize].name.as_str();
                let name = name.strip_prefix("dx.op.").unwrap_or(name);
                if name.starts_with("storeOutput")
                    || name.starts_with("storeVertexOutput")
                    || name.starts_with("storePrimitiveOutput")
                    || name.starts_with("emitIndices")
                    || name.starts_with("setMeshOutputCounts")
                    || name.starts_with("emitStream")
                    || name.starts_with("cutStream")
                    || name.starts_with("emitThenCutStream")
                    || name.starts_with("storePatchConstant")
                {
                    WriteDomain::None
                } else if name == "discard" {
                    WriteDomain::Lanes
                } else if name.starts_with("rawBufferStore")
                    || name.starts_with("bufferStore")
                    || name.starts_with("textureStore")
                    || name.starts_with("atomicBinOp")
                    || name.starts_with("atomicCompareExchange")
                {
                    WriteDomain::Res
                } else if name == "barrier" {
                    WriteDomain::LdsAndRes
                } else {
                    WriteDomain::All
                }
            }
            _ => WriteDomain::None,
        }
    }

    /// [`FIXED`]: whether `i` reads a buffer the program cannot change:
    /// any buffer read where the program stores to none (`every`), else a
    /// read of one of the host's own tables, which no view of the title's
    /// lies in.
    fn fixed_read(&self, i: u32, every: bool) -> bool {
        let Op::Call(f, args) = &self.insts[i as usize].op else {
            return false;
        };
        let name = self.funcs[*f as usize].name.as_str();
        let name = name.strip_prefix("dx.op.").unwrap_or(name);
        if !(name.starts_with("rawBufferLoad") || name.starts_with("bufferLoad")) {
            return false;
        }
        if every {
            return true;
        }
        let tables = [SLOT_TABLES, SLOT_SHIFTS, SLOT_STRIDES].map(u32::from);
        args.get(1)
            .and_then(|&h| self.root_srv_binding_slot(h))
            .is_some_and(|slot| tables.contains(&slot))
    }

    fn key(&self, i: u32) -> Option<Key> {
        let inst = &self.insts[i as usize];
        Some(match &inst.op {
            Op::Bin(op, a, b) => {
                // Integer sums, products and bit operations whichever way
                // round; float ones as written (which NaN an operation of
                // two NaNs gives is the hardware's choice by operand).
                let commutes = matches!(op, Bin::Add | Bin::Mul | Bin::And | Bin::Or | Bin::Xor)
                    && self.int_bits(inst.ty).is_some();
                let (a, b) = if commutes && b < a {
                    (*b, *a)
                } else {
                    (*a, *b)
                };
                Key::Bin(*op as u8, inst.flags, a, b)
            }
            Op::Cast(op, v) => Key::Cast(*op as u8, inst.ty, *v),
            Op::Cmp(p, a, b) => Key::Cmp(*p, *a, *b),
            Op::Select(c, t, f) => Key::Select(*c, *t, *f),
            Op::Extract(a, n) => Key::Extract(*a, *n),
            Op::Call(f, args) => Key::Call(*f, args.clone()),
            Op::Gep(ty, p, idx) => Key::Gep(*ty, *p, idx.clone()),
            Op::Load(p) => Key::Load(*p),
            _ => return None,
        })
    }

    /// [`FOLD`], [`REUSE`], [`FACTS`], [`LOADS`] and [`FIXED`]: one walk over the
    /// dominator tree. Returns whether anything changed.
    fn merge(&mut self, passes: u32) -> bool {
        if self.blocks.is_empty() {
            return false;
        }
        let effects = self.effects();
        let tree = self.dominator_tree();
        let opt_simplify = crate::emit::opt_v2_bit(crate::emit::OPT_V2_OPT_SIMPLIFY);
        let opt_domains = crate::emit::opt_v2_bit(crate::emit::OPT_V2_OPT_DOMAINS_LDS);
        let fixed = (passes & FIXED != 0).then(|| !self.stores_to_buffers());
        let mut repl: Vec<Option<V>> = vec![None; self.insts.len()];
        let mut infos = vec![IntInfo::UNKNOWN; self.insts.len()];
        let mut changed = false;
        // Joins of one value: until none is left (one gone can leave
        // another with one value).
        if passes & FOLD != 0 {
            let mut again = true;
            while again {
                again = false;
                for &b in &tree.order {
                    for &p in &self.blocks[b].phis {
                        if repl[p as usize].is_some() {
                            continue;
                        }
                        let Op::Phi(incoming) = &self.insts[p as usize].op else {
                            continue;
                        };
                        let mut one = None;
                        let mut same = true;
                        for &(v, _) in incoming {
                            let v = resolve(&repl, v);
                            if v == V::Inst(p) {
                                continue;
                            }
                            match one {
                                None => one = Some(v),
                                Some(o) if o == v => {}
                                Some(_) => same = false,
                            }
                        }
                        if let (true, Some(v)) = (same, one) {
                            repl[p as usize] = Some(v);
                            again = true;
                            changed = true;
                        }
                    }
                }
            }
        }
        // The values every path to the block being walked has computed
        // (those of the blocks above it in the tree, and its own so far).
        let mut known: HashMap<Key, V> = HashMap::new();
        // The reads of the block being walked since its last store in that domain.
        let mut lds_read: HashMap<Key, V> = HashMap::new();
        let mut res_read: HashMap<Key, V> = HashMap::new();
        let mut lane_read: HashMap<Key, V> = HashMap::new();
        let mut facts = Facts::default();
        let (yes, no) = (self.bool(true), self.bool(false));
        enum Step {
            Enter(usize),
            Leave(Vec<Key>, Learned),
        }
        let mut steps = vec![Step::Enter(0)];
        while let Some(step) = steps.pop() {
            let b = match step {
                Step::Enter(b) => b,
                Step::Leave(keys, learned) => {
                    for k in keys {
                        known.remove(&k);
                    }
                    for v in learned.bits {
                        facts.bits.remove(&v);
                    }
                    for k in learned.compares {
                        facts.compares.remove(&k);
                    }
                    continue;
                }
            };
            let mut added = Vec::new();
            // Reached from one block alone, by one side of its branch: the
            // condition is that side's, here and in every block below.
            let mut learned = Learned::default();
            if passes & FACTS != 0
                && let [p] = tree.preds[b][..]
                && let Some(Term::CondBr(c, t, f)) = self.blocks[p].term
                && t != f
            {
                self.learn(resolve(&repl, c), b == t, &mut facts, &mut learned, 8);
            }
            let known_bit = |facts: &Facts, v: V| match facts.bits.get(&v) {
                Some(true) => yes,
                Some(false) => no,
                None => v,
            };
            lds_read.clear();
            res_read.clear();
            lane_read.clear();
            // Two joins of the same values from the same blocks are one.
            if passes & REUSE != 0 && self.blocks[b].phis.len() > 1 {
                let mut joins: HashMap<Vec<(usize, V)>, V> = HashMap::new();
                for &p in &self.blocks[b].phis {
                    if repl[p as usize].is_some() {
                        continue;
                    }
                    let ty = self.insts[p as usize].ty;
                    let Op::Phi(incoming) = &self.insts[p as usize].op else {
                        continue;
                    };
                    let mut key: Vec<(usize, V)> = incoming
                        .iter()
                        .map(|&(v, from)| (from, resolve(&repl, v)))
                        .collect();
                    key.sort();
                    // The type too: an undefined value of one type is not
                    // that of another.
                    key.push((ty.0 as usize, V::Global(u32::MAX)));
                    match joins.get(&key) {
                        Some(&first) => {
                            repl[p as usize] = Some(first);
                            changed = true;
                        }
                        None => {
                            joins.insert(key, V::Inst(p));
                        }
                    }
                }
            }
            let body = std::mem::take(&mut self.blocks[b].body);
            let mut kept = Vec::with_capacity(body.len());
            for i in body {
                map_operands(&mut self.insts[i as usize].op, |v| {
                    let v = resolve(&repl, v);
                    let bit = known_bit(&facts, v);
                    changed |= bit != v;
                    bit
                });
                if let Op::Cmp(p, x, y) = self.insts[i as usize].op
                    && let Some(&holds) = facts.compares.get(&(p, x, y))
                {
                    repl[i as usize] = Some(if holds { yes } else { no });
                    changed = true;
                    continue;
                }
                if passes & FOLD != 0
                    && let Some(v) = self.simplify(i, &infos, &mut changed)
                {
                    repl[i as usize] = Some(v);
                    changed = true;
                    continue;
                }
                if opt_simplify {
                    infos[i as usize] = self.compute_int_info(&infos, i);
                }
                let class = self.class(&effects, i);
                let unchanging = match class {
                    Effect::Pure => passes & REUSE != 0,
                    Effect::Reads => fixed.is_some_and(|every| self.fixed_read(i, every)),
                    _ => false,
                };
                if unchanging && let Some(key) = self.key(i) {
                    if let Some(&first) = known.get(&key) {
                        repl[i as usize] = Some(first);
                        changed = true;
                        continue;
                    }
                    known.insert(key.clone(), V::Inst(i));
                    added.push(key);
                }
                // Reads of memory, and wave operations (the same lanes run
                // the whole block): the block's own earlier one.
                if passes & LOADS != 0
                    && matches!(class, Effect::Reads | Effect::Lanes)
                    && let Some(key) = self.key(i)
                {
                    let cache = if !opt_domains {
                        &mut res_read
                    } else if matches!(self.insts[i as usize].op, Op::Load(..)) {
                        &mut lds_read
                    } else if class == Effect::Lanes {
                        &mut lane_read
                    } else {
                        &mut res_read
                    };
                    if let Some(&first) = cache.get(&key)
                        && self.type_of(first) == self.insts[i as usize].ty
                    {
                        repl[i as usize] = Some(first);
                        changed = true;
                        continue;
                    }
                    cache.insert(key, V::Inst(i));
                }
                if class == Effect::Writes {
                    if opt_domains {
                        match self.write_domain(i) {
                            WriteDomain::None => {}
                            WriteDomain::Lds => {
                                lds_read.clear();
                                if let Op::Store(ptr, val) = self.insts[i as usize].op {
                                    lds_read.insert(Key::Load(ptr), val);
                                }
                            }
                            WriteDomain::Res => res_read.clear(),
                            WriteDomain::Lanes => lane_read.clear(),
                            WriteDomain::LdsAndRes => {
                                lds_read.clear();
                                res_read.clear();
                            }
                            WriteDomain::All => {
                                lds_read.clear();
                                res_read.clear();
                                lane_read.clear();
                            }
                        }
                    } else {
                        res_read.clear();
                    }
                }
                kept.push(i);
            }
            self.blocks[b].body = kept;
            if let Some(Term::CondBr(c, t, f)) = self.blocks[b].term {
                let c = known_bit(&facts, resolve(&repl, c));
                self.blocks[b].term = Some(Term::CondBr(c, t, f));
            }
            steps.push(Step::Leave(added, learned));
            for &c in tree.children[b].iter().rev() {
                steps.push(Step::Enter(c));
            }
        }
        if !changed {
            return false;
        }
        // Everything that read a replaced value reads its replacement
        // (joins read values from blocks walked after them).
        for blk in &mut self.blocks {
            blk.phis.retain(|&p| repl[p as usize].is_none());
            if let Some(Term::CondBr(c, t, f)) = blk.term {
                blk.term = Some(Term::CondBr(resolve(&repl, c), t, f));
            }
        }
        let (blocks, insts) = (&self.blocks, &mut self.insts);
        for blk in blocks {
            for &i in blk.phis.iter().chain(&blk.body) {
                map_operands(&mut insts[i as usize].op, |v| resolve(&repl, v));
            }
        }
        true
    }

    /// Coalesces consecutive scalar `dx.op.rawBufferLoad.{f32,i32}` (`mask=1`,
    /// `align=4`, `Extract(_, 0)`-only uses) within store-free segments of a block
    /// into 2-, 3-, or 4-dword vector loads when non-wrapping and dominance hold.
    fn vectorize_raw_loads(&mut self) -> bool {
        if self.blocks.is_empty() {
            return false;
        }
        let effects = self.effects();
        let reached = self.reached();
        let tree = self.dominator_tree();
        let mut infos = vec![IntInfo::UNKNOWN; self.insts.len()];
        for &b in &tree.order {
            for &i in &self.blocks[b].body {
                infos[i as usize] = self.compute_int_info(&infos, i);
            }
        }
        let mut total_uses = vec![0u32; self.insts.len()];
        let mut extract0_uses: Vec<Vec<u32>> = vec![Vec::new(); self.insts.len()];
        for (b, blk) in self.blocks.iter().enumerate() {
            if !reached[b] {
                continue;
            }
            for &p in &blk.phis {
                for_each_operand(&self.insts[p as usize].op, |v| {
                    if let V::Inst(src) = v {
                        total_uses[src as usize] = total_uses[src as usize].saturating_add(1);
                    }
                });
            }
            for &id in &blk.body {
                let op = &self.insts[id as usize].op;
                if let Op::Extract(V::Inst(src), 0) = *op {
                    total_uses[src as usize] = total_uses[src as usize].saturating_add(1);
                    extract0_uses[src as usize].push(id);
                } else {
                    for_each_operand(op, |v| {
                        if let V::Inst(src) = v {
                            total_uses[src as usize] = total_uses[src as usize].saturating_add(1);
                        }
                    });
                }
            }
            if let Some(Term::CondBr(V::Inst(c), ..)) = blk.term {
                total_uses[c as usize] = total_uses[c as usize].saturating_add(1);
            }
        }

        #[derive(Clone, Copy)]
        struct Cand {
            id: u32,
            pos: usize,
            off: V,
            const_off: u32,
        }

        let mut changed = false;
        let mut removed = vec![false; self.insts.len()];

        for (b, is_reached) in reached.iter().enumerate() {
            if !*is_reached || self.blocks[b].body.is_empty() {
                continue;
            }
            let body_snapshot = self.blocks[b].body.clone();
            let mut pos_in_block: HashMap<u32, usize> = HashMap::with_capacity(body_snapshot.len());
            for (pos, &id) in body_snapshot.iter().enumerate() {
                pos_in_block.insert(id, pos);
            }

            let mut groups: HashMap<(u32, V, Option<V>, Option<V>), Vec<Cand>> = HashMap::new();

            let flush_segment = |module: &mut Module,
                                 groups: &mut HashMap<(u32, V, Option<V>, Option<V>), Vec<Cand>>,
                                 pos_in_block: &HashMap<u32, usize>,
                                 removed: &mut [bool],
                                 changed: &mut bool| {
                let mut drained: Vec<_> = groups.drain().collect();
                drained.sort_by_key(|(_, cands)| {
                    cands.iter().map(|c| c.pos).min().unwrap_or(usize::MAX)
                });
                for ((_, _, _, base), mut cands) in drained {
                    if cands.len() < 2 {
                        continue;
                    }
                    cands.sort_by_key(|c| (c.const_off, c.pos));
                    cands.dedup_by_key(|c| c.const_off);
                    let mut idx = 0;
                    while idx < cands.len() {
                        let c0 = cands[idx].const_off;
                        if !c0.is_multiple_of(4) {
                            idx += 1;
                            continue;
                        }
                        let mut max_len = 1usize;
                        let limit = 4.min(cands.len() - idx);
                        while max_len < limit {
                            let Some(expect) = c0.checked_add(4 * max_len as u32) else {
                                break;
                            };
                            if cands[idx + max_len].const_off != expect {
                                break;
                            }
                            max_len += 1;
                        }
                        let mut matched = false;
                        for len in (2..=max_len).rev() {
                            let span = 4 * (len as u32 - 1);
                            let no_wrap = match base {
                                None => c0.checked_add(span).is_some_and(|e| e <= 0x7FFF_FFB0),
                                Some(bv) => {
                                    let bi = module.int_info(&infos, bv);
                                    u64::from(bi.max) + u64::from(c0) + u64::from(span)
                                        <= 0x7FFF_FFB0
                                        || {
                                            let tz = bi.zeros.trailing_ones().min(4);
                                            tz >= 3 && {
                                                let align = 1u32 << tz;
                                                (c0 & (align - 1)) + span < align
                                            }
                                        }
                                }
                            };
                            if !no_wrap {
                                continue;
                            }
                            let earliest = cands[idx..idx + len]
                                .iter()
                                .min_by_key(|c| c.pos)
                                .expect("non-empty");
                            let off0 = cands[idx].off;
                            if let V::Inst(oid) = off0
                                && pos_in_block.get(&oid).is_some_and(|&p| p >= earliest.pos)
                            {
                                continue;
                            }
                            let new_mask = module.i8((1u8 << len) - 1);
                            let earliest_id = earliest.id;
                            if let Op::Call(_, args) = &mut module.insts[earliest_id as usize].op {
                                args[2] = off0;
                                args[4] = new_mask;
                            }
                            for m in 0..len {
                                let old_id = cands[idx + m].id;
                                for &ex in &extract0_uses[old_id as usize] {
                                    module.insts[ex as usize].op =
                                        Op::Extract(V::Inst(earliest_id), m as u32);
                                }
                                if old_id != earliest_id {
                                    removed[old_id as usize] = true;
                                }
                            }
                            *changed = true;
                            idx += len;
                            matched = true;
                            break;
                        }
                        if !matched {
                            idx += 1;
                        }
                    }
                }
            };

            for (pos, &id) in body_snapshot.iter().enumerate() {
                let breaks = self.class(&effects, id) == Effect::Writes
                    && matches!(
                        self.write_domain(id),
                        WriteDomain::Res
                            | WriteDomain::LdsAndRes
                            | WriteDomain::All
                            | WriteDomain::Lanes
                    );
                if breaks {
                    flush_segment(self, &mut groups, &pos_in_block, &mut removed, &mut changed);
                    continue;
                }
                let Op::Call(f, ref args) = self.insts[id as usize].op else {
                    continue;
                };
                let fname = self.funcs[f as usize].name.as_str();
                if fname != "dx.op.rawBufferLoad.f32" && fname != "dx.op.rawBufferLoad.i32" {
                    continue;
                }
                if args.len() != 6
                    || total_uses[id as usize] == 0
                    || total_uses[id as usize] as usize != extract0_uses[id as usize].len()
                {
                    continue;
                }
                let is_undef = matches!(
                    args[3],
                    V::Const(ci) if matches!(self.consts[ci as usize].1, Const::Undef)
                );
                if !is_undef
                    || self.int_k(args[4]) != Some((8, 1))
                    || self.int_k(args[5]) != Some((32, 4))
                {
                    continue;
                }
                let handle = args[1];
                let off = args[2];
                let peel_umin = |v: V| -> V {
                    let V::Inst(k) = v else { return v };
                    let Op::Call(cf, ref cargs) = self.insts[k as usize].op else {
                        return v;
                    };
                    if self.funcs[cf as usize].name == "dx.op.binary.i32"
                        && cargs.len() == 3
                        && self.int_k(cargs[0]).is_some_and(|x| x.1 == 40)
                    {
                        if self.int_k(cargs[2]).is_some_and(|(_, x)| {
                            matches!(x as u32, 0x7FFF_FFC0 | 0x7FFF_FFB0)
                        }) {
                            return cargs[1];
                        }
                        if self.int_k(cargs[1]).is_some_and(|(_, x)| {
                            matches!(x as u32, 0x7FFF_FFC0 | 0x7FFF_FFB0)
                        }) {
                            return cargs[2];
                        }
                    }
                    v
                };
                let v = peel_umin(off);
                let (shift, v) = if let V::Inst(k) = v
                    && let Op::Bin(Bin::Add, x, y) = self.insts[k as usize].op
                {
                    if self.is_slot_shifts_val(y) {
                        (Some(y), peel_umin(x))
                    } else if self.is_slot_shifts_val(x) {
                        (Some(x), peel_umin(y))
                    } else {
                        (None, v)
                    }
                } else {
                    (None, v)
                };
                let (base, const_off) = if let Some((32, c)) = self.int_k(v) {
                    (None, c as u32)
                } else if let V::Inst(k) = v {
                    match self.insts[k as usize].op {
                        Op::Bin(Bin::Add, x, y) => {
                            if let Some((32, c)) = self.int_k(y) {
                                (Some(x), c as u32)
                            } else if let Some((32, c)) = self.int_k(x) {
                                (Some(y), c as u32)
                            } else {
                                (Some(v), 0)
                            }
                        }
                        Op::Bin(Bin::Or, x, y) => {
                            if let Some((32, c)) = self.int_k(y)
                                && (self.int_info(&infos, x).zeros & (c as u32)) == (c as u32)
                            {
                                (Some(x), c as u32)
                            } else if let Some((32, c)) = self.int_k(x)
                                && (self.int_info(&infos, y).zeros & (c as u32)) == (c as u32)
                            {
                                (Some(y), c as u32)
                            } else {
                                (Some(v), 0)
                            }
                        }
                        _ => (Some(v), 0),
                    }
                } else {
                    (Some(v), 0)
                };
                groups
                    .entry((f, handle, shift, base))
                    .or_default()
                    .push(Cand {
                        id,
                        pos,
                        off,
                        const_off,
                    });
            }
            flush_segment(self, &mut groups, &pos_in_block, &mut removed, &mut changed);
            self.blocks[b].body.retain(|&id| !removed[id as usize]);
        }
        changed
    }

    /// [`FOLD`]: a branch on a constant goes one way. The side not taken
    /// loses the branching block's values at its joins, and so do the joins
    /// of blocks that nothing reaches any more. Returns whether a branch
    /// changed.
    fn prune(&mut self) -> bool {
        let mut changed = false;
        for b in 0..self.blocks.len() {
            let Some(Term::CondBr(c, t, f)) = self.blocks[b].term else {
                continue;
            };
            // Both sides one block: two edges into it, left as they are.
            if t == f {
                continue;
            }
            let Some((_, k)) = self.int_k(c) else {
                continue;
            };
            let (taken, not) = if k != 0 { (t, f) } else { (f, t) };
            self.blocks[b].term = Some(Term::Br(taken));
            changed = true;
            for n in 0..self.blocks[not].phis.len() {
                let p = self.blocks[not].phis[n];
                if let Op::Phi(incoming) = &mut self.insts[p as usize].op {
                    incoming.retain(|&(_, from)| from != b);
                }
            }
        }
        if !changed {
            return false;
        }
        let reached = self.reached();
        let (blocks, insts) = (&self.blocks, &mut self.insts);
        for (_, blk) in blocks.iter().enumerate().filter(|(b, _)| reached[*b]) {
            for &p in &blk.phis {
                if let Op::Phi(incoming) = &mut insts[p as usize].op {
                    incoming.retain(|&(_, from)| reached[from]);
                }
            }
        }
        true
    }

    /// Whether instruction `i` must stay whatever reads it.
    fn has_effect(&self, effects: &[Effect], i: u32) -> bool {
        match &self.insts[i as usize].op {
            Op::Store(..) | Op::AtomicRmw(..) | Op::CmpXchg(..) => true,
            Op::Call(f, _) => effects[*f as usize] == Effect::Writes,
            _ => false,
        }
    }

    /// [`DEAD`]: keeps the instructions with an effect, the branch
    /// conditions, and what they read, transitively; the rest leave their
    /// blocks. Blocks no branch reaches are emptied (they are not written).
    fn drop_dead(&mut self) {
        let effects = self.effects();
        let reached = self.reached();
        let mut live = vec![false; self.insts.len()];
        let mut work: Vec<u32> = Vec::new();
        let mark = |live: &mut [bool], work: &mut Vec<u32>, v: V| {
            if let V::Inst(i) = v
                && !live[i as usize]
            {
                live[i as usize] = true;
                work.push(i);
            }
        };
        for (b, blk) in self.blocks.iter().enumerate() {
            if !reached[b] {
                continue;
            }
            for &i in &blk.body {
                if self.has_effect(&effects, i) {
                    mark(&mut live, &mut work, V::Inst(i));
                }
            }
            if let Some(Term::CondBr(c, ..)) = blk.term {
                mark(&mut live, &mut work, c);
            }
        }
        while let Some(i) = work.pop() {
            for_each_operand(&self.insts[i as usize].op, |v| {
                mark(&mut live, &mut work, v)
            });
        }
        for (b, blk) in self.blocks.iter_mut().enumerate() {
            if reached[b] {
                blk.body.retain(|&i| live[i as usize]);
                blk.phis.retain(|&i| live[i as usize]);
            } else {
                blk.body.clear();
                blk.phis.clear();
            }
        }
        self.drop_unused_functions();
        self.drop_unused_tables();
    }

    /// See [`Usage`]: over the blocks reached from the entry.
    pub(crate) fn usage(&self) -> Usage {
        let mut u = Usage::default();
        let reached = self.reached();
        let wide = |ty: Ty| self.types[ty.0 as usize] == TypeDef::Int(64);
        // The first field of a handle's annotation: its kind, with the UAV
        // bit; the second: the component type and count.
        let annotation = |h: V| -> Option<(i64, i64)> {
            let V::Inst(a) = h else { return None };
            let Op::Call(f, args) = &self.insts[a as usize].op else {
                return None;
            };
            if self.funcs[*f as usize].name != "dx.op.annotateHandle" {
                return None;
            }
            let V::Const(props) = *args.get(2)? else {
                return None;
            };
            let Const::Aggregate(fields) = &self.consts[props as usize].1 else {
                return None;
            };
            match (
                &self.consts[fields[0] as usize].1,
                &self.consts[fields[1] as usize].1,
            ) {
                (Const::Int(kind), Const::Int(components)) => Some((*kind, *components)),
                _ => None,
            }
        };
        for (_, blk) in self.blocks.iter().enumerate().filter(|(b, _)| reached[*b]) {
            for &i in blk.phis.iter().chain(&blk.body) {
                let inst = &self.insts[i as usize];
                u.int64 |= wide(inst.ty);
                for_each_operand(&inst.op, |v| u.int64 |= wide(self.type_of(v)));
                let Op::Call(f, args) = &inst.op else {
                    continue;
                };
                let name = self.funcs[*f as usize].name.as_str();
                let name = name.strip_prefix("dx.op.").unwrap_or(name);
                if name.starts_with("wave") || name.starts_with("quad") {
                    u.wave_ops = true;
                } else if name == "createHandleFromHeap" {
                    match args.get(2).and_then(|&s| self.int_k(s)) {
                        Some((_, 0)) => u.heap_views = true,
                        _ => u.heap_samplers = true,
                    }
                } else if name.starts_with("atomic") && name.ends_with(".i64") {
                    u.atomic64 = true;
                } else if name.starts_with("textureLoad") || name.starts_with("bufferLoad") {
                    u.typed_uav_loads |= args.get(1).and_then(|&h| annotation(h)).is_none_or(
                        |(kind, components)| kind & 0x1000 != 0 && components >> 8 & 0xff > 1,
                    );
                }
            }
        }
        u
    }

    /// A constant table no remaining load reads leaves the module (the
    /// validator refuses an internal declaration nothing uses). Shared
    /// memory stays declared whether it is read or not.
    fn drop_unused_tables(&mut self) {
        let mut used: Vec<bool> = self.globals.iter().map(|g| g.init.is_none()).collect();
        if used.iter().all(|&u| u) {
            return;
        }
        for blk in &self.blocks {
            for &i in blk.phis.iter().chain(&blk.body) {
                for_each_operand(&self.insts[i as usize].op, |v| {
                    if let V::Global(g) = v {
                        used[g as usize] = true;
                    }
                });
            }
        }
        for md in &self.mds {
            if let MdDef::Value(_, V::Global(g)) = md {
                used[*g as usize] = true;
            }
        }
        if used.iter().all(|&u| u) {
            return;
        }
        let mut new = vec![u32::MAX; used.len()];
        for (next, (old, _)) in used.iter().enumerate().filter(|u| *u.1).enumerate() {
            new[old] = next as u32;
        }
        let mut old = 0;
        self.globals.retain(|_| {
            old += 1;
            used[old - 1]
        });
        let renumber = |v: V| match v {
            V::Global(g) if used[g as usize] => V::Global(new[g as usize]),
            v => v,
        };
        for inst in &mut self.insts {
            map_operands(&mut inst.op, renumber);
        }
        for md in &mut self.mds {
            if let MdDef::Value(_, v) = md {
                *v = renumber(*v);
            }
        }
    }

    /// Declarations no remaining call names leave the module (the validator
    /// refuses an external function nothing uses); the others keep their
    /// order, so `main` stays function 0.
    fn drop_unused_functions(&mut self) {
        let mut used: Vec<bool> = self.funcs.iter().map(|f| f.body).collect();
        for blk in &self.blocks {
            for &i in blk.phis.iter().chain(&blk.body) {
                if let Op::Call(f, _) = self.insts[i as usize].op {
                    used[f as usize] = true;
                }
            }
        }
        for md in &self.mds {
            if let MdDef::Value(_, V::Func(f)) = md {
                used[*f as usize] = true;
            }
        }
        if used.iter().all(|&u| u) {
            return;
        }
        let mut new = vec![u32::MAX; used.len()];
        for (next, (old, _)) in used.iter().enumerate().filter(|u| *u.1).enumerate() {
            new[old] = next as u32;
        }
        let mut old = 0;
        self.funcs.retain(|_| {
            old += 1;
            used[old - 1]
        });
        self.func_ids = self
            .funcs
            .iter()
            .enumerate()
            .map(|(i, f)| (f.name.clone(), i as u32))
            .collect();
        // Instructions that left their block keep a stale number: nothing
        // reads them again.
        for inst in &mut self.insts {
            if let Op::Call(f, _) = &mut inst.op
                && used[*f as usize]
            {
                *f = new[*f as usize];
            }
        }
        for md in &mut self.mds {
            if let MdDef::Value(_, V::Func(f)) = md {
                *f = new[*f as usize];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emit::shader::Shader;
    #[cfg(windows)]
    use crate::emit::validator::Validator;

    struct OptGuard {
        prev_v2: Option<bool>,
        prev_fast: Option<bool>,
    }

    impl OptGuard {
        fn set(v2: bool, fast: bool) -> Self {
            Self {
                prev_v2: crate::emit::TEST_OPT_V2.replace(Some(v2)),
                prev_fast: crate::emit::TEST_FAST_LEGACY_MUL.replace(Some(fast)),
            }
        }
    }

    impl Drop for OptGuard {
        fn drop(&mut self) {
            crate::emit::TEST_OPT_V2.set(self.prev_v2);
            crate::emit::TEST_FAST_LEGACY_MUL.set(self.prev_fast);
        }
    }

    fn count_calls(m: &Module, prefix: &str) -> Vec<u32> {
        let mut out = Vec::new();
        for blk in &m.blocks {
            for &id in &blk.body {
                if let Op::Call(f, _) = m.insts[id as usize].op
                    && m.funcs[f as usize].name.starts_with(prefix)
                {
                    out.push(id);
                }
            }
        }
        out
    }

    #[test]
    fn umin_elided_by_range_and_slot_shifts() {
        let build_shader = || {
            let mut s = Shader::new(false);
            s.threads = Some([64, 1, 1]);
            let b = s.entry;
            let zero = s.m.i32(0);
            let tid = s.op(b, "threadId.i32", Attr::ReadNone, s.t.i32, 93, &[zero]);
            let sh_h = s.root_srv_handle(SLOT_SHIFTS);
            let u = s.m.undef(s.t.i32);
            let m1 = s.m.i8(1);
            let al4 = s.m.i32(4);
            let sh_ld = s.op(
                b,
                "rawBufferLoad.f32",
                Attr::ReadOnly,
                s.t.res_ret,
                139,
                &[sh_h, zero, u, m1, al4],
            );
            let sh_f = s.m.extract(b, sh_ld, 0);
            let sh = s.m.cast(b, Cast::Bitcast, sh_f, s.t.i32);
            let b0 = s.m.i32(0x7FFF_FFB0);
            let clamped = s.op(b, "binary.i32", Attr::ReadNone, s.t.i32, 40, &[tid, b0]);
            let biased = s.m.bin(b, Bin::Add, clamped, sh);
            let b1 = s.m.i32(0x7FFF_FFC0);
            let outer = s.op(b, "binary.i32", Attr::ReadNone, s.t.i32, 40, &[biased, b1]);
            let uav = s.root_uav_handle(0);
            let ui = s.m.undef(s.t.i32);
            let void = s.t.void;
            s.op(
                b,
                "rawBufferStore.i32",
                Attr::NoUnwind,
                void,
                140,
                &[uav, zero, u, outer, ui, ui, ui, m1, al4],
            );
            s.m.terminate(b, Term::Ret);
            s
        };

        {
            let _g = OptGuard::set(true, false);
            let mut s = build_shader();
            s.m.optimise(ALL);
            let umins: Vec<_> = count_calls(&s.m, "dx.op.binary.i32")
                .into_iter()
                .filter(|&id| {
                    matches!(&s.m.insts[id as usize].op, Op::Call(_, args) if s.m.int_k(args[0]) == Some((32, 40)))
                })
                .collect();
            assert_eq!(umins.len(), 1, "expected outer 0x7FFF_FFC0 UMin to be elided");
        }
        {
            let _g = OptGuard::set(false, false);
            let mut s = build_shader();
            s.m.optimise(ALL);
            let umins: Vec<_> = count_calls(&s.m, "dx.op.binary.i32")
                .into_iter()
                .filter(|&id| {
                    matches!(&s.m.insts[id as usize].op, Op::Call(_, args) if s.m.int_k(args[0]) == Some((32, 40)))
                })
                .collect();
            assert_eq!(umins.len(), 3, "expected all 3 UMins (including outer + zero) to remain when opt_v2=false");
        }
    }

    #[test]
    fn const_table_load_folds_to_constant() {
        let _g = OptGuard::set(true, false);
        let mut s = Shader::new(false);
        s.threads = Some([64, 1, 1]);
        let b = s.entry;
        let arr_ty = s.m.array(4, s.t.i32);
        let vals = [s.m.i32(10), s.m.i32(20), s.m.i32(0x1234_5678), s.m.i32(40)];
        let agg = s.m.aggregate(arr_ty, &vals);
        let tbl = s.m.constant_global("tbl", agg);
        let idx2 = s.m.i32(2);
        let ptr = s.m.element(b, tbl, idx2);
        let loaded = s.m.load(b, ptr);
        let uav = s.root_uav_handle(0);
        let zero = s.m.i32(0);
        let ui = s.m.undef(s.t.i32);
        let m1 = s.m.i8(1);
        let al4 = s.m.i32(4);
        let void = s.t.void;
        s.op(
            b,
            "rawBufferStore.i32",
            Attr::NoUnwind,
            void,
            140,
            &[uav, zero, ui, loaded, ui, ui, ui, m1, al4],
        );
        s.m.terminate(b, Term::Ret);
        s.m.optimise(ALL);
        for &id in &s.m.blocks[b].body {
            assert!(
                !matches!(s.m.insts[id as usize].op, Op::Load(..) | Op::Gep(..)),
                "unexpected remaining Load/Gep after const-table fold"
            );
        }
        assert!(s.m.globals.iter().all(|g| g.init.is_none()), "unused table should be dropped");
        let stores = count_calls(&s.m, "dx.op.rawBufferStore.i32");
        assert_eq!(stores.len(), 1);
        let Op::Call(_, args) = &s.m.insts[stores[0] as usize].op else {
            unreachable!();
        };
        assert_eq!(s.m.int_k(args[4]), Some((32, 0x1234_5678)));
    }

    #[test]
    fn disjoint_loads_and_lds_store_forwarding() {
        let _g = OptGuard::set(true, false);
        let mut s = Shader::new(false);
        s.threads = Some([64, 1, 1]);
        let b = s.entry;
        let zero = s.m.i32(0);
        let four = s.m.i32(4);
        let tid = s.op(b, "threadId.i32", Attr::ReadNone, s.t.i32, 93, &[zero]);
        let uav = s.root_uav_handle(0);
        let srv = s.root_srv_handle(1);
        let u = s.m.undef(s.t.i32);
        let m1 = s.m.i8(1);
        let al4 = s.m.i32(4);

        let l1 = s.op(b, "rawBufferLoad.f32", Attr::ReadOnly, s.t.res_ret, 139, &[srv, zero, u, m1, al4]);
        let x1 = s.m.extract(b, l1, 0);

        let lds_arr = s.m.array(4, s.t.i32);
        let lds = s.m.global("lds", lds_arr, 3);
        let ptr = s.m.element(b, lds, tid);
        s.m.store(b, ptr, tid);
        let lds_val = s.m.load(b, ptr);

        // LDS store must not invalidate res_read.
        let l2 = s.op(b, "rawBufferLoad.f32", Attr::ReadOnly, s.t.res_ret, 139, &[srv, zero, u, m1, al4]);
        let x2 = s.m.extract(b, l2, 0);

        // storeOutput must not invalidate either.
        let void = s.t.void;
        let col0 = s.m.i8(0);
        s.op(b, "storeOutput.f32", Attr::NoUnwind, void, 5, &[zero, zero, col0, x1]);
        let l3 = s.op(b, "rawBufferLoad.f32", Attr::ReadOnly, s.t.res_ret, 139, &[srv, zero, u, m1, al4]);
        let x3 = s.m.extract(b, l3, 0);

        // rawBufferStore invalidates res_read.
        s.op(b, "rawBufferStore.i32", Attr::NoUnwind, void, 140, &[uav, four, u, lds_val, u, u, u, m1, al4]);
        let l4 = s.op(b, "rawBufferLoad.f32", Attr::ReadOnly, s.t.res_ret, 139, &[srv, zero, u, m1, al4]);
        let x4 = s.m.extract(b, l4, 0);

        let s12 = s.m.bin(b, Bin::Add, x1, x2);
        let s34 = s.m.bin(b, Bin::Add, x3, x4);
        let sum = s.m.bin(b, Bin::Add, s12, s34);
        let bits = s.m.cast(b, Cast::Bitcast, sum, s.t.i32);
        s.op(b, "rawBufferStore.i32", Attr::NoUnwind, void, 140, &[uav, zero, u, bits, u, u, u, m1, al4]);
        s.m.terminate(b, Term::Ret);
        s.m.optimise(ALL);

        let raw_loads = count_calls(&s.m, "dx.op.rawBufferLoad.f32");
        assert_eq!(raw_loads.len(), 2, "expected 3 loads before store to merge into 1, plus 1 after store");
        for &id in &s.m.blocks[b].body {
            assert!(!matches!(s.m.insts[id as usize].op, Op::Load(..)), "LDS load should forward");
        }
        let stores = count_calls(&s.m, "dx.op.rawBufferStore.i32");
        assert_eq!(stores.len(), 2);
        let Op::Call(_, first_store) = &s.m.insts[stores[0] as usize].op else {
            unreachable!();
        };
        assert_eq!(first_store[4], tid, "forwarded LDS store should feed tid directly");
    }

    #[test]
    fn float_neg_select_bitcast_and_cmp_select_fold() {
        let _g = OptGuard::set(true, false);
        let mut s = Shader::new(false);
        s.threads = Some([64, 1, 1]);
        let b = s.entry;
        let zero = s.m.i32(0);
        let four = s.m.i32(4);
        let eight = s.m.i32(8);
        let twelve = s.m.i32(12);
        let tid = s.op(b, "threadId.i32", Attr::ReadNone, s.t.i32, 93, &[zero]);
        let cond = s.m.cmp(b, pred::EQ, tid, zero);
        let t = s.m.bool(true);
        let f = s.m.bool(false);
        let k1 = s.m.i32(1);
        let inv = s.m.bin(b, Bin::Xor, cond, t);

        let srv = s.root_srv_handle(1);
        let u = s.m.undef(s.t.i32);
        let m4 = s.m.i8(15);
        let al4 = s.m.i32(4);
        let ld = s.op(b, "rawBufferLoad.f32", Attr::ReadOnly, s.t.res_ret, 139, &[srv, zero, u, m4, al4]);
        let fa = s.m.extract(b, ld, 0);
        let fb = s.m.extract(b, ld, 1);

        let nz = s.m.f32(0x8000_0000);
        let neg_b = s.m.bin(b, Bin::Sub, nz, fb);
        let sub_via_add = s.m.bin(b, Bin::Add, fa, neg_b);
        let neg_a = s.m.bin(b, Bin::Sub, nz, fa);
        let dneg_a = s.m.bin(b, Bin::Sub, nz, neg_a);

        let sel_swapped = s.m.select(b, inv, fa, fb);
        let sel_i1_inv = s.m.select(b, inv, t, f);
        let sel_one_zero = s.m.select(b, cond, k1, zero);
        let cmp_sel = s.m.cmp(b, pred::EQ, sel_one_zero, k1);
        let both_flags = s.m.bin(b, Bin::And, sel_i1_inv, cmp_sel);
        let bit_i = s.m.cast(b, Cast::ZExt, both_flags, s.t.i32);

        let fa_i = s.m.cast(b, Cast::Bitcast, fa, s.t.i32);
        let one_i = s.m.i32(1.0f32.to_bits());
        let sel_i = s.m.select(b, cond, fa_i, one_i);
        let uncast = s.m.cast(b, Cast::Bitcast, sel_i, s.t.f32);

        let fsum1 = s.m.bin(b, Bin::Add, sub_via_add, dneg_a);
        let fsum2 = s.m.bin(b, Bin::Add, sel_swapped, uncast);
        let fsum = s.m.bin(b, Bin::Add, fsum1, fsum2);
        let fbits = s.m.cast(b, Cast::Bitcast, fsum, s.t.i32);

        let k_hi = s.m.i32(0x0080_0000);
        let k_shi = s.m.i32(0x8000_0001);
        let fhi = s.op(b, "unaryBits.i32", Attr::ReadNone, s.t.i32, 33, &[k_hi]);
        let fshi = s.op(b, "unaryBits.i32", Attr::ReadNone, s.t.i32, 34, &[k_shi]);
        let fhi0 = s.op(b, "unaryBits.i32", Attr::ReadNone, s.t.i32, 33, &[zero]);

        let uav = s.root_uav_handle(0);
        let void = s.t.void;
        s.op(
            b,
            "rawBufferStore.i32",
            Attr::NoUnwind,
            void,
            140,
            &[uav, zero, u, fbits, bit_i, fhi, fshi, m4, al4],
        );
        s.op(
            b,
            "rawBufferStore.i32",
            Attr::NoUnwind,
            void,
            140,
            &[uav, four, u, fhi0, zero, eight, twelve, m4, al4],
        );
        s.m.terminate(b, Term::Ret);
        s.m.optimise(ALL);

        assert!(count_calls(&s.m, "dx.op.unaryBits.i32").is_empty());
        let float_neg_or_sub = s
            .m
            .blocks[b]
            .body
            .iter()
            .filter(|&&id| matches!(s.m.insts[id as usize].op, Op::Bin(Bin::Sub, ..)))
            .count();
        assert_eq!(float_neg_or_sub, 1, "only single fsub(fa, fb) should remain");
        for &id in &s.m.blocks[b].body {
            if let Op::Select(c, t, _) = s.m.insts[id as usize].op
                && s.m.int_bits(s.m.type_of(t)).is_none()
            {
                assert_eq!(c, cond, "Select(Xor(cond, true), ...) should swap condition to cond");
            }
            if let Op::Cast(Cast::Bitcast, inner) = s.m.insts[id as usize].op {
                assert_ne!(inner, sel_i, "Bitcast(Select(...)) should push down");
            }
        }
        let stores = count_calls(&s.m, "dx.op.rawBufferStore.i32");
        let Op::Call(_, s0) = &s.m.insts[stores[0] as usize].op else {
            unreachable!();
        };
        assert_eq!(s.m.int_k(s0[6]), Some((32, 8)));
        assert_eq!(s.m.int_k(s0[7]), Some((32, 1)));
        let Op::Call(_, s1) = &s.m.insts[stores[1] as usize].op else {
            unreachable!();
        };
        assert_eq!(s.m.int_k(s1[4]), Some((32, u64::from(u32::MAX))));
    }

    #[test]
    fn vectorize_raw_loads_coalesces_const_and_aligned_and_skips_unsafe() {
        let _g = OptGuard::set(true, false);
        let mut s = Shader::new(false);
        s.threads = Some([64, 1, 1]);
        let b = s.entry;
        let zero = s.m.i32(0);
        let four = s.m.i32(4);
        let u = s.m.undef(s.t.i32);
        let m1 = s.m.i8(1);
        let al4 = s.m.i32(4);
        let tid = s.op(b, "threadId.i32", Attr::ReadNone, s.t.i32, 93, &[zero]);

        let uav = s.root_uav_handle(0);
        let srv1 = s.root_srv_handle(1);
        let srv2 = s.root_srv_handle(2);
        let srv3 = s.root_srv_handle(3);
        let srv4 = s.root_srv_handle(4);
        let srv5 = s.root_srv_handle(5);

        // Positive 1: 4 const-offset loads [0, 4, 8, 12] across an LDS store -> mask=15.
        let lds_arr = s.m.array(4, s.t.i32);
        let lds = s.m.global("lds", lds_arr, 3);
        let c_offs = [0u32, 4, 8, 12];
        let mut pos1_vals = Vec::new();
        for (idx, &k) in c_offs.iter().enumerate() {
            let ko = s.m.i32(k);
            let ld = s.op(b, "rawBufferLoad.f32", Attr::ReadOnly, s.t.res_ret, 139, &[srv1, ko, u, m1, al4]);
            pos1_vals.push(s.m.extract(b, ld, 0));
            if idx == 1 {
                let lp = s.m.element(b, lds, zero);
                s.m.store(b, lp, tid);
            }
        }

        // Positive 2: 2 dynamic aligned loads Or(Shl(tid, 4), 0/4) -> mask=3.
        let base_shl = s.m.bin(b, Bin::Shl, tid, four);
        let o0 = s.m.bin(b, Bin::Or, base_shl, zero);
        let o4 = s.m.bin(b, Bin::Or, base_shl, four);
        let la0 = s.op(b, "rawBufferLoad.f32", Attr::ReadOnly, s.t.res_ret, 139, &[srv2, o0, u, m1, al4]);
        let la1 = s.op(b, "rawBufferLoad.f32", Attr::ReadOnly, s.t.res_ret, 139, &[srv2, o4, u, m1, al4]);
        let va0 = s.m.extract(b, la0, 0);
        let va1 = s.m.extract(b, la1, 0);

        // Negative 1: unaligned dynamic loads tid + 0 / tid + 4 (unbounded) -> stay 2 scalar loads.
        let u4 = s.m.bin(b, Bin::Add, tid, four);
        let lu0 = s.op(b, "rawBufferLoad.f32", Attr::ReadOnly, s.t.res_ret, 139, &[srv3, tid, u, m1, al4]);
        let lu1 = s.op(b, "rawBufferLoad.f32", Attr::ReadOnly, s.t.res_ret, 139, &[srv3, u4, u, m1, al4]);
        let vu0 = s.m.extract(b, lu0, 0);
        let vu1 = s.m.extract(b, lu1, 0);

        // Negative 2: const-offset loads [100, 104] separated by rawBufferStore -> stay 2 scalar loads.
        let c100 = s.m.i32(100);
        let c104 = s.m.i32(104);
        let ls0 = s.op(b, "rawBufferLoad.f32", Attr::ReadOnly, s.t.res_ret, 139, &[srv4, c100, u, m1, al4]);
        let vs0 = s.m.extract(b, ls0, 0);
        let void = s.t.void;
        s.op(b, "rawBufferStore.i32", Attr::NoUnwind, void, 140, &[uav, four, u, tid, u, u, u, m1, al4]);
        let ls1 = s.op(b, "rawBufferLoad.f32", Attr::ReadOnly, s.t.res_ret, 139, &[srv4, c104, u, m1, al4]);
        let vs1 = s.m.extract(b, ls1, 0);

        // Negative 3: off0 defined after earliest_load (bounded dynamic base, valid no-wrap) -> skipped.
        let kff = s.m.i32(0xFF);
        let tid_b = s.m.bin(b, Bin::And, tid, kff);
        let k200 = s.m.i32(200);
        let k204 = s.m.i32(204);
        let off_late_base = s.m.bin(b, Bin::Add, tid_b, k204);
        let ld1 = s.op(b, "rawBufferLoad.f32", Attr::ReadOnly, s.t.res_ret, 139, &[srv5, off_late_base, u, m1, al4]);
        let off0_late = s.m.bin(b, Bin::Add, tid_b, k200);
        let ld0 = s.op(b, "rawBufferLoad.f32", Attr::ReadOnly, s.t.res_ret, 139, &[srv5, off0_late, u, m1, al4]);
        let vd0 = s.m.extract(b, ld0, 0);
        let vd1 = s.m.extract(b, ld1, 0);

        let all_f = [
            pos1_vals[0], pos1_vals[1], pos1_vals[2], pos1_vals[3], va0, va1, vu0, vu1, vs0, vs1,
            vd0, vd1,
        ];
        let mut sum = all_f[0];
        for &fv in &all_f[1..] {
            sum = s.m.bin(b, Bin::Add, sum, fv);
        }
        let bits = s.m.cast(b, Cast::Bitcast, sum, s.t.i32);
        s.op(b, "rawBufferStore.i32", Attr::NoUnwind, void, 140, &[uav, zero, u, bits, u, u, u, m1, al4]);
        s.m.terminate(b, Term::Ret);
        s.m.optimise(ALL);

        let masks_for = |h: V| -> Vec<u64> {
            count_calls(&s.m, "dx.op.rawBufferLoad.f32")
                .into_iter()
                .filter_map(|id| match &s.m.insts[id as usize].op {
                    Op::Call(_, args) if args[1] == h => s.m.int_k(args[4]).map(|(_, k)| k),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(masks_for(srv1), vec![15]);
        assert_eq!(masks_for(srv2), vec![3]);
        assert_eq!(masks_for(srv3), vec![1, 1]);
        assert_eq!(masks_for(srv4), vec![1, 1]);
        assert_eq!(masks_for(srv5), vec![1, 1]);

        #[cfg(windows)]
        if let Some(path) = Validator::default_path()
            && let Ok(mut val) = Validator::load(Some(&path))
        {
            let mut dxil = s.finish();
            if let Err(err) = val.validate(&mut dxil) {
                panic!("dxil.dll rejected vectorized loads: {err}");
            }
        }
    }
}
