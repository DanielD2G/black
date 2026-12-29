use super::{
    BOOL, Builder, DEPTH_SLOT, FLOAT, OUTPUT_COUNT, Parameter, REGISTERS, Result, VECTOR, emit,
    word,
};

#[path = "dxil/bitstream.rs"]
mod bitstream;
#[path = "dxil/flow.rs"]
mod flow;
#[path = "dxil/grid.rs"]
mod grid;
#[path = "dxil/group.rs"]
mod group;
#[path = "dxil/linear.rs"]
mod linear;
#[path = "dxil/locals.rs"]
mod locals;
#[path = "dxil/resources.rs"]
mod resources;
#[path = "dxil/window.rs"]
mod window;
pub(super) use resources::{ElementAccess, raw_buffer, raw_load, storage_block};
#[path = "dxil/scalar.rs"]
mod scalar;
#[path = "dxil/wave.rs"]
mod wave;
use bitstream::{ATTACHMENT, CONSTANTS, FUNCTION, METADATA, MODULE, Records, SYMBOLS, TYPES};
use scalar::ScalarTypes;

pub(super) const TYPED_HEAP: u64 = RESOURCE_HEAP | 0x800;
pub(super) const WAVE_OPS: u64 = 1 << 14;
pub(super) const PARTITION: u64 = RESOURCE_HEAP | WAVE_OPS | (1 << 15);
pub(super) const RESOURCE_HEAP: u64 = 1 << 25;
const SAMPLER_HEAP: u64 = 1 << 26;
pub(super) const HEAP_FLAGS: u64 = RESOURCE_HEAP | SAMPLER_HEAP;

#[derive(Clone, Copy, PartialEq)]
enum Value {
    Entry,
    Shared(group::Shared),
    GroupAddress(group::Address),
    Barrier(u64),
    Quad(u64, bool),
    Local(u64, u32, u32),
    Table(u64, u32, u32),
    Address(u64, u32, bool),
    Lifetime(u64),
    BytePtr(u64),
    Load(u64, bool),
    Store(u64),
    Tertiary(u64),
    FloatClass(u64),
    FloatOp(u64, u8),
    UnpackHalf(u64),
    IntegerBinary(u64),
    ResourceOp(u64, u32),
    #[cfg(any(test, feature = "ssbo-dxil"))]
    Ssbo(u64, u32, bool),
    Wave(u64, u32, bool),
    Ballot(u32),
    IntBufferLoad(u64),
    IntRawLoad(u64),
    UIntTextureLoad(u64),
    UIntTexel(u32),
    HeapConstantRow(u32, u32, u32),
    HeapAddress(u32, u32, u32),
    HeapRawRow(resources::HeapIndex),
    HeapWords([u32; 4], u32),
    HeapIndex(resources::HeapIndex),
    HeapHandle(resources::HeapIndex, bool),
    ResourcePtr(u32),
    Binding(resources::Register),
    Properties(u32, u32),
    Unannotated(usize),
    Handle(usize),
    FloatUndef,
    Row(u32, u32),
    IntRow(u32, u32),
    Dimensions(u32),
    Discard(u64),
    Condition(u32),
    Bool(bool),
    Int(u32),
    Byte(u32),
    Integer(u32, bool),
    Int64(u64),
    Undef,
    Array,
    Literal(u32),
    Input(u32, u32),
    Float(u32),
}

fn at<T>(slice: &[T], id: u64) -> Result<&T> {
    slice
        .get(id as usize)
        .ok_or_else(|| "DXIL index out of range".into())
}

fn ascii(fields: &[u64], text: &str) -> bool {
    fields.iter().copied().eq(text.bytes().map(u64::from))
}

fn semantic_name(fields: &[u64], name: &str) -> bool {
    fields.len() == name.len()
        && fields
            .iter()
            .zip(name.bytes())
            .all(|(&c, b)| c < 128 && (c as u8).eq_ignore_ascii_case(&b))
}

fn declarations(records: &Records, b: &mut Builder) -> Result<(Vec<Value>, ScalarTypes)> {
    let sums = b.guarded_heap && b.wave_requested && b.heap_flags == RESOURCE_HEAP;
    let mixed_buffers = cfg!(all(feature = "ssbo-dxil", feature = "guarded-dxil"))
        && b.guarded_heap
        && !b.wave_requested
        && b.heap_flags == HEAP_FLAGS
        && b.compute_group.is_some();
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Type<'a> {
        Void,
        F32,
        I32,
        I64,
        I8,
        I1,
        I8Ptr,
        GroupPtr(u64),
        FloatVector(u32),
        Struct(u32),
        StructPtr(u32),
        Handle,
        Binding,
        Properties,
        Row,
        IntRow,
        Sample,
        IntSample,
        FourI32,
        Dimensions,
        Function(&'a [u64]),
        Array(u64),
        Other,
    }
    use Type::*;
    let groups = cfg!(feature = "ssbo-dxil") && b.d3d12 && b.compute_group.is_some();
    let mut types = records.iter(TYPES);
    let Some((1, [count])) = types.next() else {
        return Err("DXIL type count".into());
    };
    if *count > 32768 {
        return Err("DXIL type count".into());
    }
    // STRUCT_NAME introduces the following type without taking a type ID.
    let mut entries = Vec::with_capacity(*count as usize);
    let mut scalar = ScalarTypes::default();
    let mut named: Option<&[u64]> = None;
    for (kind, fields) in types {
        let name = named.take().unwrap_or(&[]);
        if !name.is_empty() && !matches!(kind, 6 | 20) {
            return Err("DXIL named type".into());
        }
        entries.push(match (kind, fields) {
            (19, _) => {
                if fields.is_empty() || fields.iter().any(|&ch| !(1..=255).contains(&ch)) {
                    return Err("DXIL type name".into());
                }
                named = Some(fields);
                continue;
            }
            (2, []) => Void,
            (3, []) => {
                scalar.float.get_or_insert(entries.len() as u64);
                F32
            }
            (7, [32]) => {
                scalar.integer.get_or_insert(entries.len() as u64);
                I32
            }
            (7, [64]) => {
                scalar.wide.get_or_insert(entries.len() as u64);
                I64
            }
            (7, [8]) => I8,
            (7, [1]) => {
                scalar.boolean.get_or_insert(entries.len() as u64);
                I1
            }
            (8, [id, 3]) if groups => {
                scalar.group_pointers.push((entries.len() as u64, *id));
                GroupPtr(*id)
            }
            (8, [id, 0]) => match entries.get(*id as usize) {
                Some(I8) => {
                    scalar.byte_ptr.get_or_insert(entries.len() as u64);
                    I8Ptr
                }
                Some(Struct(lanes)) => StructPtr(*lanes),
                _ => Other,
            },
            (11, [n, elem]) => {
                scalar.arrays.push((entries.len() as u64, *n, *elem));
                Array(*n)
            }
            (12, [lanes @ 1..=4, elem]) if entries.get(*elem as usize) == Some(&F32) => {
                FloatVector(*lanes as u32)
            }
            (20, [0, ids @ ..]) => {
                let is = |types: &[Type]| {
                    ids.len() == types.len()
                        && ids
                            .iter()
                            .zip(types)
                            .all(|(&i, t)| entries.get(i as usize) == Some(t))
                };
                if ascii(name, "dx.types.Handle") && is(&[I8Ptr]) {
                    Handle
                } else if ascii(name, "dx.types.ResBind") && is(&[I32, I32, I32, I8]) {
                    Binding
                } else if ascii(name, "dx.types.ResourceProperties") && is(&[I32, I32]) {
                    Properties
                } else if ascii(name, "dx.types.CBufRet.f32") && is(&[F32; 4]) {
                    Row
                } else if ascii(name, "dx.types.CBufRet.i32") && is(&[I32; 4]) {
                    IntRow
                } else if b.wave_requested && ascii(name, "dx.types.fouri32") && is(&[I32; 4]) {
                    FourI32
                } else if ascii(name, "dx.types.Dimensions") && is(&[I32; 4]) {
                    Dimensions
                } else if ascii(name, "dx.types.ResRet.f32") && is(&[F32, F32, F32, F32, I32]) {
                    Sample
                } else if ascii(name, "dx.types.ResRet.i32") && is(&[I32; 5]) {
                    IntSample
                } else {
                    // DXC stores the typed texture element in the first field of its resource struct.
                    Struct(match ids.first().and_then(|&i| entries.get(i as usize)) {
                        Some(F32) => 1,
                        Some(FloatVector(n)) => *n,
                        _ => 0,
                    })
                }
            }
            (21, [0, args @ ..]) => Function(args),
            _ => Other,
        });
    }
    let types = entries;
    if named.is_some() || types.len() as u64 != *count {
        return Err("DXIL type table".into());
    }
    let mut module = records.iter(MODULE);
    if module.next() != Some((1, &[1][..])) {
        return Err("DXIL requires relative LLVM value IDs".into());
    }
    let mut values = Vec::with_capacity(32);
    let mut names = vec![None; records.iter(MODULE).count()];
    for (kind, fields) in records.iter(SYMBOLS) {
        let (1, [id, name @ ..]) = (kind, fields) else {
            return Err("DXIL symbol".into());
        };
        let dst = names.get_mut(*id as usize).ok_or("DXIL symbol ID")?;
        if dst.replace(name).is_some() {
            return Err("duplicate DXIL symbol".into());
        }
    }
    let mut shared = group::Allocation::default();
    let mut pending = Vec::new();
    let mut globals = Vec::new();
    for record in module {
        let (ty, prototype) = match record {
            (2, triple) if ascii(triple, "dxil-ms-dx") => continue,
            (3, _) => continue,
            (7, [ty, 3, init, 3, 0..=3, 0] | [ty, 3, init, 3, 0..=3, 0, 0, 0, 0..=1, 0, 0, 0])
                if *init != 0
                    && globals.len() < 16
                    && matches!(at(&types, *ty)?, Array(1..=1024)) =>
            {
                // LLVM global initializers use one-based value IDs and follow the declarations.
                globals.push((values.len(), *ty, *init - 1));
                values.push(Value::Array);
                continue;
            }
            (8, [ty, 0, proto, ..]) => (*ty, *proto),
            (7, [ty, 14, init, 0, 3, 0]) if groups => {
                let array = shared.declare(b, &scalar, *ty)?;
                if *init != 0 {
                    pending.push((*ty, *init - 1));
                }
                scalar.groups.push(array);
                values.push(
                    if scalar.integer == Some(*ty) || scalar.float == Some(*ty) {
                        array.constant(b, *ty, 0)?
                    } else {
                        Value::Shared(array)
                    },
                );
                continue;
            }
            (7, [_, flags, ..]) if flags & 2 != 0 && flags >> 2 == 3 => {
                return Err("unsupported DXIL thread group shared memory".into());
            }
            _ => return Err("unsupported DXIL module record".into()),
        };
        let name = names[values.len()].ok_or("unnamed DXIL function")?;
        let unsupported = || {
            let name: String = name
                .iter()
                .take(64)
                .map_while(|&v| u8::try_from(v).ok().map(char::from))
                .collect();
            if name.starts_with("dx.op.")
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.')
            {
                format!("unsupported DXIL intrinsic {name}")
            } else {
                "unsupported DXIL function".to_owned()
            }
        };
        let Function(args) = *at(&types, ty)? else {
            return Err("invalid DXIL function type".into());
        };
        let mut signature = [Void; 12];
        if args.is_empty() || args.len() > signature.len() {
            return Err(unsupported());
        }
        for (dst, &id) in signature.iter_mut().zip(args) {
            *dst = *at(&types, id)?;
        }
        let function = match (prototype, &signature[..args.len()]) {
            (0, [Void]) if !values.contains(&Value::Entry) => Value::Entry,
            (1, [I32, I32, I32, I8])
                if groups
                    && b.guarded_heap
                    && b.wave_requested
                    && ascii(name, "dx.op.quadOp.i32") =>
            {
                Value::Quad(ty, false)
            }
            (1, [F32, I32, F32, I8])
                if groups
                    && b.guarded_heap
                    && b.wave_requested
                    && ascii(name, "dx.op.quadOp.f32") =>
            {
                Value::Quad(ty, true)
            }
            (1, [Void, I32, I32]) if !scalar.groups.is_empty() && ascii(name, "dx.op.barrier") => {
                Value::Barrier(ty)
            }
            (1, [Void, I64, I8Ptr])
                if ascii(name, "llvm.lifetime.start") || ascii(name, "llvm.lifetime.end") =>
            {
                Value::Lifetime(ty)
            }
            (1, [F32, I32, F32]) if ascii(name, "dx.op.unary.f32") => Value::FloatOp(ty, 1),
            (1, [F32, I32, F32, F32]) if ascii(name, "dx.op.binary.f32") => Value::FloatOp(ty, 2),
            (1, [F32, I32, I32]) if ascii(name, "dx.op.legacyF16ToF32") => Value::UnpackHalf(ty),
            (1, [F32, I32, F32, F32, F32, F32]) if ascii(name, "dx.op.dot2.f32") => {
                Value::FloatOp(ty, 4)
            }
            (1, [F32, I32, F32, F32, F32, F32, F32, F32]) if ascii(name, "dx.op.dot3.f32") => {
                Value::FloatOp(ty, 6)
            }
            (1, [F32, I32, F32, F32, F32, F32, F32, F32, F32, F32])
                if ascii(name, "dx.op.dot4.f32") =>
            {
                Value::FloatOp(ty, 8)
            }
            (1, [I1, I32, F32]) if ascii(name, "dx.op.isSpecialFloat.f32") => Value::FloatClass(ty),
            (1, [I32, I32, I32, I32]) if ascii(name, "dx.op.binary.i32") => {
                Value::IntegerBinary(ty)
            }
            (1, [Void, I32, I1]) if ascii(name, "dx.op.discard") => Value::Discard(ty),
            (1, [F32, I32, F32, F32, F32]) if ascii(name, "dx.op.tertiary.f32") => {
                Value::Tertiary(ty)
            }
            (1, [F32, I32, I32, I32, I8, I32]) if ascii(name, "dx.op.loadInput.f32") => {
                Value::Load(ty, false)
            }
            (1, [I32, I32, I32, I32, I8, I32]) if ascii(name, "dx.op.loadInput.i32") => {
                Value::Load(ty, true)
            }
            (1, [Void, I32, I32, I32, I8, F32]) if ascii(name, "dx.op.storeOutput.f32") => {
                Value::Store(ty)
            }
            (1, [Handle, I32, I8, I32, I32, I1]) if ascii(name, "dx.op.createHandle") => {
                Value::ResourceOp(ty, 57)
            }
            (1, [Handle, I32, Binding, I32, I1])
                if ascii(name, "dx.op.createHandleFromBinding") =>
            {
                Value::ResourceOp(ty, 217)
            }
            (1, [Handle, I32, I32, I1, I1]) if ascii(name, "dx.op.createHandleFromHeap") => {
                Value::ResourceOp(ty, 218)
            }
            (1, [Handle, I32, Handle, Properties]) if ascii(name, "dx.op.annotateHandle") => {
                Value::ResourceOp(ty, 216)
            }
            (
                1,
                [
                    Sample,
                    I32,
                    Handle,
                    Handle,
                    F32,
                    F32,
                    F32,
                    F32,
                    I32,
                    I32,
                    I32,
                    F32,
                ],
            ) => {
                let op = if ascii(name, "dx.op.sample.f32") {
                    60
                } else if ascii(name, "dx.op.sampleLevel.f32") {
                    62
                } else {
                    return Err(unsupported());
                };
                Value::ResourceOp(ty, op)
            }
            (
                1,
                [
                    Sample,
                    I32,
                    Handle,
                    Handle,
                    F32,
                    F32,
                    F32,
                    F32,
                    I32,
                    I32,
                    I32,
                ],
            ) if groups
                && b.guarded_heap
                && b.wave_requested
                && ascii(name, "dx.op.textureGather.f32") =>
            {
                Value::ResourceOp(ty, 73)
            }
            (1, [Dimensions, I32, Handle, I32]) if ascii(name, "dx.op.getDimensions") => {
                Value::ResourceOp(ty, 72)
            }
            (1, sig)
                if b.wave_requested
                    && name
                        .get(..10)
                        .is_some_and(|prefix| ascii(prefix, "dx.op.wave")) =>
            {
                let op = match sig {
                    [I1, I32] if ascii(name, "dx.op.waveIsFirstLane") => 110,
                    [I32, I32] if ascii(name, "dx.op.waveGetLaneIndex") => 111,
                    [I32, I32] if ascii(name, "dx.op.waveGetLaneCount") => 112,
                    [I1, I32, I1] if ascii(name, "dx.op.waveAnyTrue") => 113,
                    [I1, I32, I1] if ascii(name, "dx.op.waveAllTrue") => 114,
                    [FourI32, I32, I1] if ascii(name, "dx.op.waveActiveBallot") => 116,
                    [I32, I32, I32, I32] if ascii(name, "dx.op.waveReadLaneAt.i32") => 117,
                    [F32, I32, F32, I32] if ascii(name, "dx.op.waveReadLaneAt.f32") => 117,
                    [I32, I32, I32] if ascii(name, "dx.op.waveReadLaneFirst.i32") => 118,
                    [F32, I32, F32] if ascii(name, "dx.op.waveReadLaneFirst.f32") => 118,
                    [I32, I32, I32, I8, I8] if ascii(name, "dx.op.waveActiveOp.i32") => 119,
                    [I32, I32, I32, I8, I8] if ascii(name, "dx.op.wavePrefixOp.i32") => 121,
                    [F32, I32, F32, I8, I8] if ascii(name, "dx.op.waveActiveOp.f32") => 119,
                    [F32, I32, F32, I8, I8] if ascii(name, "dx.op.wavePrefixOp.f32") => 121,
                    [I32, I32, I1] if ascii(name, "dx.op.waveAllOp") => 135,
                    [I32, I32, I1] if ascii(name, "dx.op.wavePrefixOp") => 136,
                    _ => return Err(unsupported()),
                };
                Value::Wave(ty, op, sig[0] == F32)
            }
            (1, [I32, I32, I32]) if ascii(name, "dx.op.threadId.i32") => Value::ResourceOp(ty, 93),
            (1, [I32, I32, I32]) if ascii(name, "dx.op.groupId.i32") => Value::ResourceOp(ty, 94),
            (1, [I32, I32, I32]) if ascii(name, "dx.op.threadIdInGroup.i32") => {
                Value::ResourceOp(ty, 95)
            }
            (1, [I32, I32]) if ascii(name, "dx.op.flattenedThreadIdInGroup.i32") => {
                Value::ResourceOp(ty, 96)
            }
            (1, [IntSample, I32, Handle, I32, I32, I32, I32, I32, I32, I32])
                if b.pixel && b.heap_flags != 0 && ascii(name, "dx.op.textureLoad.i32") =>
            {
                Value::UIntTextureLoad(ty)
            }
            (1, [Sample, I32, Handle, I32, I32, I32, I32, I32, I32, I32])
                if ascii(name, "dx.op.textureLoad.f32") =>
            {
                Value::ResourceOp(ty, 66)
            }
            (1, [Sample, I32, Handle, I32, I32]) if sums && ascii(name, "dx.op.bufferLoad.f32") => {
                Value::ResourceOp(ty, 68)
            }
            (1, [Void, I32, Handle, I32, I32, F32, F32, F32, F32, I8])
                if (sums || mixed_buffers) && ascii(name, "dx.op.bufferStore.f32") =>
            {
                Value::ResourceOp(ty, 69)
            }
            (1, [Void, I32, Handle, I32, I32, I32, F32, F32, F32, F32, I8])
                if ascii(name, "dx.op.textureStore.f32") =>
            {
                Value::ResourceOp(ty, 67)
            }
            (1, [Row, I32, Handle, I32]) if ascii(name, "dx.op.cbufferLoadLegacy.f32") => {
                Value::ResourceOp(ty, 59)
            }
            (1, [IntRow, I32, Handle, I32]) if ascii(name, "dx.op.cbufferLoadLegacy.i32") => {
                Value::IntBufferLoad(ty)
            }
            #[cfg(any(test, feature = "ssbo-dxil"))]
            (1, [I32, I32, Handle, I32, I32, I32, I32, I32])
                if b.ssbo && ascii(name, "dx.op.atomicBinOp.i32") =>
            {
                Value::Ssbo(ty, 78, false)
            }
            #[cfg(any(test, feature = "ssbo-dxil"))]
            (1, [I32, I32, Handle, I8])
                if (b.ssbo || b.partition) && ascii(name, "dx.op.bufferUpdateCounter") =>
            {
                Value::Ssbo(ty, 70, false)
            }
            #[cfg(any(test, feature = "ssbo-dxil"))]
            (1, [Void, I32, Handle, I32, I32, I32, I32, I32, I32, I8, I32])
                if (b.partition || b.ssbo || mixed_buffers)
                    && ascii(name, "dx.op.rawBufferStore.i32") =>
            {
                Value::Ssbo(ty, 140, false)
            }
            #[cfg(any(test, feature = "ssbo-dxil"))]
            (1, [Void, I32, Handle, I32, I32, F32, F32, F32, F32, I8, I32])
                if (sums || b.ssbo || mixed_buffers) && ascii(name, "dx.op.rawBufferStore.f32") =>
            {
                Value::Ssbo(ty, 140, true)
            }
            #[cfg(any(test, feature = "ssbo-dxil"))]
            (1, [IntSample, I32, Handle, I32, I32, I8, I32])
                if b.ssbo && ascii(name, "dx.op.rawBufferLoad.i32") =>
            {
                Value::Ssbo(ty, 139, false)
            }
            #[cfg(any(test, feature = "ssbo-dxil"))]
            (1, [Sample, I32, Handle, I32, I32, I8, I32])
                if b.ssbo && ascii(name, "dx.op.rawBufferLoad.f32") =>
            {
                Value::Ssbo(ty, 139, true)
            }
            (1, [IntSample, I32, Handle, I32, I32, I8, I32])
                if ascii(name, "dx.op.rawBufferLoad.i32") =>
            {
                Value::IntRawLoad(ty)
            }
            (1, [Sample, I32, Handle, I32, I32, I8, I32])
                if ascii(name, "dx.op.rawBufferLoad.f32") =>
            {
                Value::ResourceOp(ty, 139)
            }
            _ => return Err(unsupported()),
        };
        values.push(function);
    }
    let mut ty = None;
    let mut type_id = 0;
    let mut tables = locals::Locals::default();
    for (record, (kind, data)) in records.iter(CONSTANTS).enumerate() {
        if let (1, [id]) = (kind, data) {
            ty = Some(*at(&types, *id)?);
            type_id = *id;
            continue;
        }
        let initializer = record < records.module_constants
            && kind == 3
            && data.is_empty()
            && pending.contains(&(type_id, values.len() as u64));
        if initializer {
            pending.retain(|&(ty, init)| ty != type_id || init != values.len() as u64);
        }
        let constant = match (ty, kind, data) {
            (Some(I1), 2, []) => Value::Bool(false),
            // LLVM sign-rotates signed i1 true (-1) to 3.
            (Some(I1), 4, [3]) => Value::Bool(true),
            (Some(I64), 2, []) => Value::Int64(0),
            (Some(I64), 4, [n]) if n & 1 == 0 => Value::Int64(n >> 1),
            (Some(I8), 2, []) => Value::Byte(0),
            (Some(I8), 4, [3]) => Value::Byte(255),
            (Some(I32), 2, []) => Value::Int(0),
            (Some(I32), 4, [n]) if n & 1 != 0 && (1..=1 << 31).contains(&(n >> 1)) => {
                Value::Int(0u32.wrapping_sub((n >> 1) as u32))
            }
            (Some(t @ (I8 | I32)), 4, [n])
                if n & 1 == 0 && n >> 1 < 1u64 << if t == I8 { 8 } else { 32 } =>
            {
                let value = (n >> 1) as u32;
                if t == I8 {
                    Value::Byte(value)
                } else {
                    Value::Int(value)
                }
            }
            (Some(I32), 3, []) => Value::Undef,
            (Some(F32), 3, []) => Value::FloatUndef,
            (Some(Binding), 2, []) => Value::Binding(resources::Register::T0),
            (Some(StructPtr(lanes)), 3, []) => Value::ResourcePtr(lanes),
            (Some(t @ (Binding | Properties)), 7, _) => {
                resources::aggregate(&values, data, t == Binding)?
            }
            (Some(F32), 2, []) => Value::Literal(0),
            (Some(F32), 6, [bits]) => {
                Value::Literal(u32::try_from(*bits).map_err(|_| "DXIL float overflow")?)
            }
            (Some(Array(_)), 3, []) if initializer => Value::Array,
            (Some(GroupPtr(elem)), 20, [array, base_ty, base, i, zero, j, index])
                if scalar.integer == Some(*i)
                    && i == j
                    && *at(&types, *base_ty)? == GroupPtr(*array)
                    && *at(&values, *zero)? == Value::Int(0) =>
            {
                let (Value::Shared(s), Value::Int(index)) =
                    (*at(&values, *base)?, *at(&values, *index)?)
                else {
                    return Err("DXIL constant group address".into());
                };
                if u64::from(s.ty) != *array {
                    return Err("DXIL shared array type mismatch".into());
                }
                s.constant(b, elem, index)?
            }
            (Some(Array(n)), 22, _) if n == data.len() as u64 => {
                if record < records.module_constants {
                    for &(slot, expected, initializer) in &globals {
                        if initializer == values.len() as u64 && type_id == expected {
                            values[slot] = tables.table(b, &scalar, type_id, data)?;
                        }
                    }
                }
                Value::Array
            }
            _ => {
                let category = match ty {
                    Some(Function(_)) => "Function".to_string(),
                    Some(t) => format!("{t:?}"),
                    None => "unset".to_string(),
                };
                let form = match (kind, data) {
                    (4, [n]) if n & 1 != 0 => " negative",
                    _ => "",
                };
                return Err(format!(
                    "unsupported DXIL constant type={category} record={kind} fields={}{form}",
                    data.len()
                ));
            }
        };
        values.push(constant);
    }
    if !pending.is_empty() {
        return Err("unsupported DXIL shared initializer".into());
    }
    if globals
        .iter()
        .any(|&(slot, ..)| !matches!(values[slot], Value::Table(..)))
    {
        return Err("missing or mismatched DXIL table initializer".into());
    }
    Ok((values, scalar))
}

struct Metadata<'a> {
    nodes: Vec<(u32, &'a [u64])>,
    values: &'a [Value],
}

impl<'a> Metadata<'a> {
    fn noalias(&self, node: u64) -> Result<()> {
        let list = self.node(node.checked_add(1).ok_or("DXIL scope list")?, 3)?;
        if !(1..=16).contains(&list.len()) {
            return Err("invalid DXIL scope count".into());
        }
        for &scope in list {
            let &[this, domain, name] = self.node(scope, 5)? else {
                return Err("invalid DXIL noalias scope".into());
            };
            let &[root, description] = self.node(domain, 5)? else {
                return Err("invalid DXIL noalias domain".into());
            };
            if this != scope
                || root != domain
                || self.node(name, 1)?.is_empty()
                || self.node(description, 1)?.is_empty()
            {
                return Err("invalid DXIL noalias attachment".into());
            }
        }
        Ok(())
    }

    fn node(&self, id: u64, kind: u32) -> Result<&'a [u64]> {
        // Null is 0 in node operands. Named metadata uses actual zero-based indices.
        let &(tag, fields) = at(&self.nodes, id.wrapping_sub(1))?;
        if tag != kind {
            return Err("DXIL metadata type".into());
        }
        Ok(fields)
    }

    fn value(&self, id: u64) -> Result<Value> {
        let &[_, index] = self.node(id, 2)? else {
            return Err("DXIL metadata value".into());
        };
        Ok(*at(self.values, index)?)
    }

    fn int(&self, id: u64) -> Result<u32> {
        let (Value::Int(n) | Value::Byte(n)) = self.value(id)? else {
            return Err("DXIL metadata integer".into());
        };
        Ok(n)
    }

    fn signature(
        &self,
        id: u64,
        params: &[Parameter],
        input: bool,
        b: &mut Builder,
    ) -> Result<Vec<Element>> {
        if id == 0 {
            if !params.is_empty() {
                return Err("missing DXIL signature".into());
            }
            return Ok(Vec::new());
        }
        let elements = self.node(id, 3)?;
        if elements.len() > params.len() {
            return Err("DXIL signature length".into());
        }
        let mut registers = vec![Element::default(); elements.len()];
        let pixel = b.pixel;
        let mut interpolation = [0; REGISTERS];
        let mut seen = 0u32;
        for &element in elements {
            let &[
                index,
                name,
                ty,
                kind,
                indices,
                mode,
                rows,
                cols,
                reg,
                start,
                _,
            ] = self.node(element, 3)?
            else {
                return Err("DXIL signature element".into());
            };
            let slot = self.int(index)? as usize;
            let kind = self.int(kind)?;
            let mode = self.int(mode)?;
            let register = self.int(reg)?;
            let rows = self.int(rows)?;
            let cols = self.int(cols)?;
            let indices = self.node(indices, 3)?;
            let mut start = self.int(start)?;
            if slot >= elements.len()
                || registers[slot].rows != 0
                || indices.len() != rows as usize
                || !(1..=REGISTERS as u32).contains(&rows)
                || !(1..=4).contains(&cols)
            {
                return Err("DXIL signature dimensions".into());
            }
            let base = if register == u32::MAX && rows == 1 && start == 255 {
                start = 0;
                DEPTH_SLOT
            } else if register <= REGISTERS as u32 - rows && start <= 4 - cols {
                register as usize
            } else {
                return Err("DXIL signature register".into());
            };
            let mask = ((1u8 << cols) - 1) << start;
            let integer = match self.int(ty)? {
                9 => false,
                5 if !pixel && input => true,
                _ => return Err("DXIL signature type".into()),
            };
            // DXIL groups rows into one element, while ISG1/OSG1 enumerate each row.
            for (row, &semantic_index) in indices.iter().enumerate() {
                let (i, param) = params
                    .iter()
                    .enumerate()
                    .find(|(_, p)| p.slot() == base + row && p.mask == mask)
                    .ok_or("DXIL signature register")?;
                let (semantic, expected) = match (pixel, input, param.system) {
                    (false, true, 0) => (0, 0),
                    (false, true, 6) if rows == 1 => (1, 0),
                    (false, true, 8) if rows == 1 => (2, 0),
                    (false, false, 1) | (true, true, 1) => (3, 4),
                    (true, false, 0 | 64) => (16, 0),
                    (true, false, 65) => (17, 0),
                    (_, _, 0) => {
                        if !matches!(mode, 1 | 2) {
                            return Err("unsupported DXIL interpolation".into());
                        }
                        // Packed components share a single SPIR-V interface variable.
                        let previous = &mut interpolation[param.slot()];
                        if *previous != 0 && *previous != mode {
                            return Err("mixed DXIL interpolation in one register".into());
                        }
                        *previous = mode;
                        (0, mode)
                    }
                    _ => return Err("DXIL system value".into()),
                };
                if seen & (1 << i) != 0
                    || !semantic_name(self.node(name, 1)?, &param.name)
                    || param.component != if integer { 1 } else { 3 }
                    || kind != semantic
                    || self.int(semantic_index)? != param.index
                    || mode != expected
                {
                    return Err("unsupported or mismatched DXIL signature".into());
                }
                seen |= 1 << i;
            }
            registers[slot] = Element {
                base: base as u8,
                rows: rows as u8,
                cols: cols as u8,
                start: start as u8,
                integer,
                scalar_index: matches!(kind, 1 | 2),
            };
        }
        if seen.count_ones() as usize != params.len() {
            return Err("DXIL signature length".into());
        }
        for (id, mode) in b.varying_ids.into_iter().zip(interpolation) {
            if mode == 1 {
                emit(&mut b.annotations, 71, &[id, 14]); // Flat
            }
        }
        Ok(registers)
    }
}

#[test]
fn null_signature_requires_an_empty_container_interface() {
    let metadata = Metadata {
        values: &[],
        nodes: vec![],
    };
    let params = [Parameter {
        name: "COLOR".into(),
        index: 0,
        system: 0,
        register: 0,
        component: 3,
        mask: 15,
        used: 15,
    }];
    let mut b = Builder {
        pixel: true,
        ..Default::default()
    };
    for input in [true, false] {
        assert!(
            metadata
                .signature(0, &[], input, &mut b)
                .unwrap()
                .is_empty()
        );
        assert!(metadata.signature(0, &params, input, &mut b).is_err());
        assert!(metadata.signature(1, &[], input, &mut b).is_err());
    }
}

#[test]
fn vertex_id_is_an_unsigned_scalar_with_matching_signature_metadata() {
    use super::{Interface, signature};

    let mut bytes: Vec<u8> = [1u32, 8, 0, 40, 0, 6, 1, 3, 0x101, 0]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    bytes.extend_from_slice(b"SV_VertexID\0");
    let parse = |b: &[u8]| signature(b, true, Interface::VertexInput12);
    let params = parse(&bytes).unwrap();
    assert!(signature(&bytes, true, Interface::PixelInput).is_err());
    for (offset, value) in [(16, 1), (20, 0), (24, 3), (32, 3), (43, b'X')] {
        let mut invalid = bytes.clone();
        invalid[offset] = value;
        assert!(parse(&invalid).is_err());
    }

    let name: Vec<u64> = "SV_VERTEXID".bytes().map(u64::from).collect();
    let check = |kind, ty, mode| {
        let values = [0, 1, 3, kind, ty, mode].map(Value::Int);
        let metadata = Metadata {
            values: &values,
            nodes: vec![
                (2, &[0, 0]),
                (2, &[0, 1]),
                (2, &[0, 2]),
                (2, &[0, 3]),
                (2, &[0, 4]),
                (2, &[0, 5]),
                (1, &name),
                (3, &[1]),
                (3, &[1, 7, 5, 4, 8, 6, 2, 2, 3, 1, 0]),
                (3, &[9]),
            ],
        };
        metadata.signature(10, &params, true, &mut Builder::default())
    };
    let element = check(1, 5, 0).unwrap()[0];
    assert!(element.scalar_index && element.integer);
    assert_eq!(element.access(0, 0).unwrap(), (3, 0));
    assert!(element.access(0, 1).is_err());
    assert!(element.access(1, 0).is_err());
    assert!(check(0, 5, 0).is_err());
    assert!(check(1, 9, 0).is_err());
    assert!(check(1, 5, 1).is_err());
}

#[test]
fn packed_varyings_share_one_interpolation_mode() {
    let params = [0, 1].map(|index| Parameter {
        name: "COLOR".into(),
        index,
        system: 0,
        register: 3,
        component: 3,
        mask: 3 << (index * 2),
        used: 15,
    });
    let name: Vec<u64> = "COLOR".bytes().map(u64::from).collect();
    let check = |pixel, xy, zw| {
        let values = [0, 1, 2, 3, 9, xy, zw].map(Value::Int);
        let metadata = Metadata {
            values: &values,
            nodes: vec![
                (2, &[0, 0]),
                (2, &[0, 1]),
                (2, &[0, 2]),
                (2, &[0, 3]),
                (2, &[0, 4]),
                (2, &[0, 5]),
                (2, &[0, 6]),
                (1, &name),
                (3, &[1]),
                (3, &[2]),
                (3, &[1, 8, 5, 1, 9, 6, 2, 3, 4, 1, 0]),
                (3, &[2, 8, 5, 1, 10, 7, 2, 3, 4, 3, 0]),
                (3, &[12, 11]),
            ],
        };
        let mut b = Builder {
            pixel,
            ..Default::default()
        };
        b.varying_ids[3] = 73;
        metadata
            .signature(13, &params, pixel, &mut b)
            .map(|_| b.annotations)
    };
    for pixel in [false, true] {
        assert_eq!(check(pixel, 1, 1).unwrap(), [0x30047, 73, 14]);
        assert!(check(pixel, 2, 2).unwrap().is_empty());
        for (xy, zw) in [(1, 2), (2, 1), (0, 0), (7, 7)] {
            assert!(check(pixel, xy, zw).is_err());
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Element {
    base: u8,
    rows: u8,
    cols: u8,
    start: u8,
    integer: bool,
    scalar_index: bool,
}

impl Element {
    fn access(&self, row: u32, col: u32) -> Result<(usize, u32)> {
        if row >= self.rows as u32 || col >= self.cols as u32 {
            return Err("DXIL signature access".into());
        }
        Ok((self.base as usize + row as usize, self.start as u32 + col))
    }
}

struct InputTable {
    slot: u64,
    array: u32,
    pointer: u32,
    count: u32,
}

#[derive(Default)]
struct IndexedInputs {
    tables: Vec<InputTable>,
    init: Vec<u32>,
    last: Option<(u64, u32, u32)>,
}

impl IndexedInputs {
    fn load(&mut self, b: &mut Builder, slot: u64, element: &Element, index: u32) -> u32 {
        if let Some((old_slot, old_index, vector)) = self.last
            && old_slot == slot
            && old_index == index
        {
            return vector;
        }
        let table = if let Some(t) = self.tables.iter().find(|t| t.slot == slot) {
            t
        } else {
            let rows = u32::from(element.rows);
            let base = usize::from(element.base);
            b.math.uint = true;
            b.math.condition = true;
            let count = b.uint(rows);
            let length = b.uint(rows + 1);
            let ty = b.id();
            let ptr = b.id();
            let pointer = b.id();
            let array = b.id();
            let init = b.id();
            emit(&mut b.constants, 28, &[ty, VECTOR, length]);
            emit(&mut b.constants, 32, &[ptr, 6, ty]);
            emit(&mut b.constants, 32, &[pointer, 6, VECTOR]);
            emit(&mut b.variables, 59, &[ptr, array, 6]);
            // Materialize each dynamically indexed varying once, outside any loop.
            self.init.extend([((rows + 4) << 16) | 80, ty, init]);
            self.init
                .extend_from_slice(&b.inputs[base..base + rows as usize]);
            self.init.push(b.literal([0; 4]));
            emit(&mut self.init, 62, &[array, init]);
            self.tables.push(InputTable {
                slot,
                array,
                pointer,
                count,
            });
            self.tables.last().unwrap()
        };
        // Negative and out-of-range rows select the extra zero vector.
        let valid = b.op(176, BOOL, &[index, table.count]);
        let safe = b.op(169, super::UINT, &[valid, index, table.count]);
        let address = b.op(65, table.pointer, &[table.array, safe]);
        let vector = b.op(61, VECTOR, &[address]);
        self.last = Some((slot, index, vector));
        vector
    }
}

struct Interfaces {
    inputs: Vec<Element>,
    outputs: Vec<Element>,
    resources: Vec<resources::Resource>,
}

fn interfaces(
    records: &Records,
    values: &[Value],
    b: &mut Builder,
    minor: u32,
    inputs: &[Parameter],
    outputs: &[Parameter],
) -> Result<Interfaces> {
    let mut metadata = Metadata {
        nodes: Vec::with_capacity(48),
        values,
    };
    let mut named = [None; 4];
    let mut precise = None;
    let mut hints = None;
    let mut alias = None;
    let mut noalias = None;
    let mut iter = records.iter(METADATA);
    while let Some((kind, fields)) = iter.next() {
        match kind {
            1..=3 | 5 => metadata.nodes.push((kind, fields)),
            4 => {
                let Some((10, ids)) = iter.next() else {
                    return Err("DXIL named metadata".into());
                };
                if let Some(i) = [
                    "dx.version",
                    "dx.shaderModel",
                    "dx.entryPoints",
                    "dx.resources",
                ]
                .iter()
                .position(|name| ascii(fields, name))
                {
                    let &[id] = ids else {
                        return Err("DXIL metadata count".into());
                    };
                    let node = metadata.node(id.checked_add(1).ok_or("DXIL named node")?, 3)?;
                    if named[i].replace(node).is_some() {
                        return Err("duplicate DXIL metadata".into());
                    }
                }
            }
            6 => {
                if let [id, name @ ..] = fields
                    && ascii(name, "noalias")
                    && noalias.replace(*id).is_some()
                {
                    return Err("duplicate DXIL noalias kind".into());
                }
                if let [id, name @ ..] = fields
                    && ascii(name, "tbaa")
                    && alias.replace(*id).is_some()
                {
                    return Err("duplicate DXIL alias kind".into());
                }
                if let [id, name @ ..] = fields
                    && ascii(name, "dx.controlflow.hints")
                    && hints.replace(*id).is_some()
                {
                    return Err("duplicate DXIL control flow kind".into());
                }
                if let [id, name @ ..] = fields
                    && ascii(name, "dx.precise")
                    && precise.replace(*id).is_some()
                {
                    return Err("duplicate DXIL precision kind".into());
                }
            }
            _ => return Err("unsupported DXIL metadata".into()),
        }
    }
    let mut instructions = None;
    let mut opcodes = None;
    for (kind, fields) in records.iter(ATTACHMENT) {
        let (instruction, tag, node) = match (kind, fields) {
            (11, &[instruction, tag, node]) => (instruction, tag, node),
            (11, &[instruction, tag, node, extra, scope])
                if Some(tag) == alias && Some(extra) == noalias && tag != extra =>
            {
                metadata.noalias(scope)?;
                (instruction, tag, node)
            }
            _ => return Err("unsupported DXIL metadata attachment".into()),
        };
        let count =
            *instructions.get_or_insert_with(|| records.iter(FUNCTION).count().saturating_sub(1));
        if Some(tag) == alias && instruction < count as u64 {
            let ops = opcodes.get_or_insert_with(|| {
                records
                    .iter(FUNCTION)
                    .skip(1)
                    .map(|e| e.0)
                    .collect::<Vec<_>>()
            });
            let id = node.checked_add(1).ok_or("DXIL alias ID")?;
            let &[base, access, offset] = metadata.node(id, 3)? else {
                return Err("DXIL alias fields".into());
            };
            if !matches!(ops[instruction as usize], 20 | 44)
                || !matches!(metadata.value(offset)?, Value::Int64(_))
            {
                return Err("DXIL alias attachment".into());
            }
            metadata.node(base, 3)?;
            metadata.node(access, 3)?;
            continue;
        }
        if Some(tag) == hints && instruction < count as u64 {
            let id = node.checked_add(1).ok_or("DXIL branch hint ID")?;
            let &[this, name, flag] = metadata.node(id, 5)? else {
                return Err("DXIL branch hint fields".into());
            };
            if this != id
                || !ascii(metadata.node(name, 1)?, "dx.controlflow.hints")
                || !matches!(metadata.int(flag)?, 1 | 2)
            {
                return Err("unsupported DXIL branch hint".into());
            }
            continue;
        }
        if Some(tag) != precise || instruction >= count as u64 {
            return Err("unsupported DXIL instruction metadata".into());
        }
        let &[flag] = metadata.node(node.checked_add(1).ok_or("DXIL attachment ID")?, 3)? else {
            return Err("DXIL precision node".into());
        };
        if metadata.int(flag)? != 1 {
            return Err("DXIL precision flag".into());
        }
    }
    let [
        Some(&[major, version]),
        Some(&[stage, model, rev]),
        Some(&[function, _, signatures, resources, properties]),
        declared,
    ] = named
    else {
        return Err("DXIL entry point or resources".into());
    };
    // TypedUAVLoadAdditionalFormats is SFI0 bit 11 but DXIL entry flag 13.
    let expected_flags = (b.heap_flags | if b.wave_requested { WAVE_OPS } else { 0 }) << 5
        | if b.partition { 1 << 20 } else { 0 }
        | if b.typed_read { 1 << 13 } else { 0 };
    if properties != 0 {
        let tags = metadata.node(properties, 3)?;
        let tags = if let Some(group) = &mut b.compute_group {
            let &[ref flags @ .., key, id] = tags else {
                return Err("invalid DXIL compute properties".into());
            };
            let &[x, y, z] = metadata.node(id, 3)? else {
                return Err("missing DXIL thread group".into());
            };
            let (x, y, z) = (metadata.int(x)?, metadata.int(y)?, metadata.int(z)?);
            if metadata.int(key)? != 4
                || !(1..=1024).contains(&x)
                || !(1..=1024).contains(&y)
                || !(1..=64).contains(&z)
                || x * y * z > 1024
            {
                return Err("invalid DXIL thread group".into());
            }
            *group = [x, y, z];
            flags
        } else {
            tags
        };
        if let &[tag, value] = tags {
            let Value::Int64(flags) = metadata.value(value)? else {
                return Err("DXIL shader flag type".into());
            };
            // DXIL entry flags 19/30/31 mirror SFI0 bits 14/25/26. Raw buffers and AllResourcesBound
            // (0x110) do not relax descriptor checks.
            if metadata.int(tag)? != 0 || flags & !0x110 != expected_flags {
                return Err(format!("unsupported DXIL shader flags {flags:#x}"));
            }
        } else if !tags.is_empty() || b.compute_group.is_none() || expected_flags != 0 {
            return Err("unsupported DXIL entry properties".into());
        }
    } else if expected_flags != 0 {
        return Err("missing DXIL heap feature metadata".into());
    }
    if metadata.int(major)? != 1
        || metadata.int(version)? != minor
        || metadata.int(model)? != 6
        || metadata.int(rev)? != minor
        || !ascii(
            metadata.node(stage, 1)?,
            if b.compute_group.is_some() {
                "cs"
            } else if b.pixel {
                "ps"
            } else {
                "vs"
            },
        )
        || metadata.value(function)? != Value::Entry
    {
        return Err("DXIL stage or version metadata".into());
    }
    let (input, output) = if signatures == 0 {
        // DXC omits the entire signature tuple when all its fields are absent.
        (0, 0)
    } else if b.compute_group.is_some() {
        return Err("unexpected DXIL compute signature".into());
    } else {
        let &[input, output, 0] = metadata.node(signatures, 3)? else {
            return Err("DXIL entry signatures".into());
        };
        (input, output)
    };
    if declared
        != (if resources == 0 {
            None
        } else {
            Some(metadata.node(resources, 3)?)
        })
    {
        return Err("DXIL resource metadata mismatch".into());
    }
    Ok(Interfaces {
        inputs: metadata.signature(input, inputs, true, b)?,
        outputs: metadata.signature(output, outputs, false, b)?,
        resources: metadata.resources(b, resources)?,
    })
}

struct Function<'a> {
    b: &'a mut Builder,
    values: Vec<Value>,
    booleans: [u32; 2],
    clamp: [u32; 2],
    line_center: u32,
    last_raw_base: Option<(u32, u32, u32)>,
    types: ScalarTypes,
    signed: u32,
    flow: Option<flow::Flow>,
    discarded: bool,
    resources: Vec<resources::Resource>,
}

impl Function<'_> {
    fn vertex_heap(&self) -> bool {
        self.b.heap_flags != 0 && !self.b.pixel && self.b.compute_group.is_none()
    }

    fn index(&self, relative: u64) -> Result<usize> {
        let index = self.values.len().wrapping_sub(relative as usize);
        if index >= self.values.len() {
            return Err("DXIL forward reference".into());
        }
        if self.flow.as_ref().is_some_and(|flow| !flow.visible(index)) {
            return Err("DXIL value does not dominate use".into());
        }
        Ok(index)
    }

    fn int(&self, relative: u64) -> Result<u32> {
        let (Value::Int(value) | Value::Byte(value)) = self.values[self.index(relative)?] else {
            return Err("DXIL integer operand".into());
        };
        Ok(value)
    }

    fn condition(&mut self, relative: u64) -> Result<u32> {
        match self.values[self.index(relative)?] {
            Value::Condition(id) => Ok(id),
            Value::Bool(value) => {
                let id = &mut self.booleans[value as usize];
                if *id == 0 {
                    self.b.math.condition = true;
                    *id = self.b.id();
                    emit(
                        &mut self.b.constants,
                        if value { 41 } else { 42 },
                        &[BOOL, *id],
                    );
                }
                Ok(*id)
            }
            _ => Err("DXIL i1 operand".into()),
        }
    }

    fn scalar(&mut self, index: usize) -> Result<u32> {
        let result = match self.values[index] {
            Value::Literal(bits) => {
                let id = self.b.id();
                emit(&mut self.b.constants, 43, &[FLOAT, id, bits]);
                id
            }
            Value::Input(vector, lane) => self.b.op(81, FLOAT, &[vector, lane]),
            Value::Float(id) => return Ok(id),
            _ => return Err("DXIL float operand".into()),
        };
        self.values[index] = Value::Float(result);
        Ok(result)
    }

    fn run(
        &mut self,
        records: &Records,
        input_regs: &[Element],
        output_regs: &[Element],
    ) -> Result<()> {
        const EXPLICIT_TYPE: u64 = 1 << 15;
        let mut output = [[None; 4]; OUTPUT_COUNT];
        let mut slots = [[0; 4]; OUTPUT_COUNT];
        let mut slot_ptr = 0;
        let mut indexed = IndexedInputs::default();
        let mut locals = locals::Locals::default();
        let mut entry = true;
        let entry_end = self.b.body.len();
        let mut iter = records.iter(FUNCTION);
        let Some((1, &[count])) = iter.next() else {
            return Err("DXIL block declaration".into());
        };
        if count != 1 {
            self.flow = Some(flow::Flow::new(count, records, self.b)?);
        }
        if !self.types.groups.is_empty() {
            self.initialize_shared()?;
        }
        loop {
            let next = self.values.len();
            let record = iter.next().ok_or("DXIL missing return")?;
            if self.types.exchange.open()
                && !matches!(record,(34,[_,EXPLICIT_TYPE,_,function,_,_,_])
                if matches!(self.values[self.index(*function)?],Value::Quad(_,true)))
            {
                self.resume_predicate()?;
            }
            if record.0 != 16
                && let Some(flow) = &mut self.flow
            {
                flow.finish_phis(self.b, &self.values, record);
            }
            match record {
                (19, [ty, count_ty, size, 64..=68]) if entry => {
                    let value = self.allocate(&mut locals, *ty, *count_ty, *size)?;
                    self.values.push(value);
                }
                (43, [0..=1, ty, base, zero, index])
                    if let Value::Shared(s) = self.values[self.index(*base)?] =>
                {
                    let a = self.shared_index(s, *ty, *zero, *index)?;
                    self.values.push(a);
                }
                (20, [ptr, ty, 3, 0])
                    if let Value::GroupAddress(a) = self.values[self.index(*ptr)?] =>
                {
                    let v = self.shared_load(a, *ty)?;
                    self.values.push(v);
                }
                (44, [ptr, data, 3, 0])
                    if let Value::GroupAddress(a) = self.values[self.index(*ptr)?] =>
                {
                    self.shared_store(a, *data)?
                }
                (3, [source, target, 11])
                    if let Value::GroupAddress(a) = self.values[self.index(*source)?] =>
                {
                    self.values.push(self.shared_cast(a, *target)?);
                }
                (34, [_, EXPLICIT_TYPE, ty, function, opcode, x, direction])
                    if let Value::Quad(id, float) = self.values[self.index(*function)?] =>
                {
                    if *ty != id || self.int(*opcode)? != 123 {
                        return Err("invalid DXIL quad signature".into());
                    }
                    let result = self.quad(float, *x, *direction)?;
                    self.values.push(result);
                }
                (34, [_, EXPLICIT_TYPE, ty, function, opcode, mask])
                    if let Value::Barrier(id) = self.values[self.index(*function)?] =>
                {
                    if *ty != id {
                        return Err("DXIL group barrier type".into());
                    }
                    self.group_barrier(*opcode, *mask)?;
                }
                (43, [0..=1, ty, base, zero, index]) => {
                    let address = self.address(*ty, *base, *zero, *index)?;
                    self.values.push(address);
                }
                (20, [ptr, ty, 0..=4, 0]) => {
                    let value = self.read_local(*ptr, *ty)?;
                    self.values.push(value);
                }
                (44, [ptr, data, 0..=4, 0]) => self.write_local(*ptr, *data)?,
                (11, args) => {
                    entry = false;
                    indexed.last = None;
                    self.last_raw_base = None;
                    self.b.last_element = None;
                    self.branch(args)?;
                }
                (16, [target, args @ ..]) => {
                    let result = self.phi(*target, args)?;
                    self.values.push(result);
                }
                (10, []) if iter.next().is_none() => break,
                (3, [source, target, 11]) if self.types.byte_ptr == Some(*target) => {
                    let Value::Local(ty, ..) = self.values[self.index(*source)?] else {
                        return Err("DXIL lifetime pointer".into());
                    };
                    let &(_, len, _) = self
                        .types
                        .arrays
                        .iter()
                        .find(|e| e.0 == ty)
                        .ok_or("DXIL array type")?;
                    self.values.push(Value::BytePtr(len * 4));
                }
                (34, [_, EXPLICIT_TYPE, ty, function, size, ptr])
                    if let Value::Lifetime(id) = self.values[self.index(*function)?] =>
                {
                    let Value::BytePtr(bytes) = self.values[self.index(*ptr)?] else {
                        return Err("DXIL lifetime target".into());
                    };
                    if id != *ty || self.values[self.index(*size)?] != Value::Int64(bytes) {
                        return Err("DXIL lifetime size".into());
                    }
                }
                (3, [source, target, op]) => {
                    let result = self.cast(*source, *target, *op)?;
                    self.values.push(result);
                }
                (28, [a, b, pred @ 32..=41]) => {
                    let result = self.compare_integer(*a, *b, *pred)?;
                    self.values.push(result);
                }
                (28, [a, b, pred] | [a, b, pred, 0..=31]) => {
                    let op = match pred {
                        1 => 180,
                        2 => 186,
                        3 => 190,
                        4 => 184,
                        5 => 188,
                        6 => 182,
                        9 => 181,
                        10 => 187,
                        11 => 191,
                        12 => 185,
                        13 => 189,
                        14 => 183,
                        _ => return Err(format!("unsupported DXIL comparison {pred}")),
                    };
                    let check = self.b.quad_emitted
                        && op == 186
                        && matches!(self.values[self.index(*b)?], Value::Literal(0));
                    let lhs = self.scalar(self.index(*a)?)?;
                    let rhs = self.scalar(self.index(*b)?)?;
                    self.b.math.condition = true;
                    let id = self.b.op(op, BOOL, &[lhs, rhs]);
                    if check {
                        self.types.exchange.positive(lhs, id);
                    }
                    self.values.push(Value::Condition(id));
                }
                // LLVM VSELECT stores the two operands before the condition.
                (29, [yes, no, predicate]) => {
                    let test = self.condition(*predicate)?;
                    let selected = match self.values[self.index(*yes)?] {
                        value if value.is_integer() => {
                            let a = self.integer(*yes, false)?;
                            let b = self.integer(*no, false)?;
                            Value::Integer(self.b.op(169, super::UINT, &[test, a, b]), false)
                        }
                        Value::Condition(_) | Value::Bool(_) => {
                            let a = self.condition(*yes)?;
                            let b = self.condition(*no)?;
                            Value::Condition(self.b.op(169, BOOL, &[test, a, b]))
                        }
                        _ => {
                            let a = self.scalar(self.index(*yes)?)?;
                            let b = self.scalar(self.index(*no)?)?;
                            Value::Float(self.b.op(169, FLOAT, &[test, a, b]))
                        }
                    };
                    self.values.push(selected);
                }
                (2, [a, b, 0])
                    if self.b.heap_flags != 0
                        && let Some(address) = self.heap_add(*a, *b)? =>
                {
                    self.values.push(address);
                }
                (2, [a, b, op] | [a, b, op, 0..=3])
                    if self.values[self.index(*a)?].is_integer()
                        || (self.b.scatter.is_some() || self.vertex_heap())
                            && matches!(self.values[self.index(*a)?], Value::HeapIndex(_)) =>
                {
                    let result = self.binary_integer(*a, *b, *op)?;
                    self.values.push(result);
                }
                (2, [a, b, op @ 10..=12]) => {
                    let lhs = self.condition(*a)?;
                    let rhs = self.condition(*b)?;
                    let opcode = match op {
                        10 => 167, // and
                        11 => 166, // or
                        _ => 165,  // xor (logical not equal)
                    };
                    self.values
                        .push(Value::Condition(self.b.op(opcode, BOOL, &[lhs, rhs])));
                }
                (34, [_, EXPLICIT_TYPE, ty, function, opcode, args @ ..])
                    if let Value::FloatOp(id, count) = self.values[self.index(*function)?] =>
                {
                    if id != *ty || args.len() != usize::from(count) {
                        return Err("DXIL float intrinsic signature".into());
                    }
                    let result = self.float_op(self.int(*opcode)?, args)?;
                    self.values.push(Value::Float(result));
                }
                (34, [_, EXPLICIT_TYPE, ty, function, opcode, value])
                    if let Value::UnpackHalf(id) = self.values[self.index(*function)?] =>
                {
                    if id != *ty || self.int(*opcode)? != 131 {
                        return Err("DXIL half conversion signature".into());
                    }
                    let v = self.integer(*value, false)?;
                    self.b.math.glsl = true;
                    self.b.math.dp2 = true;
                    let pair = self.b.op(12, super::UV, &[super::GLSL, 62, v]);
                    self.values.push(Value::Input(pair, 0));
                }
                (34, [_, EXPLICIT_TYPE, ty, function, opcode, value])
                    if let Value::FloatClass(id) = self.values[self.index(*function)?] =>
                {
                    if id != *ty {
                        return Err("DXIL float class signature".into());
                    }
                    let input = self.scalar(self.index(*value)?)?;
                    self.b.math.condition = true;
                    let result = match self.int(*opcode)? {
                        8 => self.b.op(156, BOOL, &[input]),
                        9 => self.b.op(157, BOOL, &[input]),
                        10 => {
                            self.b.math.uint = true;
                            let bits = self.b.op(124, super::UINT, &[input]);
                            let mask = self.b.uint(0x7f800000);
                            let exponent = self.b.op(199, super::UINT, &[bits, mask]);
                            self.b.op(171, BOOL, &[exponent, mask])
                        }
                        op => return Err(format!("unsupported DXIL float class {op}")),
                    };
                    self.values.push(Value::Condition(result));
                }
                (34, [_, EXPLICIT_TYPE, ty, function, opcode, a, b])
                    if let Value::IntegerBinary(id) = self.values[self.index(*function)?] =>
                {
                    if id != *ty {
                        return Err("DXIL binary intrinsic signature".into());
                    }
                    let result = self.minmax(*a, *b, self.int(*opcode)?)?;
                    self.values.push(result);
                }
                (34, [_, EXPLICIT_TYPE, ty, function, opcode, condition])
                    if let Value::Discard(id) = self.values[self.index(*function)?] =>
                {
                    if !self.b.pixel || *ty != id || self.int(*opcode)? != 82 {
                        return Err("DXIL discard stage, type or opcode".into());
                    }
                    let test = self.condition(*condition)?;
                    self.discarded = true;
                    let kill = self.b.id();
                    let next = self.b.id();
                    emit(&mut self.b.body, 247, &[next, 0]);
                    emit(&mut self.b.body, 250, &[test, kill, next]);
                    emit(&mut self.b.body, 248, &[kill]);
                    emit(&mut self.b.body, 252, &[]);
                    emit(&mut self.b.body, 248, &[next]);
                    if let Some(flow) = &mut self.flow {
                        flow.set_tail(next);
                    }
                }
                (34, [_, EXPLICIT_TYPE, ty, function, opcode, a, b, c])
                    if let Value::Tertiary(id) = self.values[self.index(*function)?] =>
                {
                    let op = self.int(*opcode)?;
                    if *ty != id || op != 46 {
                        return Err(format!("unsupported DXIL float tertiary opcode {op}"));
                    }
                    let lhs = self.scalar(self.index(*a)?)?;
                    let rhs = self.scalar(self.index(*b)?)?;
                    let add = self.scalar(self.index(*c)?)?;
                    let product = self.b.op(133, FLOAT, &[lhs, rhs]);
                    let result = self.b.op(129, FLOAT, &[product, add]);
                    self.values.push(Value::Float(result));
                }
                // Resolve the pixel shader's descriptors and samples before divergence.
                (34, [_, EXPLICIT_TYPE, _, function, ..])
                    if self.b.pixel
                        && self.b.heap_flags != 0
                        && (!entry || self.discarded)
                        && matches!(
                            self.values[self.index(*function)?],
                            Value::IntRawLoad(_)
                                | Value::IntBufferLoad(_)
                                | Value::ResourceOp(..)
                                | Value::UIntTextureLoad(_)
                        ) =>
                {
                    return Err("conditional DXIL pixel heap resource".into());
                }
                (34, [_, EXPLICIT_TYPE, ty, function, opcode, args @ ..])
                    if let Value::UIntTextureLoad(id) = self.values[self.index(*function)?] =>
                {
                    if *ty != id || self.int(*opcode)? != 66 {
                        return Err("DXIL integer texture load type or opcode".into());
                    }
                    let texel = self.load_uint4(args)?;
                    self.values.push(Value::UIntTexel(texel));
                }
                (34, [_, EXPLICIT_TYPE, ty, function, opcode, handle, row])
                    if let Value::IntBufferLoad(id) = self.values[self.index(*function)?] =>
                {
                    if *ty != id || self.int(*opcode)? != 59 {
                        return Err("DXIL integer cbuffer intrinsic type or opcode".into());
                    }
                    let result = if self.b.heap_flags != 0 {
                        self.heap_constant(*handle, *row)?
                    } else {
                        let Value::Row(vector, lanes) = self.resource_op(59, &[*handle, *row])?
                        else {
                            return Err("DXIL integer cbuffer result".into());
                        };
                        Value::IntRow(vector, lanes)
                    };
                    self.values.push(result);
                }
                (34, [_, EXPLICIT_TYPE, ty, function, opcode, args @ ..])
                    if let Value::IntRawLoad(id) = self.values[self.index(*function)?] =>
                {
                    if *ty != id || self.int(*opcode)? != 139 {
                        return Err("unsupported DXIL integer raw buffer load".into());
                    }
                    #[cfg(any(test, feature = "ssbo-dxil"))]
                    if let Some(row) = self.scatter_load(args, false)? {
                        self.values.push(row);
                        continue;
                    }
                    let result = if self.b.heap_flags != 0 && !self.structured_vertex_load(args)? {
                        self.heap_raw(args)?
                    } else {
                        let Value::Row(vector, lanes) = self.resource_op(139, args)? else {
                            return Err("DXIL integer raw buffer result".into());
                        };
                        Value::IntRow(vector, lanes)
                    };
                    self.values.push(result);
                }
                (34, [_, EXPLICIT_TYPE, ty, function, opcode, args @ ..])
                    if let Value::Wave(id, op, float) = self.values[self.index(*function)?] =>
                {
                    #[cfg(any(test, all(feature = "ssbo-dxil", feature = "wave-dxil")))]
                    let converged = entry || self.b.ssbo && self.b.wave_requested;
                    #[cfg(not(any(test, all(feature = "ssbo-dxil", feature = "wave-dxil"))))]
                    let converged = entry;
                    if *ty != id || self.int(*opcode)? != op || !converged {
                        return Err("invalid or divergent DXIL wave instruction".into());
                    }
                    let result = self.wave(op, float, args)?;
                    self.values.push(result);
                }
                #[cfg(any(test, feature = "ssbo-dxil"))]
                (34, [_, EXPLICIT_TYPE, ty, function, opcode, args @ ..])
                    if let Value::Ssbo(id, op, float) = self.values[self.index(*function)?] =>
                {
                    if *ty != id || self.int(*opcode)? != op {
                        return Err("DXIL SSBO type or opcode".into());
                    }
                    if let Some(result) = self.ssbo_op(op, float, args)? {
                        self.values.push(result);
                    }
                }
                (34, [_, EXPLICIT_TYPE, ty, function, opcode, args @ ..])
                    if let Value::ResourceOp(id, op) = self.values[self.index(*function)?] =>
                {
                    if *ty != id || self.int(*opcode)? != op {
                        return Err("DXIL resource intrinsic type or opcode".into());
                    }
                    #[cfg(any(test, feature = "ssbo-dxil"))]
                    if op == 69 {
                        self.linear_store(args)?;
                        continue;
                    }
                    #[cfg(any(test, feature = "ssbo-dxil"))]
                    if op == 139
                        && let Some(row) = self.scatter_load(args, true)?
                    {
                        self.values.push(row);
                        continue;
                    }
                    if op == 67 {
                        self.compute_store(args)?;
                    } else {
                        let result = self.resource_op(op, args)?;
                        self.values.push(result);
                    }
                }
                (26, [source, lane @ 0..=3]) => {
                    let (vector, lanes, integer) = match self.values[self.index(*source)?] {
                        Value::Row(vector, lanes) => (vector, lanes, false),
                        Value::IntRow(vector, lanes) => (vector, lanes, true),
                        Value::Ballot(bits) | Value::UIntTexel(bits) => {
                            let id = self.b.op(81, super::UINT, &[bits, *lane as u32]);
                            self.values.push(Value::Integer(id, false));
                            continue;
                        }
                        Value::Dimensions(size) if *lane < 2 => {
                            let id = self.b.op(81, super::UINT, &[size, *lane as u32]);
                            self.values.push(Value::Integer(id, false));
                            if let Some(flow) = &mut self.flow {
                                flow.observe_origin(&self.values, record);
                            }
                            continue;
                        }
                        Value::HeapConstantRow(constant, word, count)
                            if *lane < u64::from(count) =>
                        {
                            self.values
                                .push(Value::HeapAddress(constant, word + *lane as u32, 0));
                            continue;
                        }
                        Value::HeapWords(words, count) if *lane < u64::from(count) => {
                            self.values
                                .push(Value::Integer(words[*lane as usize], false));
                            continue;
                        }
                        Value::HeapRawRow(index) if *lane == 0 => {
                            self.values.push(Value::HeapIndex(index));
                            continue;
                        }
                        _ => return Err("DXIL extractvalue source".into()),
                    };
                    if *lane >= u64::from(lanes) {
                        return Err("DXIL extractvalue beyond last field".into());
                    }
                    self.values.push(if integer {
                        let bits = self.b.op(81, FLOAT, &[vector, *lane as u32]);
                        Value::Integer(self.b.op(124, super::UINT, &[bits]), false)
                    } else {
                        Value::Input(vector, *lane as u32)
                    });
                }
                (
                    34,
                    [
                        _,
                        EXPLICIT_TYPE,
                        ty,
                        function,
                        opcode,
                        element,
                        row,
                        col,
                        arg,
                    ],
                ) => {
                    let slot = self.int(*element)? as u64;
                    let col = self.int(*col)?;
                    let value = self.index(*arg)?;
                    match (self.values[self.index(*function)?], self.int(*opcode)?) {
                        (Value::Load(id, integer), 4)
                            if id == *ty && self.values[value] == Value::Undef =>
                        {
                            let element = at(input_regs, slot)?;
                            if element.integer != integer {
                                return Err("DXIL input type".into());
                            }
                            let (vector, lane) = match self.values[self.index(*row)?] {
                                Value::Int(r) => {
                                    let (reg, lane) = element.access(r, col)?;
                                    (self.b.inputs[reg], lane)
                                }
                                Value::Integer(..) if !integer && element.rows > 1 => {
                                    let (_, lane) = element.access(0, col)?;
                                    let index = self.integer(*row, false)?;
                                    (indexed.load(self.b, slot, element, index), lane)
                                }
                                _ => return Err("unsupported DXIL input row".into()),
                            };
                            self.values.push(if element.scalar_index {
                                Value::Integer(vector, false)
                            } else if integer {
                                Value::Integer(self.b.op(81, super::UINT, &[vector, lane]), false)
                            } else {
                                Value::Input(vector, lane)
                            });
                        }
                        (Value::Store(id), 5) if id == *ty => {
                            let (reg, lane) =
                                at(output_regs, slot)?.access(self.int(*row)?, col)?;
                            if self.b.output_masks[reg] & (1 << lane) == 0
                                || !matches!(
                                    self.values[value],
                                    Value::Literal(_) | Value::Input(..) | Value::Float(_)
                                )
                            {
                                return Err("DXIL output lane".into());
                            }
                            let result = &mut output[reg][lane as usize];
                            if let Some(flow) = &self.flow {
                                if !flow.writes_output() && result.is_none() {
                                    return Err(
                                        "conditional DXIL output without initializer".into()
                                    );
                                }
                                if self.vertex_heap() {
                                    if slot_ptr == 0 {
                                        slot_ptr = self.b.id();
                                        emit(&mut self.b.constants, 32, &[slot_ptr, 6, FLOAT]);
                                    }
                                    let ptr = &mut slots[reg][lane as usize];
                                    if *ptr == 0 {
                                        *ptr = self.b.id();
                                        emit(&mut self.b.variables, 59, &[slot_ptr, *ptr, 6]);
                                    }
                                    let id = self.scalar(value)?;
                                    emit(&mut self.b.body, 62, &[*ptr, id]);
                                } else if result.is_some() {
                                    return Err("duplicate DXIL output lane".into());
                                }
                            }
                            *result = Some(value);
                        }
                        _ => return Err("unsupported DXIL intrinsic".into()),
                    }
                }
                (2, fields @ ([a, b, op] | [a, b, op, 0..=31])) => {
                    let opcode = match op {
                        0 => 129,
                        1 => 131,
                        2 => 133,
                        4 => 136,
                        _ => return Err("unsupported DXIL binary operation".into()),
                    };
                    let lhs = self.scalar(self.index(*a)?)?;
                    let rhs = self.scalar(self.index(*b)?)?;
                    let value = self.b.op(opcode, FLOAT, &[lhs, rhs]);
                    if opcode == 129 && self.b.quad_emitted {
                        self.types.exchange.add(lhs, rhs, value);
                    }
                    if fields.get(3).copied().unwrap_or(0) == 0 {
                        emit(&mut self.b.annotations, 71, &[value, 42]); // NoContraction
                    }
                    self.values.push(Value::Float(value));
                }
                (kind, data) => {
                    return Err(format!(
                        "unsupported DXIL instruction {kind} fields={} blocks={count}",
                        data.len()
                    ));
                }
            }
            if let Some(flow) = &mut self.flow
                && self.values.len() != next
            {
                if self.b.compute_group.is_some() && self.b.heap_flags != 0 {
                    flow.observe_origin(&self.values, record);
                }
                self.materialize(next)?;
            }
        }
        if !indexed.init.is_empty() {
            self.b.body.splice(entry_end..entry_end, indexed.init);
        }
        if slot_ptr != 0 {
            for (lane, ptr) in output.iter_mut().flatten().zip(slots.into_iter().flatten()) {
                if ptr != 0 {
                    *lane = Some(self.values.len());
                    self.values.push(Value::Float(self.b.op(61, FLOAT, &[ptr])));
                }
            }
        }
        self.store_outputs(output)
    }

    fn store_outputs(&mut self, output: [[Option<usize>; 4]; OUTPUT_COUNT]) -> Result<()> {
        let mut zero = None;
        for (i, lanes) in output.into_iter().enumerate() {
            if self.b.output_masks[i] == 0 {
                continue;
            }
            if i == DEPTH_SLOT {
                self.b.outputs[i] = self.scalar(lanes[0].ok_or("unwritten DXIL depth")?)?;
                continue;
            }
            // Preserve a whole vector across scalar loadInput/storeOutput chains.
            if let [
                Some(Value::Input(id, 0)),
                Some(Value::Input(g, 1)),
                Some(Value::Input(b, 2)),
                Some(Value::Input(a, 3)),
            ] = lanes.map(|v| v.map(|idx| self.values[idx]))
                && id == g
                && g == b
                && b == a
            {
                self.b.outputs[i] = id;
                continue;
            }
            let (ty, width) = if self.b.pixel {
                super::color_output(self.b.output_masks[i])?
            } else {
                (VECTOR, 4)
            };
            let mut components = [0; 4];
            for (lane, value) in lanes.into_iter().take(width).enumerate() {
                components[lane] = match value {
                    Some(index) => self.scalar(index)?,
                    None if self.b.output_masks[i] & (1 << lane) == 0 => {
                        *zero.get_or_insert_with(|| {
                            let id = self.b.id();
                            emit(&mut self.b.constants, 43, &[FLOAT, id, 0]);
                            id
                        })
                    }
                    None => return Err("unwritten DXIL output".into()),
                };
            }
            self.b.outputs[i] = if width == 1 {
                components[0]
            } else {
                self.b.op(80, ty, &components[..width])
            };
        }
        Ok(())
    }
}

#[cfg(test)]
fn fragment(b: &mut Builder) -> Function<'_> {
    b.pixel = true;
    b.bound = 104;
    Function {
        b,
        values: (100..104).map(Value::Float).collect(),
        booleans: [0; 2],
        clamp: [0; 2],
        line_center: 0,
        last_raw_base: None,
        types: ScalarTypes::default(),
        signed: 0,
        flow: None,
        discarded: false,
        resources: Vec::new(),
    }
}

#[test]
fn dxil_tables_reject_stores_and_excessive_private_data() {
    let mut b = Builder::default();
    let mut f = fragment(&mut b);
    f.types.integer = Some(0);
    f.types.arrays.push((1, 1024, 0));
    let mut arrays = locals::Locals::default();
    let value = arrays.table(f.b, &f.types, 1, &[0; 1024]).unwrap();
    f.values = vec![value, Value::Int(0), Value::Int(1023)];
    let address = f.address(1, 3, 2, 1).unwrap();
    f.values.push(address);
    assert!(f.read_local(1, 0).is_ok());
    assert!(f.read_local(1, 1).is_err());
    assert!(f.write_local(1, 2).is_err());
    f.values[2] = Value::Int(1024);
    assert!(f.address(1, 4, 3, 2).is_err());
    assert!(arrays.table(f.b, &f.types, 1, &[0; 1024]).is_ok());
    assert!(arrays.table(f.b, &f.types, 1, &[0; 1024]).is_err());
}

#[test]
fn validates_dxil_noalias_scope_and_domain_ids() {
    let mut m = Metadata {
        nodes: vec![(3, &[2]), (5, &[2, 3, 4]), (5, &[3, 4]), (1, &[65])],
        values: &[],
    };
    assert!(m.noalias(0).is_ok());
    assert!(m.noalias(u64::MAX).is_err());
    m.nodes[1] = (5, &[1, 3, 4]);
    assert!(m.noalias(0).is_err());
    m.nodes[1] = (5, &[2, 5, 4]);
    assert!(m.noalias(0).is_err());
    m.nodes[1] = (5, &[2, 3, 4]);
    m.nodes[2] = (5, &[2, 4]);
    assert!(m.noalias(0).is_err());
}

#[test]
fn fragment_output_emits_exact_declared_width_and_rejects_missing_lanes() {
    for (mask, ty, width) in [
        (1, FLOAT, 1),
        (3, super::UV, 2),
        (7, super::DIRECTION, 3),
        (15, VECTOR, 4),
    ] {
        let mut b = Builder::default();
        let mut f = fragment(&mut b);
        f.b.output_masks[0] = mask;
        let mut outputs = [[None; 4]; OUTPUT_COUNT];
        for (i, lane) in outputs[0].iter_mut().take(width).enumerate() {
            *lane = Some(i);
        }
        f.store_outputs(outputs).unwrap();
        if width == 1 {
            assert_eq!(f.b.outputs[0], 100);
            assert!(f.b.body.is_empty());
        } else {
            assert_eq!(f.b.outputs[0], 104);
            assert_eq!(
                f.b.body,
                &[((width as u32 + 3) << 16) | 80, ty, 104, 100, 101, 102, 103][..3 + width]
            );
        }
        assert!(f.b.constants.is_empty());
        outputs[0][width - 1] = None;
        assert!(f.store_outputs(outputs).is_err());
    }
    for mask in [0, 2, 5, 8, 14] {
        assert!(super::color_output(mask).is_err());
    }
}

#[test]
fn dot4_constructs_ordered_vec4s_and_reuses_an_identical_operand() {
    let mut b = Builder::default();
    let mut f = fragment(&mut b);
    let ordered = [4, 3, 2, 1, 1, 2, 3, 4];
    assert_eq!(f.float_op(56, &ordered).unwrap(), 106);
    let construct = (7 << 16) | 80;
    let dot = (5 << 16) | 148;
    assert_eq!(f.b.body[..7], [construct, VECTOR, 104, 100, 101, 102, 103]);
    assert_eq!(
        f.b.body[7..14],
        [construct, VECTOR, 105, 103, 102, 101, 100]
    );
    assert_eq!(f.b.body[14..], [dot, FLOAT, 106, 104, 105]);
    f.b.body.clear();
    assert_eq!(f.float_op(56, &[4, 3, 2, 1, 4, 3, 2, 1]).unwrap(), 108);
    assert_eq!(f.b.body[..7], [construct, VECTOR, 107, 100, 101, 102, 103]);
    assert_eq!(f.b.body[7..], [dot, FLOAT, 108, 107, 107]);
    assert!(!f.b.math.dp2 && !f.b.math.dp3);
    assert!(f.float_op(56, &ordered[..6]).is_err());
    assert!(f.float_op(55, &ordered).is_err());
    f.values[0] = Value::Int(1);
    assert!(f.float_op(56, &[1, 2, 3, 1, 1, 2, 3, 4]).is_err());
}

#[test]
fn scalar_derivatives_require_live_fragment_lanes() {
    for (opcode, spv) in [(83, 213), (84, 214), (85, 210), (86, 211)] {
        let mut b = Builder::default();
        let mut f = fragment(&mut b);
        f.b.pixel = false;
        assert!(f.float_op(opcode, &[1]).is_err());
        f.b.pixel = true;
        f.discarded = true;
        assert!(f.float_op(opcode, &[1]).is_err());
        f.discarded = false;
        assert!(f.float_op(opcode, &[1, 2]).is_err());
        assert!(!f.b.math.derivative_control);
        assert_eq!(f.float_op(opcode, &[1]).unwrap(), 104);
        assert_eq!(f.b.body, [(4 << 16) | spv, FLOAT, 104, 103]);
        assert!(f.b.math.derivative_control);
    }
}

#[test]
fn unary_scalar_intrinsics_require_one_float_and_use_glsl_opcodes() {
    for (op, glsl) in [
        (6, 4),
        (12, 14),
        (13, 13),
        (14, 15),
        (15, 17),
        (16, 16),
        (17, 18),
        (18, 20),
        (19, 19),
        (20, 21),
        (21, 29),
        (22, 10),
        (23, 30),
        (24, 31),
        (25, 32),
        (26, 2),
        (27, 8),
        (28, 9),
        (29, 3),
    ] {
        let mut b = Builder::default();
        let mut f = fragment(&mut b);
        assert_eq!(f.float_op(op, &[1]).unwrap(), 104);
        assert!(f.b.math.glsl);
        assert_eq!(
            f.b.body,
            [(6 << 16) | 12, FLOAT, 104, super::GLSL, glsl, 103]
        );
        assert!(f.float_op(op, &[]).is_err());
        assert!(f.float_op(op, &[1, 2]).is_err());
        f.values[3] = Value::Int(1);
        assert!(f.float_op(op, &[1]).is_err());
    }
}

pub(super) fn lower(
    b: &mut Builder,
    code: &[u8],
    inputs: &[Parameter],
    outputs: &[Parameter],
) -> Result<Vec<(u32, u32)>> {
    let minor = word(code, 0)? & 15;
    let begin = 8 + word(code, 16)? as usize;
    let len = word(code, 20)? as usize;
    if &code[8..12] != b"DXIL"
        || word(code, 12)? != 0x100 + minor
        || begin < 24
        || !begin.is_multiple_of(4)
        || begin + len != code.len()
    {
        return Err("invalid DXIL program header".into());
    }
    let records = bitstream::decode(&code[begin..])?;
    let (values, types) = declarations(&records, b)?;
    let sums = b.guarded_heap && b.wave_requested && b.heap_flags == RESOURCE_HEAP && minor == 6;
    if !sums
        && b.guarded_heap
        && b.wave_requested
        && (minor != 6
            || !values.iter().any(|v| matches!(v, Value::Quad(..)))
            || values.iter().any(|v| matches!(v, Value::Wave(..))))
    {
        return Err("expected isolated DXIL quad operations".into());
    }
    let interface = interfaces(&records, &values, b, minor, inputs, outputs)?;
    let mut function = Function {
        signed: if b.compute_group.is_some() {
            super::compute::SINT
        } else {
            0
        },
        b,
        values,
        booleans: [0; 2],
        clamp: [0; 2],
        line_center: 0,
        last_raw_base: None,
        types,
        flow: None,
        discarded: false,
        resources: interface.resources,
    };
    #[cfg(all(feature = "guarded-dxil", feature = "ssbo-dxil", feature = "wave-dxil"))]
    if sums {
        return function.group_sums(&records);
    }
    if function.b.guarded_heap
        && !function.b.wave_requested
        && function.b.heap_flags == RESOURCE_HEAP
        && !function.b.typed_read
        && function.types.groups.is_empty()
        && let Some(plan) = window::prove(&records, &function.values, &function.types)
    {
        plan.emit(&mut function)?;
        function.validate_heaps()?;
        return Ok(function.registers());
    }
    #[cfg(any(test, feature = "ssbo-dxil"))]
    let scatter_start = if function.b.guarded_heap
        && function
            .values
            .iter()
            .any(|v| matches!(v, Value::Ssbo(_, 140, _)))
    {
        if !matches!(function.b.compute_group, Some([_, 1, 1]))
            || !function.types.groups.is_empty()
            || function
                .values
                .iter()
                .any(|v| matches!(v, Value::ResourceOp(_, 69 | 67)))
        {
            return Err("invalid DXIL scatter group or store".into());
        }
        function.b.scatter = Some([0; 3]);
        function.b.heap_words = true;
        Some(function.values.len())
    } else {
        None
    };
    let linear = if function
        .values
        .iter()
        .any(|v| matches!(v, Value::ResourceOp(_, 69)))
    {
        if !matches!(function.b.compute_group, Some([_, _, 1])) || !function.types.groups.is_empty()
        {
            return Err("DXIL linear store group".into());
        }
        let address =
            linear::prove(&records, &function.values).ok_or("unproven DXIL linear store")?;
        function.b.linear = Some(0);
        Some(address)
    } else {
        None
    };
    let grid =
        if function.b.guarded_heap && function.b.wave_requested && function.types.groups.is_empty()
        {
            grid::unroll(&records, &function.values, &function.types, function.b)
        } else {
            None
        };
    if grid.is_some() {
        let id = function.b.id();
        emit(&mut function.b.constants, 23, &[id, function.signed, 2]);
        function.types.grid_offset = Some(id);
    }
    #[cfg(any(test, feature = "ssbo-dxil"))]
    let grid = if scatter_start.is_some() {
        Some(function.nested_scatter(&records)?)
    } else {
        grid
    };
    function.run(
        grid.as_ref().unwrap_or(&records),
        &interface.inputs,
        &interface.outputs,
    )?;
    #[cfg(any(test, feature = "ssbo-dxil"))]
    if let Some(start) = scatter_start {
        function.b.scatter = Some(
            function
                .prove_scatter(&records, start)
                .ok_or("unproven DXIL scatter destination")?,
        );
    }
    if let Some(id) = linear {
        let Some(&Value::HeapAddress(144, 0, offset)) = function.values.get(id) else {
            return Err("invalid linear store extent".into());
        };
        function.b.linear = Some(offset);
    }
    function.validate_heaps()?;
    Ok(function.registers())
}
