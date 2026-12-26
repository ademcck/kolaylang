//! Catches the use of a value after it was moved (flow analysis).
use crate::diag::{Diag, Span};
use crate::mir::*;
use std::collections::{BTreeMap, VecDeque};

/// The moved places (variable, first slot, slot count) and where they were moved
type State = BTreeMap<(Local, usize, usize), Span>;

pub fn check(types: &Types, body: &Body) -> Vec<Diag> {
    let n = body.blocks.len();
    let mut entry: Vec<Option<State>> = vec![None; n];
    entry[0] = Some(State::new());
    let mut queue = VecDeque::from([0]);
    while let Some(b) = queue.pop_front() {
        let mut st = entry[b].clone().unwrap();
        run(types, body, b, &mut st, &mut |_, _, _, _| {});
        let next = match body.blocks[b].term {
            Term::Goto(a) => vec![a],
            Term::If(_, a, c) => vec![a, c],
            _ => vec![],
        };
        for s in next {
            let changed = match &mut entry[s] {
                None => { entry[s] = Some(st.clone()); true }
                Some(old) => {
                    let before = old.len();
                    for (l, sp) in &st { old.entry(*l).or_insert(*sp); }
                    old.len() != before
                }
            };
            if changed { queue.push_back(s); }
        }
    }
    // (variable, where it is used, where it was moved, was only a part moved, the name read)
    let mut found: Vec<(Local, Span, Span, bool, Option<String>)> = vec![];
    for b in 0..n {
        let Some(mut st) = entry[b].clone() else { continue };
        run(types, body, b, &mut st, &mut |local, at, (moved, part), named| {
            if !found.iter().any(|f| f.0 == local && f.1.start == at.start) { found.push((local, at, moved, part, named.map(String::from))); }
        });
    }
    let mut out = vec![];
    for (local, at, moved, part, by_name) in &found {
        // If the name itself was reported, the statement around it is not reported again.
        if by_name.is_none() && found.iter().any(|f| f.4.is_some() && f.0 == *local && at.start <= f.1.start && f.1.end <= at.end) { continue; }
        let name = by_name.clone().or(body.locals[*local].name.clone()).unwrap_or_default();
        let msg = if moved == at {
            format!("'{name}' may have been moved to another owner in an earlier round of the loop")
        } else if *part {
            format!("'{name}' can no longer be used here, it or part of it was moved to another owner")
        } else {
            format!("'{name}' can no longer be used here, it was moved to another owner")
        };
        let help = if *part { "if you need both, add .clone() to the value in the first place".to_string() } else { format!("if you need both, pass '{name}.clone()' in the first place") };
        out.push(Diag::new("E0301", *at, msg).help(help));
    }
    out
}

fn run(types: &Types, body: &Body, b: BlockId, st: &mut State, report: &mut dyn FnMut(Local, Span, (Span, bool), Option<&str>)) {
    // The address of a `Ty::Box` is made once and has the name that was given to its value.
    let named = |p: &Place| body.locals[p.local].name.is_some();
    // Was any part of this place moved?
    let moved = |st: &State, p: &Place| {
        let end = p.off + types.size(&p.ty);
        st.range((p.local, 0, 0)..(p.local + 1, 0, 0)).find(|((_, off, n), _)| *off < end && p.off < off + n).map(|((_, _, n), s)| (*s, *n != types.size(&body.locals[p.local].ty)))
    };
    for (s, span) in &body.blocks[b].sts {
        let (dst, rv) = match s {
            St::Touch(p, n) => {
                if let Some(m) = moved(st, p) { report(p.local, *span, m, Some(n)); }
                continue;
            }
            St::Gone(p) => { st.insert((p.local, p.off, types.size(&p.ty)), *span); continue; }
            St::Drop(_) => continue,
            St::Set(dst, rv) => (dst, rv),
        };
        for o in Body::operands(rv) {
            match o {
                Operand::Move(p) if named(p) => {
                    if let Some(m) = moved(st, p) { report(p.local, *span, m, None); }
                    st.insert((p.local, p.off, types.size(&p.ty)), *span);
                }
                Operand::Copy(p) if named(p) => if let Some(m) = moved(st, p) { report(p.local, *span, m, None); },
                _ => {}
            }
        }
        if dst.deref { continue; }
        if dst.off == 0 && dst.ty == body.locals[dst.local].ty {
            st.retain(|k, _| k.0 != dst.local);
        } else if let Some(m) = moved(st, &Place { off: 0, ty: body.locals[dst.local].ty.clone(), ..dst.clone() }) {
            report(dst.local, *span, m, None);
        }
    }
}
