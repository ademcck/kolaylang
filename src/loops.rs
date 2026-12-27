//! Finds the loops and tells which lists keep the same header (data address and length)
//! throughout the loop. The generated code reads those headers once, before the loop.
use crate::mir::*;

pub struct Loop {
    pub head: BlockId,
    pub inside: Vec<bool>,
    /// Lists whose header does not change: local and slot index
    pub lists: Vec<(Local, usize)>,
}

/// At most this many lists per loop. More do not fit in the registers and the gain is lost.
const MOST: usize = 4;

pub fn find(b: &Body) -> Vec<Loop> {
    let mut before = vec![vec![]; b.blocks.len()];
    for (i, bl) in b.blocks.iter().enumerate() {
        match &bl.term { Term::Goto(t) => before[*t].push(i), Term::If(_, x, y) => { before[*x].push(i); before[*y].push(i); } _ => {} }
    }
    let reached = reach(b);
    let mut out: Vec<Loop> = vec![];
    for (head, from) in before.iter().enumerate() {
        // The head of a loop is numbered before its body, and only a plain jump goes back to it.
        let back: Vec<usize> = from.iter().copied().filter(|p| *p >= head && reached[*p]).collect();
        if back.is_empty() || !reached[head] { continue; }
        let mut inside = vec![false; b.blocks.len()];
        inside[head] = true;
        let mut todo = back;
        while let Some(x) = todo.pop() {
            if !std::mem::replace(&mut inside[x], true) { todo.extend(before[x].iter().filter(|p| reached[**p])); }
        }
        // If it can be reached from start to end there is another entry too, so it is left alone.
        if inside[0] && head != 0 { continue; }
        let plain = from.iter().all(|p| !reached[*p] || inside[*p] || matches!(b.blocks[*p].term, Term::Goto(_)));
        out.push(Loop { head, inside, lists: if plain { vec![(0, 0)] } else { vec![] } });
    }
    if out.is_empty() { return out; }
    let class = classes(b);
    // The outer loop comes first: a header read there is not read again inside.
    out.sort_by_key(|l| std::cmp::Reverse(l.inside.iter().filter(|x| **x).count()));
    for i in 0..out.len() {
        if out[i].lists.is_empty() { continue; }
        let mut lists = steady(b, &out[i], &class);
        lists.retain(|k| !out[..i].iter().any(|o| o.inside[out[i].head] && o.lists.contains(k)));
        lists.truncate(MOST);
        out[i].lists = lists;
    }
    out
}

fn reach(b: &Body) -> Vec<bool> {
    let mut seen = vec![false; b.blocks.len()];
    let mut todo = vec![0];
    while let Some(x) = todo.pop() {
        if std::mem::replace(&mut seen[x], true) { continue; }
        match &b.blocks[x].term { Term::Goto(t) => todo.push(*t), Term::If(_, x, y) => todo.extend([*x, *y]), _ => {} }
    }
    seen
}

fn place(o: &Operand) -> Option<&Place> { match o { Operand::Copy(p) | Operand::Move(p) => Some(p), _ => None } }

/// Locals that may point to the same list are in the same class. Rough but safe: all lists
/// and addresses that appear together in a statement are merged.
fn classes(b: &Body) -> Vec<usize> {
    fn root(c: &mut [usize], mut x: usize) -> usize { while c[x] != x { c[x] = c[c[x]]; x = c[x]; } x }
    let mut c: Vec<usize> = (0..b.locals.len()).collect();
    for (s, _) in b.blocks.iter().flat_map(|b| &b.sts) {
        let St::Set(to, rv) = s else { continue };
        if matches!(rv, Rv::Bin(..) | Rv::Not(_) | Rv::NegF(_) | Rv::IntToFloat(_) | Rv::ListLen(_) | Rv::Eq(..) | Rv::Format(..) | Rv::Append(..)) { continue; }
        for p in Body::operands(rv).into_iter().filter_map(place) {
            if !p.deref && matches!(p.ty, Ty::Int | Ty::Float | Ty::Bool | Ty::Str) && !b.locals[p.local].addr { continue; }
            let (x, y) = (root(&mut c, to.local), root(&mut c, p.local));
            c[x] = y;
        }
        if let Rv::Call { outs, .. } | Rv::C { outs, .. } = rv {
            for p in outs { let (x, y) = (root(&mut c, to.local), root(&mut c, p.local)); c[x] = y; }
        }
    }
    (0..c.len()).map(|i| root(&mut c, i)).collect()
}

fn steady(b: &Body, l: &Loop, class: &[usize]) -> Vec<(Local, usize)> {
    // Runtime functions that never change the size or place of any list
    const QUIET: &[&str] = &["rt_map_has", "rt_map_at", "rt_map_look", "rt_map_get", "rt_map_span", "rt_map_hole", "rt_fmod", "rt_sqrt", "rt_round", "rt_print", "rt_get", "rt_contains", "rt_swap", "rt_sort", "rt_reverse", "rt_assert", "rt_list_new", "rt_float_to_int", "rt_random_int", "rt_random_float", "rt_stop"];
    let (mut set, mut resized, mut used) = (vec![false; b.locals.len()], vec![], vec![]);
    for (s, _) in b.blocks.iter().enumerate().filter(|(i, _)| l.inside[*i]).flat_map(|(_, b)| &b.sts) {
        let rv = match s {
            St::Touch(..) | St::Gone(_) => continue,
            St::Drop(p) => { if !p.deref { set[p.local] = true; } continue }
            St::Set(p, rv) => { if !p.deref { set[p.local] = true; } rv }
        };
        for o in Body::operands(rv) { if let Operand::Move(p) = o { if !p.deref { set[p.local] = true; } } }
        match rv {
            Rv::Call { .. } | Rv::CallPtr { .. } | Rv::C { .. } | Rv::Closure { .. } => return vec![],
            Rv::Rt(n, args) if matches!(*n, "rt_push" | "rt_pop" | "rt_insert" | "rt_remove" | "rt_clear") => match &args[0] {
                RtArg::Val(Operand::Copy(p)) => resized.push(class[p.local]),
                _ => return vec![],
            },
            Rv::Rt(n, _) if !QUIET.contains(n) && !n.starts_with("rt_str_") && !n.starts_with("rt_next_") => return vec![],
            Rv::Elem { list, .. } | Rv::ElemUnchecked { list, .. } | Rv::ListLen(list) => {
                if let Operand::Copy(Place { local, deref: false, off, ty: Ty::List(_) }) = list { if !used.contains(&(*local, *off)) { used.push((*local, *off)); } }
            }
            _ => {}
        }
    }
    used.retain(|(l, _)| !set[*l] && !resized.contains(&class[*l]));
    used
}

/// A body that calls no other function and uses little stack. Its caller has checked the
/// stack limit, and the 1 MB kept for runtime functions covers this small use as well.
pub fn is_leaf(b: &Body, types: &Types) -> bool {
    b.locals.iter().map(|l| types.size(&l.ty)).sum::<usize>() <= 256
        && b.blocks.iter().flat_map(|b| &b.sts).all(|(s, _)| !matches!(s, St::Set(_, Rv::Call { .. } | Rv::CallPtr { .. } | Rv::C { .. } | Rv::Closure { .. })) && !matches!(s, St::Set(_, Rv::Rt(_, args)) if args.iter().any(|a| matches!(a, RtArg::Code(_)))))
}

/// A block that holds nothing but a conditional jump
pub fn only_if(b: &Block) -> bool { matches!(b.term, Term::If(..)) && b.sts.iter().all(|(s, _)| matches!(s, St::Touch(..) | St::Gone(_))) }
