use super::wasm::*;
use crate::avm2::value::Value;

#[derive(Clone, Debug)]
pub(super) struct MemLayout {
    slots_ptr: u32,
    value_size: u32,
    tags: Vec<(u32, u8, u8)>,
    num_off: u32,
    int_off: u32,
}

pub(super) fn value_bytes(v: Value<'_>) -> Vec<u8> {
    let size = std::mem::size_of::<Value>();
    let mut buf = std::mem::MaybeUninit::<Value>::zeroed();
    unsafe {
        buf.as_mut_ptr().write(v);
        let p = buf.as_ptr() as *const u8;
        (0..size)
            .map(|i| std::ptr::read_volatile(p.add(i)))
            .collect()
    }
}

pub(super) fn find_bytes(hay: &[u8], needle: &[u8]) -> Vec<usize> {
    (0..=hay.len().saturating_sub(needle.len()))
        .filter(|&k| &hay[k..k + needle.len()] == needle)
        .collect()
}

pub(super) fn probe_layout() -> Option<MemLayout> {
    if std::mem::size_of::<usize>() != 4 {
        return None;
    }
    let size = std::mem::size_of::<Value>();
    if std::mem::size_of::<gc_arena::lock::Lock<Value>>() != size {
        return None;
    }
    let n1 = value_bytes(Value::Number(1.5));
    let n2 = value_bytes(Value::Number(-2.25));
    let i1 = value_bytes(Value::Integer(5));
    let i2 = value_bytes(Value::Integer(-7));
    let others = [
        value_bytes(Value::Null),
        value_bytes(Value::Undefined),
        value_bytes(Value::Bool(true)),
        value_bytes(Value::Bool(false)),
    ];
    let tag_pos: Vec<usize> = (0..size)
        .filter(|&k| n1[k] == n2[k] && i1[k] == i2[k] && n1[k] != i1[k])
        .collect();
    if tag_pos.is_empty() || tag_pos.len() > 4 {
        return None;
    }
    for o in &others {
        if tag_pos.iter().all(|&k| o[k] == n1[k]) || tag_pos.iter().all(|&k| o[k] == i1[k]) {
            return None;
        }
    }
    let num_off = *find_bytes(&n1, &1.5f64.to_le_bytes())
        .iter()
        .find(|&&k| find_bytes(&n2, &(-2.25f64).to_le_bytes()).contains(&k))?;
    let int_off = *find_bytes(&i1, &5i32.to_le_bytes())
        .iter()
        .find(|&&k| find_bytes(&i2, &(-7i32).to_le_bytes()).contains(&k))?;
    for &k in &tag_pos {
        if (num_off..num_off + 8).contains(&k) || (int_off..int_off + 4).contains(&k) {
            return None;
        }
    }
    let probe: Box<[u32]> = vec![11, 22, 33].into_boxed_slice();
    let data = probe.as_ptr() as usize;
    let raw: [usize; 2] = unsafe { std::mem::transmute::<Box<[u32]>, [usize; 2]>(probe) };
    let ptr_index = raw.iter().position(|&w| w == data)?;
    if raw[1 - ptr_index] != 3 {
        return None;
    }
    let _ = unsafe { std::mem::transmute::<[usize; 2], Box<[u32]>>(raw) };
    Some(MemLayout {
        slots_ptr: (crate::avm2::object::SLOTS_FIELD_OFFSET + ptr_index * 4) as u32,
        value_size: size as u32,
        tags: tag_pos.iter().map(|&k| (k as u32, n1[k], i1[k])).collect(),
        num_off: num_off as u32,
        int_off: int_off as u32,
    })
}

thread_local! {
    static LAYOUT: Option<MemLayout> = probe_layout();
}

pub(super) fn layout() -> Option<MemLayout> {
    LAYOUT.with(|l| l.clone())
}

pub(super) fn emit_slots_addr(c: &mut Code, m: &MemLayout, recv: u32, addr: u32) {
    c.get(recv)
        .op(0xab)
        .op(0x28)
        .u32(0)
        .u32(m.slots_ptr)
        .set(addr);
}

pub(super) fn emit_tag_test(c: &mut Code, m: &MemLayout, addr: u32, base: u32, int: bool) {
    for (i, &(off, num_tag, int_tag)) in m.tags.iter().enumerate() {
        let tag = if int { int_tag } else { num_tag };
        c.get(addr)
            .op(0x2d)
            .u32(0)
            .u32(base + off)
            .i32c(tag as i32)
            .op(0x46);
        if i > 0 {
            c.op(0x71);
        }
    }
}

pub(super) fn emit_inline_num_load(c: &mut Code, m: &MemLayout, recv: u32, slot: u32, addr: u32) {
    let base = slot * m.value_size;
    emit_slots_addr(c, m, recv, addr);
    emit_tag_test(c, m, addr, base, false);
    c.op(0x04).op(F64);
    c.get(addr).op(0x2b).u32(0).u32(base + m.num_off);
    c.op(0x05);
    emit_tag_test(c, m, addr, base, true);
    c.op(0x04).op(F64);
    c.get(addr).op(0x28).u32(0).u32(base + m.int_off).op(0xb7);
    c.op(0x05);
    c.get(recv).i32c(slot as i32).op(0x10).u32(F_GET_NUM);
    c.op(0x0b);
    c.op(0x0b);
}

pub(super) fn emit_inline_store(
    c: &mut Code,
    m: &MemLayout,
    recv: u32,
    value: u32,
    slot: u32,
    addr: u32,
    int: bool,
) {
    let base = slot * m.value_size;
    emit_slots_addr(c, m, recv, addr);
    if int {
        c.get(addr)
            .get(value)
            .toi32()
            .op(0x36)
            .u32(0)
            .u32(base + m.int_off);
    } else {
        c.get(addr).get(value).op(0x39).u32(0).u32(base + m.num_off);
    }
    for &(off, num_tag, int_tag) in &m.tags {
        let tag = if int { int_tag } else { num_tag };
        c.get(addr).i32c(tag as i32).op(0x3a).u32(0).u32(base + off);
    }
}
