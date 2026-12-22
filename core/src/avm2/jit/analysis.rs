use crate::avm2::op::Op;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RetKind {
    Void,
    Num,
    Bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Ty {
    Num,
    Bool,
    Undef,
    Mixed,
}

impl Ty {
    pub(super) fn numeric(self) -> bool {
        matches!(self, Ty::Num | Ty::Bool)
    }
}

pub(super) fn join(a: Ty, b: Ty) -> Ty {
    if a == b { a } else { Ty::Mixed }
}

#[derive(Clone, PartialEq, Debug)]
pub(super) struct St {
    pub(super) locals: Vec<Ty>,
    pub(super) stack: Vec<Ty>,
}

pub(super) struct Analysis {
    pub(super) entry: Vec<Option<St>>,
    pub(super) block_starts: Vec<usize>,
    pub(super) ret: Option<RetKind>,
}

pub(super) fn analyze<'gc>(ops: &[Op<'gc>], init: Vec<Ty>) -> Result<Analysis, String> {
    let n = ops.len();
    let num_locals = init.len();
    let mut entry: Vec<Option<St>> = vec![None; n];
    let mut leaders = vec![false; n + 1];
    let mut ret: Option<RetKind> = None;
    leaders[0] = true;
    let mut work = vec![0usize];
    entry[0] = Some(St {
        locals: init,
        stack: Vec::new(),
    });

    let fail = |ip: usize, op: &Op<'gc>, why: &str| {
        let next: Vec<String> = ops[ip + 1..(ip + 4).min(n)]
            .iter()
            .map(|o| format!("{o:?}").chars().take(60).collect())
            .collect();
        format!("ip {ip} {op:?}: {why} / next {next:?}")
    };

    while let Some(ip) = work.pop() {
        let mut st = entry[ip].clone().ok_or("no state")?;
        let op = &ops[ip];
        let mut succ: Vec<usize> = Vec::new();
        let mut falls = true;
        macro_rules! pop {
            () => {
                st.stack.pop().ok_or_else(|| fail(ip, op, "underflow"))?
            };
        }
        macro_rules! need {
            ($c:expr, $why:expr) => {
                if !$c {
                    return Err(fail(ip, op, $why));
                }
            };
        }
        let local_ok = |index: u32| (index as usize) < num_locals;
        match op {
            Op::PushDouble { .. } | Op::PushInt { .. } | Op::PushUint { .. } => {
                st.stack.push(Ty::Num)
            }
            Op::PushTrue | Op::PushFalse => st.stack.push(Ty::Bool),
            Op::GetLocal { index } => {
                need!(local_ok(*index), "local");
                st.stack.push(st.locals[*index as usize]);
            }
            Op::SetLocal { index } | Op::StoreLocal { index } => {
                need!(local_ok(*index), "local");
                let t = if matches!(op, Op::SetLocal { .. }) {
                    pop!()
                } else {
                    *st.stack.last().ok_or("underflow")?
                };
                st.locals[*index as usize] = t;
            }
            Op::Kill { index } => {
                need!(local_ok(*index), "local");
                st.locals[*index as usize] = Ty::Undef;
            }
            Op::IncLocal { index }
            | Op::IncLocalI { index }
            | Op::DecLocal { index }
            | Op::DecLocalI { index } => {
                need!(local_ok(*index), "local");
                let t = st.locals[*index as usize];
                need!(t.numeric() || t == Ty::Undef, "inc type");
                st.locals[*index as usize] = Ty::Num;
            }
            Op::Pop => {
                pop!();
            }
            Op::Dup => {
                let t = *st.stack.last().ok_or("underflow")?;
                st.stack.push(t);
            }
            Op::Swap => {
                let len = st.stack.len();
                need!(len >= 2, "underflow");
                st.stack.swap(len - 1, len - 2);
            }
            Op::Nop | Op::Debug { .. } | Op::DebugLine { .. } | Op::DebugFile { .. } => {}
            Op::Equals | Op::StrictEquals => {
                let b = pop!();
                let a = pop!();
                need!(a == Ty::Num && b == Ty::Num, "equals type");
                st.stack.push(Ty::Bool);
            }
            Op::LessThan | Op::LessEquals | Op::GreaterThan | Op::GreaterEquals => {
                let b = pop!();
                let a = pop!();
                need!(a.numeric() && b.numeric(), "compare type");
                st.stack.push(Ty::Bool);
            }
            Op::Not => {
                let t = pop!();
                need!(t.numeric(), "not type");
                st.stack.push(Ty::Bool);
            }
            Op::IfTrue { offset } | Op::IfFalse { offset } => {
                let t = pop!();
                need!(t.numeric(), "branch type");
                succ.push(*offset);
            }
            Op::Jump { offset } => {
                succ.push(*offset);
                falls = false;
            }
            Op::PopJump { offset } => {
                pop!();
                succ.push(*offset);
                falls = false;
            }
            Op::ReturnValue { .. } => {
                let t = pop!();
                let k = match t {
                    Ty::Num => RetKind::Num,
                    Ty::Bool => RetKind::Bool,
                    _ => return Err(fail(ip, op, "return type")),
                };
                need!(ret.is_none() || ret == Some(k), "return kinds");
                ret = Some(k);
                falls = false;
            }
            Op::ReturnVoid { return_type } => {
                need!(
                    return_type.is_none_or(|c| c.is_builtin_void()),
                    "return void type"
                );
                need!(ret.is_none() || ret == Some(RetKind::Void), "return kinds");
                ret = Some(RetKind::Void);
                falls = false;
            }
            Op::CoerceD | Op::CoerceI | Op::CoerceU => {
                let t = pop!();
                need!(t.numeric(), "coerce num");
                st.stack.push(Ty::Num);
            }
            Op::CoerceDSwapPop | Op::CoerceISwapPop | Op::CoerceUSwapPop => {
                let t = pop!();
                pop!();
                need!(t.numeric(), "coerce num");
                st.stack.push(Ty::Num);
            }
            Op::Add { .. }
            | Op::AddI
            | Op::Subtract { .. }
            | Op::SubtractI
            | Op::Multiply
            | Op::MultiplyI
            | Op::Divide
            | Op::BitAnd
            | Op::BitOr
            | Op::BitXor
            | Op::LShift
            | Op::RShift
            | Op::URShift => {
                let b = pop!();
                let a = pop!();
                need!(a.numeric() && b.numeric(), "arith type");
                st.stack.push(Ty::Num);
            }
            Op::Negate
            | Op::NegateI
            | Op::Increment
            | Op::IncrementI
            | Op::Decrement
            | Op::DecrementI
            | Op::BitNot => {
                let t = pop!();
                need!(t.numeric(), "unary type");
                st.stack.push(Ty::Num);
            }
            _ => return Err(fail(ip, op, "unsupported")),
        }
        if !succ.is_empty() || !falls {
            leaders[ip + 1] = true;
        }
        for &t in &succ {
            need!(t < n, "target");
            leaders[t] = true;
        }
        if falls {
            need!(ip + 1 < n, "fallthrough");
            succ.push(ip + 1);
        }
        for t in succ {
            match &mut entry[t] {
                Some(existing) => {
                    need!(existing.stack.len() == st.stack.len(), "stack depth");
                    let mut changed = false;
                    for (e, s) in existing
                        .stack
                        .iter_mut()
                        .chain(existing.locals.iter_mut())
                        .zip(st.stack.iter().chain(st.locals.iter()))
                    {
                        let j = join(*e, *s);
                        if j != *e {
                            *e = j;
                            changed = true;
                        }
                    }
                    if changed {
                        work.push(t);
                    }
                }
                slot @ None => {
                    *slot = Some(st.clone());
                    work.push(t);
                }
            }
        }
    }

    let block_starts: Vec<usize> = (0..n).filter(|&i| leaders[i]).collect();
    Ok(Analysis {
        entry,
        block_starts,
        ret,
    })
}
