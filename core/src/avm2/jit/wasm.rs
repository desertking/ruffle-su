pub(super) struct Code {
    pub(super) bytes: Vec<u8>,
}

impl Code {
    pub(super) fn op(&mut self, b: u8) -> &mut Self {
        self.bytes.push(b);
        self
    }
    pub(super) fn u32(&mut self, mut v: u32) -> &mut Self {
        loop {
            let byte = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                self.bytes.push(byte);
                return self;
            }
            self.bytes.push(byte | 0x80);
        }
    }
    pub(super) fn i32(&mut self, mut v: i32) -> &mut Self {
        loop {
            let byte = (v & 0x7f) as u8;
            v >>= 7;
            let done = (v == 0 && byte & 0x40 == 0) || (v == -1 && byte & 0x40 != 0);
            if done {
                self.bytes.push(byte);
                return self;
            }
            self.bytes.push(byte | 0x80);
        }
    }
    pub(super) fn name(&mut self, name: &str) -> &mut Self {
        self.u32(name.len() as u32);
        self.bytes.extend_from_slice(name.as_bytes());
        self
    }
    pub(super) fn get(&mut self, l: u32) -> &mut Self {
        self.op(0x20).u32(l)
    }
    pub(super) fn set(&mut self, l: u32) -> &mut Self {
        self.op(0x21).u32(l)
    }
    pub(super) fn f64c(&mut self, v: f64) -> &mut Self {
        self.op(0x44);
        self.bytes.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub(super) fn i32c(&mut self, v: i32) -> &mut Self {
        self.op(0x41).i32(v)
    }
    pub(super) fn toi32(&mut self) -> &mut Self {
        self.op(0x10).u32(F_TOI32)
    }
    pub(super) fn truthy(&mut self, l: u32) -> &mut Self {
        self.get(l)
            .get(l)
            .op(0x61)
            .get(l)
            .f64c(0.0)
            .op(0x62)
            .op(0x71)
    }
}

pub(super) const F64: u8 = 0x7c;
pub(super) const I32: u8 = 0x7f;

pub(super) fn section(out: &mut Vec<u8>, id: u8, body: &[u8]) {
    out.push(id);
    let mut c = Code { bytes: Vec::new() };
    c.u32(body.len() as u32);
    out.extend_from_slice(&c.bytes);
    out.extend_from_slice(body);
}

pub(super) fn toi32_body() -> Vec<u8> {
    let mut c = Code { bytes: Vec::new() };
    c.u32(1).u32(1).op(F64);
    c.get(0).op(0x9d).op(0x22).u32(1);
    c.op(0x99).f64c(2147483648.0).op(0x63).op(0x04).op(0x40);
    c.get(1).op(0xaa).op(0x0f);
    c.op(0x0b);
    c.get(1)
        .get(1)
        .op(0xa1)
        .f64c(0.0)
        .op(0x62)
        .op(0x04)
        .op(0x40);
    c.i32c(0).op(0x0f);
    c.op(0x0b);
    c.get(1)
        .get(1)
        .f64c(1.0 / 4294967296.0)
        .op(0xa2)
        .op(0x9c)
        .f64c(4294967296.0)
        .op(0xa2)
        .op(0xa1);
    c.op(0xb0).op(0xa7);
    c.op(0x0b);
    c.bytes
}

pub const IMPORT_MODULE: &str = "ruffle";
pub const MEMORY_IMPORT: &str = "memory";
pub const ENTRY_EXPORT: &str = "run";

pub const HELPERS: [(&str, u32); 9] = [
    ("get_number", 2),
    ("get_object", 2),
    ("set_slot", 3),
    ("deopt_begin", 4),
    ("deopt_value", 5),
    ("push_arg", 5),
    ("call_method", 6),
    ("status", 7),
    ("call_native", 8),
];

pub(super) const F_GET_NUM: u32 = 0;
pub(super) const F_GET_OBJ: u32 = 1;
pub(super) const F_SET: u32 = 2;
pub(super) const F_DEOPT_BEGIN: u32 = 3;
pub(super) const F_DEOPT_VAL: u32 = 4;
pub(super) const F_ARG: u32 = 5;
pub(super) const F_CALL: u32 = 6;
pub(super) const F_STATUS: u32 = 7;
pub(super) const F_NATIVE: u32 = 8;
pub(super) const F_TOI32: u32 = 9;
