use crate::avm2::activation::Activation;
use crate::avm2::class::Class;
use crate::avm2::function::FunctionArgs;
use crate::avm2::globals::slots::flash_geom_matrix as matrix_slots;
use crate::avm2::method::Method;
use crate::avm2::object::{Object, ScriptObject, TObject, VectorObject};
use crate::avm2::property::Property;
use crate::avm2::value::Value;
use crate::ecma_conversions::f64_to_wrapping_i32;
use swf::avm2::read::Reader;
use swf::avm2::types::{
    AbcFile, DefaultValue, Index, Method as AbcMethod, Multiname, Op, Trait, TraitKind,
};
use swf::extensions::ReadSwfExt;

const VERTEX_SIZE: usize = 8;
const ELEMENTS_PER_VERTEX: i64 = VERTEX_SIZE as i64;
const COLOR_OFFSET: usize = 2;
const ALPHA_OFFSET: usize = 5;

const COPY_TO: &[u64] = &[0xb5acf8c66b9c06db, 0xcf4570d1c12d0a12];
const TRANSFORM_VERTEX: &[u64] = &[0x048069fbf09cd9c6, 0x218f125e95eb7d70];
const SCALE_ALPHA: &[u64] = &[0xa96be421ce2fa547, 0xa980c77c42bb0697];

#[derive(Clone, Copy, Debug, Default)]
pub enum StarlingMethod {
    #[default]
    Unchecked,
    None,
    CopyTo(Slots),
    TransformVertex(Slots),
    ScaleAlpha(Slots),
}

#[derive(Clone, Copy, Debug)]
pub struct Slots {
    raw_data: usize,
    premultiplied_alpha: usize,
    num_vertices: usize,
}

struct Fnv(u64);

impl Fnv {
    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(0x100000001b3);
        }
    }

    fn write_u32(&mut self, value: u32) {
        self.write(&value.to_le_bytes());
    }

    fn write_u64(&mut self, value: u64) {
        self.write(&value.to_le_bytes());
    }

    fn write_usize(&mut self, value: usize) {
        self.write_u64(value as u64);
    }

    fn tag(&mut self, tag: &str) {
        self.write_usize(tag.len());
        self.write(tag.as_bytes());
    }

    fn string(&mut self, abc: &AbcFile, index: Index<String>) -> Option<()> {
        let string = match index.0 {
            0 => &[][..],
            index => abc.constant_pool.strings.get(index as usize - 1)?,
        };
        self.write_usize(string.len());
        self.write(string);
        Some(())
    }

    fn multiname(&mut self, abc: &AbcFile, index: Index<Multiname>) -> Option<()> {
        if index.0 == 0 {
            self.tag("*");
            return Some(());
        }
        match abc.constant_pool.multinames.get(index.0 as usize - 1)? {
            Multiname::QName { name, .. } | Multiname::Multiname { name, .. } => {
                self.tag("name");
                self.string(abc, *name)
            }
            Multiname::MultinameL { .. } => {
                self.tag("late");
                Some(())
            }
            Multiname::TypeName {
                base_type,
                parameters,
            } => {
                self.tag("type");
                self.multiname(abc, *base_type)?;
                self.write_usize(parameters.len());
                parameters.iter().try_for_each(|p| self.multiname(abc, *p))
            }
            _ => None,
        }
    }
    fn method(&mut self, abc: &AbcFile, method: &AbcMethod) -> Option<()> {
        let body = abc.method_bodies.get(method.body?.0 as usize)?;
        if !body.exceptions.is_empty() || !body.traits.is_empty() {
            return None;
        }

        self.multiname(abc, method.return_type)?;
        self.write_usize(method.params.len());
        for param in &method.params {
            self.multiname(abc, param.kind)?;
            match &param.default_value {
                None => self.tag("required"),
                Some(DefaultValue::Int(value)) => {
                    self.tag("int");
                    self.write_u32(*abc.constant_pool.ints.get(value.0 as usize - 1)? as u32);
                }
                _ => return None,
            }
        }

        let mut reader = Reader::new(&body.code);
        let mut ops = Vec::new();
        let mut starts = Vec::new();
        while !reader.as_slice().is_empty() {
            let start = reader.pos(&body.code);
            let op = reader.read_op().ok()?;
            starts.push((start, ops.len()));
            if !matches!(
                op,
                Op::Debug { .. } | Op::DebugFile { .. } | Op::DebugLine { .. }
            ) {
                ops.push((op, body.code[start], reader.pos(&body.code)));
            }
        }

        for (op, opcode, end) in &ops {
            self.write(&[*opcode]);
            match op {
                Op::GetLocal { index }
                | Op::SetLocal { index }
                | Op::IncLocalI { index }
                | Op::DecLocalI { index }
                | Op::Kill { index } => self.write_u32(*index),
                Op::GetScopeObject { index } => self.write_u32((*index).into()),
                Op::PushByte { value } => self.write_u32(*value as i8 as u32),
                Op::PushShort { value } => self.write_u32(*value as u32),
                Op::PushInt { value } => {
                    self.write_u32(*abc.constant_pool.ints.get(value.0 as usize - 1)? as u32)
                }
                Op::PushDouble { value } => {
                    let value = abc.constant_pool.doubles.get(value.0 as usize - 1)?;
                    self.write_u64(value.to_bits());
                }
                Op::GetProperty { index }
                | Op::SetProperty { index }
                | Op::InitProperty { index }
                | Op::FindProperty { index }
                | Op::FindPropStrict { index }
                | Op::GetLex { index }
                | Op::Coerce { index } => self.multiname(abc, *index)?,
                Op::CallProperty { index, num_args }
                | Op::CallPropVoid { index, num_args }
                | Op::ConstructProp { index, num_args } => {
                    self.multiname(abc, *index)?;
                    self.write_u32(*num_args);
                }
                Op::Jump { offset }
                | Op::IfTrue { offset }
                | Op::IfFalse { offset }
                | Op::IfEq { offset }
                | Op::IfNe { offset }
                | Op::IfLt { offset }
                | Op::IfNlt { offset }
                | Op::IfGe { offset }
                | Op::IfNge { offset }
                | Op::IfGt { offset }
                | Op::IfNgt { offset }
                | Op::IfLe { offset }
                | Op::IfNle { offset } => {
                    let target = end.checked_add_signed(*offset as isize)?;
                    let target = starts.binary_search_by_key(&target, |s| s.0).ok()?;
                    self.write_usize(starts[target].1);
                }
                Op::Add
                | Op::BitAnd
                | Op::BitOr
                | Op::ConvertB
                | Op::ConvertD
                | Op::ConvertI
                | Op::ConvertU
                | Op::CoerceA
                | Op::Divide
                | Op::Dup
                | Op::Equals
                | Op::GreaterThan
                | Op::IncrementI
                | Op::Label
                | Op::LessThan
                | Op::LShift
                | Op::Multiply
                | Op::Not
                | Op::Pop
                | Op::PopScope
                | Op::PushNaN
                | Op::PushScope
                | Op::ReturnValue
                | Op::ReturnVoid
                | Op::RShift
                | Op::Subtract => {}
                _ => return None,
            }
        }
        Some(())
    }
}

fn find_method<'a>(abc: &'a AbcFile, traits: &[Trait], name: &str) -> Option<&'a AbcMethod> {
    traits.iter().find_map(|t| {
        let TraitKind::Method { method, .. } = &t.kind else {
            return None;
        };
        let Multiname::QName { name: index, .. } =
            abc.constant_pool.multinames.get(t.name.0 as usize - 1)?
        else {
            return None;
        };
        let string = abc.constant_pool.strings.get(index.0 as usize - 1)?;
        (string == name.as_bytes()).then(|| abc.methods.get(method.0 as usize))?
    })
}

fn fingerprint(abc: &AbcFile, class_index: usize, names: &[&str]) -> Option<u64> {
    let class_init = abc.classes.get(class_index)?.init_method.0;
    let traits = &abc.instances[class_index].traits;

    let mut hash = Fnv(0xcbf29ce484222325);
    hash.method(abc, abc.methods.get(class_init as usize)?)?;
    for name in names {
        hash.method(abc, find_method(abc, traits, name)?)?;
    }
    Some(hash.0)
}

fn slots(class: Class<'_>) -> Option<Slots> {
    let traits = class.vtable().resolved_traits();
    let slot = |name: &[u8]| {
        let mut found = traits.iter().filter(|(n, _, _)| **n == *name);
        match (found.next()?.2, found.next()) {
            (Property::Slot { slot_id }, None) => Some(*slot_id),
            _ => None,
        }
    };
    Some(Slots {
        raw_data: slot(b"mRawData")?,
        premultiplied_alpha: slot(b"mPremultipliedAlpha")?,
        num_vertices: slot(b"mNumVertices")?,
    })
}

fn recognize(method: Method<'_>) -> Option<StarlingMethod> {
    let class = method.bound_class()?;
    if *class.name().local_name() != *b"VertexData" {
        return None;
    }

    let abc = method.abc();
    let index = method.abc_method_index();
    let class_index = abc.instances.iter().position(|i| {
        i.traits
            .iter()
            .any(|t| matches!(&t.kind, TraitKind::Method { method, .. } if method.0 == index))
    })?;
    let traits = &abc.instances[class_index].traits;

    let is =
        |name| find_method(&abc, traits, name).is_some_and(|m| std::ptr::eq(m, method.method()));
    let fingerprint = |names| fingerprint(&abc, class_index, names);

    let slots = slots(class)?;
    let (known, fingerprint, result) = if is("copyTo") {
        (
            COPY_TO,
            fingerprint(&["copyTo"])?,
            StarlingMethod::CopyTo(slots),
        )
    } else if is("transformVertex") {
        (
            TRANSFORM_VERTEX,
            fingerprint(&["transformVertex", "getOffset"])?,
            StarlingMethod::TransformVertex(slots),
        )
    } else if is("scaleAlpha") {
        (
            SCALE_ALPHA,
            fingerprint(&[
                "scaleAlpha",
                "getAlpha",
                "setAlpha",
                "getColor",
                "setColor",
                "getOffset",
            ])?,
            StarlingMethod::ScaleAlpha(slots),
        )
    } else {
        return None;
    };

    if known.contains(&fingerprint) {
        Some(result)
    } else {
        tracing::debug!("Unknown Starling VertexData version: {result:?} {fingerprint:#018x}");
        None
    }
}
#[inline(always)]
pub fn try_exec<'gc>(
    method: Method<'gc>,
    receiver: Value<'gc>,
    arguments: FunctionArgs<'_, 'gc>,
    activation: &mut Activation<'_, 'gc>,
) -> bool {
    let kind = method.starling();
    match kind.get() {
        StarlingMethod::None => false,
        StarlingMethod::Unchecked => {
            kind.set(recognize(method).unwrap_or(StarlingMethod::None));
            try_known(method, receiver, arguments, activation).is_some()
        }
        _ => try_known(method, receiver, arguments, activation).is_some(),
    }
}

#[inline(never)]
fn try_known<'gc>(
    method: Method<'gc>,
    receiver: Value<'gc>,
    arguments: FunctionArgs<'_, 'gc>,
    activation: &mut Activation<'_, 'gc>,
) -> Option<()> {
    let class = method.bound_class()?;
    let this = instance_of(receiver, class)?;
    match method.starling().get() {
        StarlingMethod::Unchecked | StarlingMethod::None => None,
        StarlingMethod::CopyTo(slots) => copy_to(this, class, slots, arguments, activation),
        StarlingMethod::TransformVertex(slots) => {
            transform_vertex(this, slots, arguments, activation)
        }
        StarlingMethod::ScaleAlpha(slots) => scale_alpha(this, slots, arguments, activation),
    }
}

fn instance_of<'gc>(value: Value<'gc>, class: Class<'gc>) -> Option<ScriptObject<'gc>> {
    let object = value.as_object()?.as_script_object()?;
    (object.instance_class() == class).then_some(object)
}

fn raw_data(object: ScriptObject<'_>, slots: Slots) -> Option<VectorObject<'_>> {
    object
        .get_slot(slots.raw_data)
        .as_object()?
        .as_vector_object()
        .filter(|v| {
            v.storage()
                .value_type()
                .is_some_and(|c| c.is_builtin_number())
        })
}

fn number(arguments: FunctionArgs<'_, '_>, index: usize) -> Option<f64> {
    (index < arguments.len())
        .then(|| arguments.get_at(index).try_as_f64())
        .flatten()
}

fn int(arguments: FunctionArgs<'_, '_>, index: usize, default: Option<i32>) -> Option<i64> {
    if index >= arguments.len() {
        return default.map(i64::from);
    }
    number(arguments, index).map(|n| f64_to_wrapping_i32(n).into())
}

fn clamp_count(this: ScriptObject<'_>, slots: Slots, id: i64, count: i64) -> Option<i64> {
    let num_vertices: i64 = this.get_slot(slots.num_vertices).as_i32().into();
    let count = if count < 0 || id + count > num_vertices {
        num_vertices - id
    } else {
        count
    };
    i32::try_from(count).ok().map(i64::from)
}

fn range(start: i64, end: i64, length: usize) -> Option<std::ops::Range<usize>> {
    let range = usize::try_from(start).ok()?..usize::try_from(end).ok()?;
    (range.start <= range.end && range.end <= length && range.end <= i32::MAX as usize)
        .then_some(range)
}

fn copy_to<'gc>(
    this: ScriptObject<'gc>,
    class: Class<'gc>,
    slots: Slots,
    arguments: FunctionArgs<'_, 'gc>,
    activation: &mut Activation<'_, 'gc>,
) -> Option<()> {
    if !(1..=4).contains(&arguments.len()) {
        return None;
    }
    let target = raw_data(instance_of(arguments.get_at(0), class)?, slots)?;
    let source = raw_data(this, slots)?;
    if Object::ptr_eq(source, target) {
        return None;
    }

    let target_id = int(arguments, 1, Some(0))?;
    let id = int(arguments, 2, Some(0))?;
    let count = clamp_count(this, slots, id, int(arguments, 3, Some(-1))?)?;
    let start = id * ELEMENTS_PER_VERTEX;
    let end = (count * ELEMENTS_PER_VERTEX).max(start);
    let target_start = target_id * ELEMENTS_PER_VERTEX;

    let source = source.storage();
    let source_range = range(start, end, source.length())?;
    let target_range = range(
        target_start,
        target_start + end - start,
        target.storage().length(),
    )?;

    let mut target = target.storage_mut(activation.gc());
    let source = &source.storage()[source_range];
    for (to, from) in target.storage_slice_mut()[target_range]
        .iter_mut()
        .zip(source)
    {
        *to = Value::Number(from.as_f64());
    }
    Some(())
}

fn transform_vertex<'gc>(
    this: ScriptObject<'gc>,
    slots: Slots,
    arguments: FunctionArgs<'_, 'gc>,
    activation: &mut Activation<'_, 'gc>,
) -> Option<()> {
    if !(2..=3).contains(&arguments.len()) {
        return None;
    }
    let id = int(arguments, 0, None)?;
    let matrix_class = activation.avm2().classes().matrix.inner_class_definition();
    let matrix = instance_of(arguments.get_at(1), matrix_class)?;
    let count = int(arguments, 2, Some(1))?.max(0);
    let raw_data = raw_data(this, slots)?;
    let range = range(
        id * ELEMENTS_PER_VERTEX,
        (id + count) * ELEMENTS_PER_VERTEX,
        raw_data.storage().length(),
    )?;

    let [a, b, c, d, tx, ty] = [
        matrix_slots::A,
        matrix_slots::B,
        matrix_slots::C,
        matrix_slots::D,
        matrix_slots::TX,
        matrix_slots::TY,
    ]
    .map(|slot| matrix.get_slot(slot).as_f64());

    let mut raw_data = raw_data.storage_mut(activation.gc());
    for vertex in raw_data.storage_slice_mut()[range]
        .as_chunks_mut::<VERTEX_SIZE>()
        .0
    {
        let x = vertex[0].as_f64();
        let y = vertex[1].as_f64();
        vertex[0] = Value::Number(a * x + c * y + tx);
        vertex[1] = Value::Number(d * y + b * x + ty);
    }
    Some(())
}

fn scale_alpha<'gc>(
    this: ScriptObject<'gc>,
    slots: Slots,
    arguments: FunctionArgs<'_, 'gc>,
    activation: &mut Activation<'_, 'gc>,
) -> Option<()> {
    if !(2..=3).contains(&arguments.len()) {
        return None;
    }
    let id = int(arguments, 0, None)?;
    let factor = number(arguments, 1)?;
    let count = int(arguments, 2, Some(1))?;
    if factor == 1.0 {
        return Some(());
    }

    let count = clamp_count(this, slots, id, count)?.max(0);
    let raw_data = raw_data(this, slots)?;
    let range = range(
        id * ELEMENTS_PER_VERTEX,
        (id + count) * ELEMENTS_PER_VERTEX,
        raw_data.storage().length(),
    )?;
    let Value::Bool(premultiplied) = this.get_slot(slots.premultiplied_alpha) else {
        return None;
    };

    let mut raw_data = raw_data.storage_mut(activation.gc());
    for vertex in raw_data.storage_slice_mut()[range]
        .as_chunks_mut::<VERTEX_SIZE>()
        .0
    {
        let old_alpha = vertex[ALPHA_OFFSET].as_f64();
        let mut alpha = old_alpha * factor;
        if premultiplied {
            if alpha < 0.001 {
                alpha = 0.001;
            }
            let [red, green, blue] = [0, 1, 2].map(|i| {
                if old_alpha == 0.0 {
                    0
                } else {
                    let channel = vertex[COLOR_OFFSET + i].as_f64();
                    f64_to_wrapping_i32(channel / old_alpha * 255.0)
                }
            });
            let color = red << 16 | green << 8 | blue;
            for (i, shift) in [16, 8, 0].into_iter().enumerate() {
                let channel = f64::from(color >> shift & 0xFF);
                vertex[COLOR_OFFSET + i] = Value::Number(channel / 255.0 * alpha);
            }
        }
        vertex[ALPHA_OFFSET] = Value::Number(alpha);
    }
    Some(())
}
