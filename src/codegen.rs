//! Generates machine code from MIR with Cranelift.
use crate::ast::Mode;
use crate::diag::{Source, Span};
use crate::image::{self, Call, DescInfo, Fix, Image, Reloc, Target};
use crate::loops;
use crate::mir::*;
use cranelift_codegen::binemit::Reloc as Raw;
use cranelift_codegen::control::ControlPlane;
use cranelift_codegen::inline::{Inline, InlineCommand};
use cranelift_codegen::ir::condcodes::{FloatCC, IntCC};
use cranelift_codegen::ir::{self, types::{F32, F64, I16, I32, I64, I8}, AbiParam, InstBuilder, MemFlagsData, StackSlotData, StackSlotKind, Value};
use cranelift_codegen::isa::{CallConv, OwnedTargetIsa};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_codegen::{Context, MachDebugTagPos, RelocTarget};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use std::collections::HashMap;

struct Gen<'a> {
    isa: OwnedTargetIsa,
    conv: CallConv,
    types: &'a Types,
    src: &'a Source,
    bodies: &'a [Body],
    threads: bool,
    image: Image,
    rt: HashMap<&'static str, u32>,
    texts: HashMap<&'static str, u32>,
    descs: HashMap<Ty, u32>,
    /// The numbers of the places calls are made from: (function, line)
    places: HashMap<(u32, i64), u32>,
}

/// `portable`: the generated file must also work on another computer, so only instructions
/// found on every processor are used.
pub fn generate(src: &Source, low: &crate::lower::Lowered, entry: usize, portable: bool) -> Result<Image, String> {
    let mut flags = settings::builder();
    for (k, v) in [("opt_level", "speed"), ("use_colocated_libcalls", "false"), ("is_pic", "false"),
        ("enable_probestack", "true"), ("probestack_strategy", "inline"), ("enable_verifier", if cfg!(debug_assertions) { "true" } else { "false" })] {
        flags.set(k, v).map_err(|e| e.to_string())?;
    }
    let builder = cranelift_native::builder_with_options(!portable).map_err(|e| e.to_string())?;
    let isa = builder.finish(settings::Flags::new(flags)).map_err(|e| e.to_string())?;
    let conv = isa.default_call_conv();
    let mut g = Gen { isa, conv, types: &low.types, src, bodies: &low.bodies, threads: low.threads, image: Image::default(), rt: HashMap::new(), texts: HashMap::new(), descs: HashMap::new(), places: HashMap::new() };
    g.image.c = low.externs.clone();
    let mut ctx = Context::new();
    let mut fctx = FunctionBuilderContext::new();
    let mut ctrl = ControlPlane::default();
    let sizes: Vec<Option<ir::Function>> = (0..low.bodies.len()).map(|i| g.small(i, &mut fctx)).collect();
    let calls: Vec<Vec<usize>> = sizes.iter().map(|f| f.iter().flat_map(called).collect()).collect();
    let small: Vec<Small> = sizes.into_iter().enumerate().map(|(i, f)| f.map(|f| (f, recursive(&calls, i)))).collect();
    for (i, b) in low.bodies.iter().enumerate() {
        ctx.func = g.function(i, &mut fctx, !loops::is_leaf(b, g.types));
        ctx.inline(Inliner { small: &small, me: i, room: 600 }).map_err(|e| format!("{}: {e:?}", b.name))?;
        if std::env::var_os("KOLAY_CLIF").is_some() { eprintln!("; {}\n{}", b.name, ctx.func.display()); }
        if std::env::var_os("KOLAY_ASM").is_some() { ctx.set_disasm(true); }
        let out = ctx.compile(&*g.isa, &mut ctrl).map_err(|e| format!("{}: {:?}", b.name, e.inner))?;
        if let Some(v) = &out.vcode { eprintln!("; {}\n{v}", b.name); }
        let code = &mut g.image.code;
        code.resize(code.len().next_multiple_of(16), 0xcc);
        let start = code.len() as u32;
        g.image.funcs.push(start);
        code.extend_from_slice(out.code_buffer());
        // For the way to a crash: what every call in the code returns to, and the lines it stands for. A call from
        // code that was inlined has several.
        let frame = out.buffer.frame_layout().map_or(0, |l| l.frame_to_fp_offset);
        for t in out.buffer.debug_tags().filter(|t| t.pos == MachDebugTagPos::PostCall) {
            let tags: Vec<u32> = t.tags.iter().filter_map(|t| match t { ir::DebugTag::User(n) => Some(*n), _ => None }).collect();
            let native = tags.last().is_some_and(|t| t & 1 == 1);
            g.image.calls.push(Call { at: start + t.offset, frame, native, places: tags.iter().map(|t| t >> 1).collect() });
        }
        let relocs = out.buffer.relocs().to_vec();
        for r in relocs {
            let kind = match r.kind {
                Raw::Abs8 => Fix::Abs8,
                Raw::X86PCRel4 | Raw::X86CallPCRel4 => Fix::Rel4,
                Raw::Arm64Call => Fix::Arm26,
                k => return Err(format!("this processor is not supported yet ({k:?})")),
            };
            let to = match &r.target {
                RelocTarget::ExternalName(ir::ExternalName::User(n)) => {
                    let n = &ctx.func.params.user_named_funcs()[*n];
                    match n.namespace { 0 => Target::Func(n.index), 1 => Target::Rt(n.index), 2 => Target::Desc(n.index), 3 => Target::Text(n.index), _ => Target::C(n.index) }
                }
                t => return Err(format!("unexpected relocation: {t:?}")),
            };
            g.image.relocs.push(Reloc { at: start + r.offset, kind, to, add: r.addend });
        }
        ctx.clear();
    }
    g.image.names = low.bodies.iter().map(|b| b.name.clone()).collect();
    g.image.entry = entry as u32;
    g.image.files = src.files.iter().map(|f| f.path.clone()).collect();
    g.image.threads = g.threads;
    Ok(g.image)
}

/// A body that can be inlined at the call site, and whether it calls itself (even indirectly)
type Small = Option<(ir::Function, bool)>;

/// A function with more instructions than this is not inlined.
const SMALL: usize = 70;

fn called(f: &ir::Function) -> Vec<usize> {
    f.params.user_named_funcs().values().filter(|n| n.namespace == 0).map(|n| n.index as usize).collect()
}
fn recursive(calls: &[Vec<usize>], me: usize) -> bool {
    let mut seen = vec![false; calls.len()];
    let mut todo = calls[me].clone();
    while let Some(x) = todo.pop() {
        if x == me { return true; }
        if !std::mem::replace(&mut seen[x], true) { todo.extend(&calls[x]); }
    }
    false
}

/// Inlines short functions where they are called. `room` is how many instructions a body
/// may grow by. A function that calls itself is inlined one level deep.
struct Inliner<'a> { small: &'a [Small], me: usize, room: usize }
impl Inline for Inliner<'_> {
    fn inline(&mut self, caller: &ir::Function, _: ir::Inst, _: ir::Opcode, callee: ir::FuncRef, _: &[Value]) -> InlineCommand<'_> {
        let ir::ExternalName::User(n) = caller.dfg.ext_funcs[callee].name else { return InlineCommand::KeepCall };
        let n = &caller.params.user_named_funcs()[n];
        if n.namespace != 0 { return InlineCommand::KeepCall; }
        let Some((f, again)) = &self.small[n.index as usize] else { return InlineCommand::KeepCall };
        let size = f.dfg.num_insts();
        if size > self.room || (*again && n.index as usize != self.me) { return InlineCommand::KeepCall; }
        self.room -= size;
        InlineCommand::Inline { callee: std::borrow::Cow::Borrowed(f), visit_callee: !again }
    }
}

fn c_ty(t: CTy) -> ir::Type {
    match t {
        CTy::Int(8 | -8) | CTy::Bool => I8,
        CTy::Int(16 | -16) => I16,
        CTy::Int(32 | -32) => I32,
        CTy::F32 => F32,
        CTy::F64 => F64,
        _ => I64,
    }
}

fn ir_ty(s: &Slot) -> ir::Type { match s { Slot::I | Slot::B => I64, Slot::F => F64 } }

fn ty_of(a: &RtArg) -> &Ty { match a { RtArg::Desc(t) => t, _ => unreachable!() } }

impl Gen<'_> {
    /// The returned slots: the result, then the final states of the `mut` parameters.
    fn returns(&self, b: &Body) -> Vec<Slot> {
        let mut out = self.types.slots(&b.locals[b.ret].ty);
        for (l, m) in &b.params { if *m == Mode::Mut { out.extend(self.types.slots(&b.locals[*l].ty)); } }
        out
    }
    /// A one-slot result is returned in a register, a larger one is written to the address the caller gives.
    fn signature(&self, b: &Body) -> ir::Signature {
        let mut sig = ir::Signature::new(self.conv);
        // The stack limit
        sig.params.push(AbiParam::new(I64));
        for (l, _) in &b.params { for s in self.types.slots(&b.locals[*l].ty) { sig.params.push(AbiParam::new(ir_ty(&s))); } }
        let r = self.returns(b);
        match r.len() { 0 => {} 1 => sig.returns.push(AbiParam::new(ir_ty(&r[0]))), _ => sig.params.push(AbiParam::new(I64)) }
        sig
    }

    fn desc(&mut self, t: &Ty) -> u32 {
        if let Some(d) = self.descs.get(t) { return *d; }
        // For types that contain themselves through a list, space is reserved first and filled later.
        let id = self.image.descs.len() as u32;
        self.descs.insert(t.clone(), id);
        let slots = self.types.size(t) as u32;
        let mut d = DescInfo { slots, heap: !self.types.heap(t).is_empty(), kind: 4, name: String::new(), parts: vec![], cases: vec![], has: vec![], defaults: None };
        self.image.descs.push(DescInfo { slots, heap: false, kind: 4, name: String::new(), parts: vec![], cases: vec![], has: vec![], defaults: None });
        let mut part = |g: &mut Self, t: &Ty| { let i = g.desc(t); d.parts.push((String::new(), i)); };
        d.kind = match t {
            Ty::Int => 0,
            Ty::Float => 1,
            Ty::Bool => 2,
            Ty::Str => 3,
            Ty::Void | Ty::Bad => 4,
            Ty::List(t) => { part(self, t); image::LIST }
            Ty::Box(t) => { part(self, t); image::BOX }
            Ty::Dyn(i) => { for t in self.types.dyns[*i].cases.clone() { part(self, &t); } image::DYN }
            Ty::Map(k, v) => { part(self, k); part(self, v); part(self, &Ty::Tuple(vec![(**k).clone(), (**v).clone()])); image::MAP }
            Ty::Tuple(ts) => { for t in ts { part(self, t); } image::TUPLE }
            Ty::Fn(..) => image::FN,
            Ty::Param(_) => unreachable!("generic code is never run"),
            Ty::Opt(t) => { part(self, t); image::OPT }
            Ty::Res(t, e) => { part(self, t); part(self, e); image::RES }
            Ty::Handle(k, _) => { d.name = k.name().into(); image::HANDLE }
            Ty::Ptr => image::PTR,
            Ty::Byte => image::BYTE,
            Ty::Struct(i) => {
                let s = self.types.structs[*i].clone();
                d.name = s.name;
                d.defaults = s.defaults.map(|f| f as u32);
                d.has = s.has_default;
                match s.cases {
                    None => { d.parts = s.fields.iter().map(|(n, t)| (n.clone(), self.desc(t))).collect(); image::STRUCT }
                    Some(cs) => {
                        d.cases = cs.iter().enumerate().map(|(k, c)| (c.name.clone(), self.types.case_offset(*i, k, 0) as u32, c.fields.iter().map(|(n, t)| (n.clone(), self.desc(t))).collect())).collect();
                        image::ENUM
                    }
                }
            }
        };
        self.image.descs[id as usize] = d;
        id
    }

    fn function(&mut self, me: usize, fctx: &mut FunctionBuilderContext, check: bool) -> ir::Function {
        let b = &self.bodies[me];
        let mut f = ir::Function::with_name_signature(ir::UserFuncName::default(), self.signature(b));
        self.body(me, &mut f, fctx, check);
        f
    }
    /// A body that will be inlined has no stack check, the one in the function around it is enough.
    fn small(&mut self, me: usize, fctx: &mut FunctionBuilderContext) -> Option<ir::Function> {
        let b = &self.bodies[me];
        if b.blocks.iter().map(|b| b.sts.len() + 1).sum::<usize>() > SMALL { return None; }
        let f = self.function(me, fctx, false);
        (f.dfg.num_insts() <= SMALL).then_some(f)
    }

    fn body(&mut self, me: usize, func: &mut ir::Function, fctx: &mut FunctionBuilderContext, check: bool) {
        let b = &self.bodies[me];
        let returns = self.returns(b);
        let mut fb = FunctionBuilder::new(func, fctx);
        let vars: Vec<Vec<Variable>> = b.locals.iter()
            .map(|l| self.types.slots(&l.ty).iter().map(|s| fb.declare_var(ir_ty(s))).collect()).collect();
        let entry = fb.create_block();
        let blocks: Vec<ir::Block> = b.blocks.iter().map(|_| fb.create_block()).collect();
        fb.append_block_params_for_function_params(entry);
        fb.switch_to_block(entry);
        let args = fb.block_params(entry).to_vec();
        let mut k = 1;
        for (l, _) in &b.params { for v in &vars[*l] { fb.def_var(*v, args[k]); k += 1; } }
        let is_param = |l: usize| b.params.iter().any(|(p, _)| *p == l);
        let (zi, zf) = (fb.ins().iconst(I64, 0), fb.ins().f64const(0.0));
        for (l, vs) in vars.iter().enumerate() {
            if is_param(l) { continue; }
            for (v, s) in vs.iter().zip(self.types.slots(&b.locals[l].ty)) { fb.def_var(*v, if s == Slot::F { zf } else { zi }); }
        }
        let ret_ptr = (returns.len() > 1).then(|| args[k]);
        let limit = args[0];
        let loops = loops::find(b);
        let heads = loops.iter().map(|l| l.lists.iter().map(|_| (fb.declare_var(I64), fb.declare_var(I64))).collect()).collect();
        let mut f = Fun { g: self, fb, me, at: b.span, b, vars, blocks, ret_ptr, limit, traps: HashMap::new(), loops, heads, here: 0, checked: vec![] };
        // The stack check
        if check {
            let sp = f.fb.ins().get_stack_pointer(I64);
            let low = f.fb.ins().icmp(IntCC::UnsignedLessThan, sp, limit);
            f.trap_if(low, 2, b.span);
        }
        let first = f.blocks[0];
        f.fb.ins().jump(first, &[]);
        for i in 0..b.blocks.len() {
            let bl = f.blocks[i];
            f.fb.switch_to_block(bl);
            f.here = i;
            f.checked.clear();
            for (s, span) in &b.blocks[i].sts { f.st(s, *span); }
            f.end(&b.blocks[i].term);
        }
        for ((code, line), bl) in std::mem::take(&mut f.traps) {
            f.fb.switch_to_block(bl);
            f.fb.set_cold_block(bl);
            let (c, l) = (f.int(code), f.int(line));
            let call = f.call_rt_inst("rt_trap", &[c, l], &[]);
            f.mark(call, line, true);
            f.fb.ins().trap(ir::TrapCode::unwrap_user(1));
        }
        f.fb.seal_all_blocks();
        let cfg = f.g.isa.frontend_config();
        f.fb.finalize(cfg);
    }
}

struct Fun<'g, 'a, 'f> {
    g: &'g mut Gen<'a>,
    fb: FunctionBuilder<'f>,
    /// The number of this function
    me: usize,
    /// The statement being generated
    at: Span,
    b: &'g Body,
    vars: Vec<Vec<Variable>>,
    blocks: Vec<ir::Block>,
    ret_ptr: Option<Value>,
    limit: Value,
    traps: HashMap<(i64, i64), ir::Block>,
    loops: Vec<loops::Loop>,
    /// The list headers read ahead of each loop: data address and length
    heads: Vec<Vec<(Variable, Variable)>>,
    /// The block being generated
    here: BlockId,
    /// The (index, length) pairs already bounds checked in this block
    checked: Vec<(Value, Value)>,
}

impl Fun<'_, '_, '_> {
    fn int(&mut self, v: i64) -> Value { self.fb.ins().iconst(I64, v) }
    fn line(&self, s: Span) -> i64 { self.g.src.place(s) }

    fn trap_if(&mut self, c: Value, code: i64, span: Span) {
        let key = (code, self.line(span));
        let bad = match self.traps.get(&key) { Some(b) => *b, None => { let b = self.fb.create_block(); self.traps.insert(key, b); b } };
        let next = self.fb.create_block();
        self.fb.ins().brif(c, bad, &[], next, &[]);
        self.fb.switch_to_block(next);
        self.fb.seal_block(next);
    }

    fn symbol(&mut self, namespace: u32, index: u32) -> ir::ExternalName {
        ir::ExternalName::user(self.fb.func.declare_imported_user_function(ir::UserExternalName { namespace, index }))
    }
    /// An address that is known only after loading
    fn address(&mut self, namespace: u32, index: u32) -> Value {
        let name = self.symbol(namespace, index);
        let gv = self.fb.create_global_value(ir::GlobalValueData::Symbol { name, offset: 0.into(), colocated: false, tls: false });
        self.fb.ins().symbol_value(I64, gv)
    }
    fn import(&mut self, namespace: u32, index: u32, signature: ir::Signature) -> ir::FuncRef {
        let (name, signature) = (self.symbol(namespace, index), self.fb.import_signature(signature));
        self.fb.import_function(ir::ExtFuncData { name, signature, colocated: namespace == 0, patchable: false })
    }
    fn func(&mut self, i: usize) -> ir::FuncRef { let s = self.g.signature(&self.g.bodies[i]); self.import(0, i as u32, s) }

    /// Remembers where a call is made from. `native`: it leaves the generated code.
    fn mark(&mut self, call: ir::Inst, line: i64, native: bool) {
        let next = self.g.places.len() as u32;
        let id = *self.g.places.entry((self.me as u32, line)).or_insert(next);
        if id == next { self.g.image.places.push((self.me as u32, line as u64)); }
        self.fb.func.debug_tags.set(call, [ir::DebugTag::User(id << 1 | native as u32)]);
    }
    fn call_rt(&mut self, name: &'static str, args: &[Value], rets: &[ir::Type]) -> Vec<Value> {
        let c = self.call_rt_inst(name, args, rets);
        self.mark(c, self.line(self.at), true);
        self.fb.inst_results(c).to_vec()
    }
    fn call_rt_inst(&mut self, name: &'static str, args: &[Value], rets: &[ir::Type]) -> ir::Inst {
        let next = self.g.rt.len() as u32;
        let id = *self.g.rt.entry(name).or_insert(next);
        if id == next { self.g.image.rt.push(name.into()); }
        let mut sig = ir::Signature::new(self.g.conv);
        for a in args { sig.params.push(AbiParam::new(self.fb.func.dfg.value_type(*a))); }
        for r in rets { sig.returns.push(AbiParam::new(*r)); }
        let r = self.import(1, id, sig);
        self.fb.ins().call(r, args)
    }

    fn stack(&mut self, slots: usize) -> Value {
        let s = self.fb.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, (slots.max(1) * 8) as u32, 3));
        self.fb.ins().stack_addr(I64, s, 0)
    }
    fn load(&mut self, addr: Value, off: usize, slots: &[Slot]) -> Vec<Value> {
        slots.iter().enumerate().map(|(i, s)| {
            let at = ((off + i) * 8) as i32;
            match s { Slot::B => self.fb.ins().uload8(I64, MemFlagsData::trusted(), addr, at), s => self.fb.ins().load(ir_ty(s), MemFlagsData::trusted(), addr, at) }
        }).collect()
    }
    /// Writes to a place of known type. A `bool` in a list is one byte, writing a full slot would damage its neighbour.
    fn store_as(&mut self, addr: Value, off: usize, vals: &[Value], ty: &Ty) {
        for ((i, v), s) in vals.iter().enumerate().zip(self.g.types.slots(ty)) {
            let at = ((off + i) * 8) as i32;
            if s == Slot::B { self.fb.ins().istore8(MemFlagsData::trusted(), *v, addr, at); } else { self.fb.ins().store(MemFlagsData::trusted(), *v, addr, at); }
        }
    }
    fn store(&mut self, addr: Value, off: usize, vals: &[Value]) {
        for (i, v) in vals.iter().enumerate() { self.fb.ins().store(MemFlagsData::trusted(), *v, addr, ((off + i) * 8) as i32); }
    }

    fn read(&mut self, p: &Place) -> Vec<Value> {
        let slots = self.g.types.slots(&p.ty);
        if p.deref {
            let a = self.fb.use_var(self.vars[p.local][0]);
            return self.load(a, p.off, &slots);
        }
        (0..slots.len()).map(|i| self.fb.use_var(self.vars[p.local][p.off + i])).collect()
    }
    fn write(&mut self, p: &Place, vals: &[Value]) {
        if p.deref {
            let a = self.fb.use_var(self.vars[p.local][0]);
            return self.store_as(a, p.off, vals, &p.ty);
        }
        for (i, v) in vals.iter().enumerate() { self.fb.def_var(self.vars[p.local][p.off + i], *v); }
    }
    fn zeros(&mut self, t: &Ty) -> Vec<Value> {
        self.g.types.slots(t).iter().map(|s| match s { Slot::F => self.fb.ins().f64const(0.0), _ => self.fb.ins().iconst(I64, 0) }).collect()
    }
    fn operand(&mut self, o: &Operand) -> Vec<Value> {
        match o {
            Operand::Int(v) => vec![self.int(*v)],
            Operand::Float(v) => vec![self.fb.ins().f64const(*v)],
            Operand::Str(s) => {
                let next = self.g.texts.len() as u32;
                let id = *self.g.texts.entry(s).or_insert(next);
                if id == next { self.g.image.texts.push(s.to_string()); }
                vec![self.int(0), self.address(3, id), self.int(s.len() as i64)]
            }
            Operand::Copy(p) => self.read(p),
            Operand::Move(p) => {
                let v = self.read(p);
                for (off, _) in self.g.types.heap(&p.ty) {
                    let z = self.int(0);
                    self.write(&Place { off: p.off + off, ty: Ty::Int, ..p.clone() }, &[z]);
                }
                v
            }
            Operand::Zero(t) => self.zeros(t),
            Operand::ZeroOf(l) => { let t = self.b.locals[*l].ty.clone(); self.zeros(&t) }
        }
    }
    fn one(&mut self, o: &Operand) -> Value { self.operand(o)[0] }
    fn bool(&mut self, c: Value) -> Vec<Value> { vec![self.fb.ins().uextend(I64, c)] }
    fn desc(&mut self, t: &Ty) -> Value { let i = self.g.desc(t); self.address(2, i) }

    /// Runs `f` for a slot that is not zero.
    fn if_nonzero(&mut self, v: Value, f: impl FnOnce(&mut Self)) {
        let (yes, next) = (self.fb.create_block(), self.fb.create_block());
        self.fb.ins().brif(v, yes, &[], next, &[]);
        self.fb.switch_to_block(yes);
        self.fb.seal_block(yes);
        f(self);
        self.fb.ins().jump(next, &[]);
        self.fb.switch_to_block(next);
        self.fb.seal_block(next);
    }

    fn st(&mut self, s: &St, span: Span) {
        self.at = span;
        match s {
            St::Touch(..) | St::Gone(_) => {}
            St::Drop(p) => {
                for (off, kind) in self.g.types.heap(&p.ty) {
                    let place = Place { off: p.off + off, ty: Ty::Int, ..p.clone() };
                    let v = self.read(&place)[0];
                    self.if_nonzero(v, |f| match &kind {
                        Heap::Map(t) => { let d = f.desc(t); f.call_rt("rt_map_drop", &[v, d], &[]); }
                        Heap::Str => { f.call_rt("rt_str_release", &[v], &[]); }
                        Heap::Fn => { f.call_rt("rt_fn_release", &[v], &[]); }
                        Heap::Handle => { f.call_rt("rt_handle_release", &[v], &[]); }
                        Heap::Guard => { f.call_rt("rt_shared_close", &[v], &[]); }
                        Heap::List(t) => { let d = f.desc(t); f.call_rt("rt_list_drop", &[v, d], &[]); }
                        Heap::Box(t) => { let d = f.desc(t); f.call_rt("rt_box_drop", &[v, d], &[]); }
                        Heap::Dyn(t) => { let d = f.desc(t); f.call_rt("rt_dyn_drop", &[v, d], &[]); }
                    });
                    let z = self.int(0);
                    self.write(&place, &[z]);
                }
            }
            St::Set(p, rv) => {
                let v = self.rvalue(rv, &p.ty, span);
                self.write(p, &v);
            }
        }
    }

    fn rvalue(&mut self, rv: &Rv, ty: &Ty, span: Span) -> Vec<Value> {
        match rv {
            Rv::Use(o) => self.operand(o),
            Rv::Pack(os) => os.iter().flat_map(|o| self.operand(o)).collect(),
            Rv::Clone(o) => {
                let mut v = self.operand(o);
                for (off, kind) in self.g.types.heap(ty) {
                    match kind {
                        Heap::Str | Heap::Fn | Heap::Handle => {
                            let owner = v[off];
                            self.if_nonzero(owner, |f| {
                                if f.g.threads {
                                    let one = f.int(1);
                                    f.fb.ins().atomic_rmw(I64, MemFlagsData::trusted(), ir::AtomicRmwOp::Add, owner, one);
                                    return;
                                }
                                let n = f.fb.ins().load(I64, MemFlagsData::trusted(), owner, 0);
                                let n = f.fb.ins().iadd_imm_s(n, 1);
                                f.fb.ins().store(MemFlagsData::trusted(), n, owner, 0);
                            });
                        }
                        Heap::Guard => unreachable!("a guard is never copied"),
                        Heap::List(ref t) | Heap::Map(ref t) | Heap::Box(ref t) | Heap::Dyn(ref t) => {
                            let name = match kind { Heap::Map(_) => "rt_map_clone", Heap::Box(_) => "rt_box_clone", Heap::Dyn(_) => "rt_dyn_clone", _ => "rt_list_clone" };
                            // The list of a missing value is zero and is not copied.
                            let old = v[off];
                            let r = self.fb.declare_var(I64);
                            self.fb.def_var(r, old);
                            self.if_nonzero(old, |f| {
                                let d = f.desc(t);
                                let n = f.call_rt(name, &[old, d], &[I64])[0];
                                f.fb.def_var(r, n);
                            });
                            v[off] = self.fb.use_var(r);
                        }
                    }
                }
                v
            }
            Rv::Bin(op, a, b) => {
                if let (Op::Mul, Operand::Int(c @ 2..), x) | (Op::Mul, x, Operand::Int(c @ 2..)) = (op, a, b) {
                    let x = self.one(x);
                    return vec![self.mul_const(x, *c, span)];
                }
                if let (Op::Div | Op::Rem, x, Operand::Int(c @ 1..)) = (op, a, b) {
                    let x = self.one(x);
                    return vec![if *op == Op::Div { self.fb.ins().sdiv_imm_s(x, *c) } else { self.fb.ins().srem_imm_s(x, *c) }];
                }
                let (x, y) = (self.one(a), self.one(b));
                let v = if self.fb.func.dfg.value_type(x) == F64 { self.float_op(*op, x, y) } else { self.int_op(*op, x, y, span) };
                if self.fb.func.dfg.value_type(v) == I8 { self.bool(v) } else { vec![v] }
            }
            Rv::Not(a) => { let v = self.one(a); vec![self.fb.ins().bxor_imm_s(v, 1)] }
            Rv::NegF(a) => { let v = self.one(a); vec![self.fb.ins().fneg(v)] }
            Rv::IntToFloat(a) => { let v = self.one(a); vec![self.fb.ins().fcvt_from_sint(F64, v)] }
            Rv::Eq(a, b, t) => {
                let (pa, pb) = (self.spill(a), self.spill(b));
                let d = self.desc(t);
                self.call_rt("rt_eq", &[pa, pb, d], &[I64])
            }
            Rv::ListLen(l) => vec![self.header(l, true)],
            Rv::BoxAt(b) => {
                let b = self.one(b);
                let at = self.fb.declare_var(I64);
                self.fb.def_var(at, b);
                let empty = self.fb.ins().icmp_imm_s(IntCC::Equal, b, 0);
                self.if_nonzero(empty, |f| { let none = f.call_rt("rt_box_none", &[], &[I64])[0]; f.fb.def_var(at, none); });
                vec![self.fb.use_var(at)]
            }
            Rv::Elem { list, index, ty } => {
                let i = self.one(index);
                let len = self.header(list, true);
                // If the same element is used several times in a row, its bounds are checked once.
                if self.checked.contains(&(i, len)) { return vec![self.elem_at(list, i, ty)]; }
                self.checked.push((i, len));
                let bad = self.fb.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, i, len);
                let (fail, next) = (self.fb.create_block(), self.fb.create_block());
                self.fb.set_cold_block(fail);
                self.fb.ins().brif(bad, fail, &[], next, &[]);
                self.fb.switch_to_block(fail);
                let line = self.line(span);
                let line = self.int(line);
                self.call_rt("rt_trap_index", &[i, len, line], &[]);
                self.fb.ins().trap(ir::TrapCode::unwrap_user(1));
                self.fb.switch_to_block(next);
                self.fb.seal_block(next);
                vec![self.elem_at(list, i, ty)]
            }
            Rv::ElemUnchecked { list, index, ty } => { let i = self.one(index); vec![self.elem_at(list, i, ty)] }
            Rv::Format(ops, tys) | Rv::Append(_, ops, tys) => {
                let buf = self.call_rt("rt_fmt_new", &[], &[I64])[0];
                for (o, t) in ops.iter().zip(tys) {
                    match t {
                        Ty::Str => { let v = self.operand(o); self.call_rt("rt_fmt_str", &[buf, v[0], v[1], v[2]], &[]); }
                        Ty::Int => { let v = self.one(o); self.call_rt("rt_fmt_int", &[buf, v], &[]); }
                        _ => { let p = self.spill(o); let d = self.desc(t); self.call_rt("rt_fmt_any", &[buf, p, d], &[]); }
                    }
                }
                let out = self.stack(3);
                if let Rv::Append(s, ..) = rv { let s = self.operand(s); self.call_rt("rt_fmt_add", &[buf, s[0], s[1], s[2], out], &[]); } else { self.call_rt("rt_fmt_end", &[buf, out], &[]); }
                self.load(out, 0, &[Slot::I; 3])
            }
            Rv::Call { func, args, outs } => {
                let mut vals = vec![self.limit];
                vals.extend(args.iter().flat_map(|a| self.operand(a)));
                let mut rets = self.g.types.slots(ty);
                for p in outs { rets.extend(self.g.types.slots(&p.ty)); }
                let ptr = (rets.len() > 1).then(|| self.stack(rets.len()));
                vals.extend(ptr);
                let r = self.func(*func);
                let c = self.fb.ins().call(r, &vals);
                self.mark(c, self.line(span), false);
                let mut res = match ptr { Some(p) => self.load(p, 0, &rets), None => self.fb.inst_results(c).to_vec() };
                let mut rest = res.split_off(self.g.types.size(ty));
                for p in outs {
                    let tail = rest.split_off(self.g.types.size(&p.ty));
                    self.write(p, &rest);
                    rest = tail;
                }
                res
            }
            Rv::Closure { func, env, env_ty, heap } => {
                let vals: Vec<Value> = env.iter().flat_map(|o| self.operand(o)).collect();
                let code = self.address(0, *func as u32);
                let d = self.desc(env_ty);
                let p = if *heap { self.call_rt("rt_fn_new", &[code, d], &[I64])[0] } else {
                    let p = self.stack(3 + vals.len());
                    let zero = self.int(0);
                    self.store(p, 0, &[zero, code, d]);
                    p
                };
                self.store(p, 3, &vals);
                vec![p]
            }
            Rv::CallPtr { f, args, arg_tys } => {
                let f = self.one(f);
                let mut vals = vec![self.limit, f];
                for a in args { vals.extend(self.operand(a)); }
                let slots = self.g.types.slots(ty);
                let mut sig = ir::Signature::new(self.g.conv);
                sig.params.extend([AbiParam::new(I64); 2]);
                for t in arg_tys { for s in self.g.types.slots(t) { sig.params.push(AbiParam::new(ir_ty(&s))); } }
                let ptr = (slots.len() > 1).then(|| self.stack(slots.len()));
                if ptr.is_some() { sig.params.push(AbiParam::new(I64)); }
                if slots.len() == 1 { sig.returns.push(AbiParam::new(ir_ty(&slots[0]))); }
                vals.extend(ptr);
                let sig = self.fb.import_signature(sig);
                let code = self.fb.ins().load(I64, MemFlagsData::trusted(), f, 8);
                let c = self.fb.ins().call_indirect(sig, code, &vals);
                self.mark(c, self.line(span), false);
                match ptr { Some(p) => self.load(p, 0, &slots), None => self.fb.inst_results(c).to_vec() }
            }
            Rv::C { func, args, ret, outs } => self.c_call(*func, args, *ret, outs, span),
            Rv::Rt("rt_push", args) if self.g.types.size(ty_of(&args[2])) > 0 => {
                let (RtArg::Val(l), RtArg::Ptr(v), RtArg::Desc(t)) = (&args[0], &args[1], &args[2]) else { unreachable!() };
                let (l, v) = (self.one(l), self.operand(v));
                let flags = MemFlagsData::trusted();
                let (len, cap) = (self.fb.ins().load(I64, flags, l, 8), self.fb.ins().load(I64, flags, l, 16));
                let (slow, fast, next) = (self.fb.create_block(), self.fb.create_block(), self.fb.create_block());
                self.fb.set_cold_block(slow);
                let full = self.fb.ins().icmp(IntCC::Equal, len, cap);
                self.fb.ins().brif(full, slow, &[], fast, &[]);
                self.fb.switch_to_block(slow);
                let (p, d) = (self.stack(v.len()), self.desc(t));
                self.store(p, 0, &v);
                self.call_rt("rt_push", &[l, p, d], &[]);
                self.fb.ins().jump(next, &[]);
                self.fb.switch_to_block(fast);
                let to = self.elem(l, len, t);
                self.store_as(to, 0, &v, t);
                let len = self.fb.ins().iadd_imm_s(len, 1);
                self.fb.ins().store(flags, len, l, 8);
                self.fb.ins().jump(next, &[]);
                self.fb.switch_to_block(next);
                vec![]
            }
            Rv::Rt("rt_map_hole", args) => {
                let (RtArg::Val(m), RtArg::Val(i)) = (&args[0], &args[1]) else { unreachable!() };
                let (m, i) = (self.one(m), self.one(i));
                let holes = self.fb.ins().load(I64, MemFlagsData::trusted(), m, 32);
                let r = self.fb.declare_var(I64);
                self.fb.def_var(r, holes);
                self.if_nonzero(holes, |f| { let h = f.call_rt("rt_map_hole", &[m, i], &[I64])[0]; f.fb.def_var(r, h); });
                vec![self.fb.use_var(r)]
            }
            Rv::Rt(name, args) => {
                let mut vals = vec![];
                for a in args {
                    match a {
                        RtArg::Val(o) => vals.extend(self.operand(o)),
                        RtArg::Ptr(o) => { let p = self.spill(o); vals.push(p) }
                        RtArg::Desc(t) => { let d = self.desc(t); vals.push(d) }
                        RtArg::Code(f) => { let a = self.address(0, *f as u32); vals.push(a) }
                    }
                }
                let slots = self.g.types.slots(ty);
                if slots.len() > 1 {
                    let out = self.stack(slots.len());
                    vals.push(out);
                    self.call_rt(name, &vals, &[]);
                    return self.load(out, 0, &slots);
                }
                let r: Vec<ir::Type> = slots.iter().map(ir_ty).collect();
                self.call_rt(name, &vals, &r)
            }
        }
    }

    /// Converts a value of the language to the form C expects.
    fn to_c(&mut self, v: Value, t: CTy, line: Value) -> Value {
        match t {
            CTy::Int(64) | CTy::F64 | CTy::Ptr => v,
            CTy::Int(n) => {
                let bits = self.int(n as i64);
                let v = self.call_rt("rt_c_int", &[v, bits, line], &[I64])[0];
                self.fb.ins().ireduce(c_ty(t), v)
            }
            CTy::Bool => self.fb.ins().ireduce(I8, v),
            CTy::F32 => self.fb.ins().fdemote(F32, v),
            CTy::Str | CTy::OptStr | CTy::Void => unreachable!("strings are converted separately"),
        }
    }
    fn from_c(&mut self, v: Value, t: CTy) -> Value {
        match t {
            CTy::Int(64) | CTy::F64 | CTy::Ptr => v,
            CTy::Int(n) if n < 0 => self.fb.ins().uextend(I64, v),
            CTy::Int(_) => self.fb.ins().sextend(I64, v),
            CTy::Bool => { let b = self.fb.ins().icmp_imm_u(IntCC::NotEqual, v, 0); self.fb.ins().uextend(I64, b) }
            CTy::F32 => self.fb.ins().fpromote(F64, v),
            CTy::Str | CTy::OptStr | CTy::Void => unreachable!("strings are converted separately"),
        }
    }
    fn c_call(&mut self, func: usize, args: &[(Operand, CTy, bool)], ret: CTy, outs: &[Place], span: Span) -> Vec<Value> {
        let line = self.line(span);
        let line = self.int(line);
        let mut sig = ir::Signature::new(self.g.conv);
        let param = |t: CTy| match t { CTy::Int(n) if n < 0 => AbiParam::new(c_ty(t)).uext(), CTy::Int(_) => AbiParam::new(c_ty(t)).sext(), CTy::Bool => AbiParam::new(I8).uext(), t => AbiParam::new(c_ty(t)) };
        let (mut vals, mut texts, mut slots) = (vec![], vec![], vec![]);
        for (o, t, by_ref) in args {
            let v = self.operand(o);
            if *t == CTy::Str {
                let p = self.call_rt("rt_c_text", &[v[0], v[1], v[2], line], &[I64])[0];
                texts.push(p);
                vals.push(p);
                sig.params.push(AbiParam::new(I64));
                continue;
            }
            let v = self.to_c(v[0], *t, line);
            if *by_ref {
                let p = self.stack(1);
                self.fb.ins().store(MemFlagsData::trusted(), v, p, 0);
                slots.push((p, *t));
                vals.push(p);
                sig.params.push(AbiParam::new(I64));
            } else {
                vals.push(v);
                sig.params.push(param(*t));
            }
        }
        if ret != CTy::Void { sig.returns.push(param(ret)); }
        let f = self.address(4, func as u32);
        let sig = self.fb.import_signature(sig);
        let c = self.fb.ins().call_indirect(sig, f, &vals);
        self.mark(c, self.line(self.at), true);
        let r = self.fb.inst_results(c).first().copied();
        // C may be pointing into the text we passed, so the result is copied before that text is freed.
        let out = match ret {
            CTy::Void => vec![],
            CTy::Str => { let p = self.stack(3); self.call_rt("rt_c_str", &[r.unwrap(), line, p], &[]); self.load(p, 0, &[Slot::I; 3]) }
            CTy::OptStr => { let p = self.stack(4); self.call_rt("rt_c_opt_str", &[r.unwrap(), p], &[]); self.load(p, 0, &[Slot::I; 4]) }
            t => vec![self.from_c(r.unwrap(), t)],
        };
        for p in texts { self.call_rt("rt_c_free", &[p], &[]); }
        for ((p, t), to) in slots.into_iter().zip(outs) {
            let v = self.fb.ins().load(c_ty(t), MemFlagsData::trusted(), p, 0);
            let v = self.from_c(v, t);
            self.write(to, &[v]);
        }
        out
    }

    fn spill(&mut self, o: &Operand) -> Value {
        let v = self.operand(o);
        let p = self.stack(v.len());
        self.store(p, 0, &v);
        p
    }

    /// The data address of the list (or its length, for `len`). If it was read before the loop, it comes from there.
    fn header(&mut self, list: &Operand, len: bool) -> Value {
        if let Operand::Copy(Place { local, deref: false, off, ty: Ty::List(_) }) = list {
            for (l, vars) in self.loops.iter().zip(&self.heads) {
                if !l.inside[self.here] { continue; }
                if let Some(k) = l.lists.iter().position(|x| *x == (*local, *off)) { return self.fb.use_var(if len { vars[k].1 } else { vars[k].0 }); }
            }
        }
        // The entry count of a Map comes right after its list (`runtime::Map::live`).
        let at = match (len, list) { (false, _) => 0, (_, Operand::Copy(Place { ty: Ty::Map(..), .. })) => 24, _ => 8 };
        let l = self.one(list);
        self.fb.ins().load(I64, MemFlagsData::trusted(), l, at)
    }
    /// Reads the headers when entering a loop.
    fn enter(&mut self, k: usize) {
        for ((local, off), (data, len)) in self.loops[k].lists.clone().into_iter().zip(self.heads[k].clone()) {
            let l = self.fb.use_var(self.vars[local][off]);
            let zero = self.int(0);
            self.fb.def_var(data, zero);
            self.fb.def_var(len, zero);
            // A moved list is zero. The loop does not use it, but we would be reading it here.
            self.if_nonzero(l, |f| {
                let v = f.load(l, 0, &[Slot::I; 2]);
                f.fb.def_var(data, v[0]);
                f.fb.def_var(len, v[1]);
            });
        }
    }

    fn elem_at(&mut self, list: &Operand, i: Value, ty: &Ty) -> Value {
        let data = self.header(list, false);
        self.offset(data, i, ty)
    }
    fn elem(&mut self, list: Value, i: Value, ty: &Ty) -> Value {
        let data = self.fb.ins().load(I64, MemFlagsData::trusted(), list, 0);
        self.offset(data, i, ty)
    }
    fn offset(&mut self, data: Value, i: Value, ty: &Ty) -> Value {
        let off = self.fb.ins().imul_imm_s(i, self.g.types.stride(ty) as i64);
        self.fb.ins().iadd(data, off)
    }

    fn float_op(&mut self, op: Op, x: Value, y: Value) -> Value {
        let cc = match op {
            Op::Add | Op::Inc => return self.fb.ins().fadd(x, y),
            Op::Sub => return self.fb.ins().fsub(x, y),
            Op::Mul => return self.fb.ins().fmul(x, y),
            Op::Div => return self.fb.ins().fdiv(x, y),
            Op::Rem => unreachable!("float remainder uses rt_fmod"),
            Op::Eq => FloatCC::Equal, Op::Ne => FloatCC::NotEqual, Op::Lt => FloatCC::LessThan,
            Op::Le => FloatCC::LessThanOrEqual, Op::Gt => FloatCC::GreaterThan, Op::Ge => FloatCC::GreaterThanOrEqual,
        };
        self.fb.ins().fcmp(cc, x, y)
    }

    /// Multiplication by a constant. Overflow is detected from `x`, not from the result, so the product does not wait for it.
    fn mul_const(&mut self, x: Value, c: i64, span: Span) -> Value {
        let (low, high) = (i64::MIN / c, i64::MAX / c);
        let from = self.fb.ins().iadd_imm_s(x, low.wrapping_neg());
        let most = self.int(high.wrapping_sub(low));
        let bad = self.fb.ins().icmp(IntCC::UnsignedGreaterThan, from, most);
        self.trap_if(bad, 0, span);
        // 3, 5 and 9 fit in a single add instruction.
        if let 3 | 5 | 9 = c { let y = self.fb.ins().ishl_imm_u(x, (c - 1).trailing_zeros() as i64); return self.fb.ins().iadd(x, y); }
        self.fb.ins().imul_imm_s(x, c)
    }

    /// The divisor is not zero. If both numbers fit in 32 bits, the much faster 32-bit
    /// division is used.
    fn divide(&mut self, quotient: bool, x: Value, y: Value, span: Span) -> Value {
        let (small, large, next) = (self.fb.create_block(), self.fb.create_block(), self.fb.create_block());
        let out = self.fb.append_block_param(next, I64);
        let both = self.fb.ins().bor(x, y);
        let high = self.fb.ins().ushr_imm_u(both, 32);
        self.fb.ins().brif(high, large, &[], small, &[]);
        self.fb.switch_to_block(small);
        let (a, b) = (self.fb.ins().ireduce(I32, x), self.fb.ins().ireduce(I32, y));
        let r = if quotient { self.fb.ins().udiv(a, b) } else { self.fb.ins().urem(a, b) };
        let r = self.fb.ins().uextend(I64, r);
        self.fb.ins().jump(next, &[r.into()]);
        self.fb.switch_to_block(large);
        let m = self.fb.ins().icmp_imm_s(IntCC::Equal, y, -1);
        let n = self.fb.ins().icmp_imm_s(IntCC::Equal, x, i64::MIN);
        let bad = self.fb.ins().band(m, n);
        self.trap_if(bad, 0, span);
        let r = if quotient { self.fb.ins().sdiv(x, y) } else { self.fb.ins().srem(x, y) };
        self.fb.ins().jump(next, &[r.into()]);
        self.fb.switch_to_block(next);
        out
    }

    fn int_op(&mut self, op: Op, x: Value, y: Value, span: Span) -> Value {
        let cc = match op {
            Op::Inc => return self.fb.ins().iadd(x, y),
            Op::Add | Op::Sub | Op::Mul => {
                let (v, o) = match op {
                    Op::Add => self.fb.ins().sadd_overflow(x, y),
                    Op::Sub => self.fb.ins().ssub_overflow(x, y),
                    _ => self.fb.ins().smul_overflow(x, y),
                };
                self.trap_if(o, 0, span);
                return v;
            }
            Op::Div | Op::Rem => {
                let z = self.fb.ins().icmp_imm_s(IntCC::Equal, y, 0);
                self.trap_if(z, 1, span);
                return self.divide(op == Op::Div, x, y, span);
            }
            Op::Eq => IntCC::Equal, Op::Ne => IntCC::NotEqual, Op::Lt => IntCC::SignedLessThan,
            Op::Le => IntCC::SignedLessThanOrEqual, Op::Gt => IntCC::SignedGreaterThan, Op::Ge => IntCC::SignedGreaterThanOrEqual,
        };
        self.fb.ins().icmp(cc, x, y)
    }

    /// `c` was tested just now. If the target only looks at it again, where it goes is already known.
    fn known(&self, c: &Operand, yes: bool, mut to: BlockId) -> BlockId {
        let Operand::Copy(p) = c else { return to };
        for _ in 0..8 {
            let b = &self.b.blocks[to];
            if !loops::only_if(b) || self.loops.iter().any(|l| l.head == to) { break; }
            let next = match &b.term { Term::If(Operand::Copy(q), x, y) if p == q => if yes { *x } else { *y }, _ => break };
            if self.loops.iter().any(|l| l.head == next) { break; }
            to = next;
        }
        to
    }

    fn end(&mut self, t: &Term) {
        match t {
            Term::Goto(t) => {
                if let Some(k) = self.loops.iter().position(|l| l.head == *t && !l.inside[self.here]) { self.enter(k); }
                // If the target holds just one condition, it is tested here without jumping (as in `a && b`).
                let b = self.b;
                if loops::only_if(&b.blocks[*t]) && !self.loops.iter().any(|l| l.head == *t) { return self.end(&b.blocks[*t].term); }
                let b = self.blocks[*t];
                self.fb.ins().jump(b, &[]);
            }
            Term::If(c, a, b) => {
                let (a, b) = (self.known(c, true, *a), self.known(c, false, *b));
                let c = self.one(c);
                let (a, b) = (self.blocks[a], self.blocks[b]);
                self.fb.ins().brif(c, a, &[], b, &[]);
            }
            Term::Return => {
                let b = self.b;
                let mut vals: Vec<Value> = self.vars[b.ret].clone().iter().map(|v| self.fb.use_var(*v)).collect();
                for (l, m) in &b.params {
                    if *m == Mode::Mut { for v in self.vars[*l].clone() { vals.push(self.fb.use_var(v)); } }
                }
                match self.ret_ptr {
                    Some(p) => { self.store(p, 0, &vals); self.fb.ins().return_(&[]); }
                    None => { self.fb.ins().return_(&vals); }
                }
            }
            // Blocks that are never reached
            Term::None | Term::Unreachable => { self.fb.ins().trap(ir::TrapCode::unwrap_user(2)); }
        }
    }
}
