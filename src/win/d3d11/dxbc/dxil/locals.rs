use super::super::UINT;
use super::{BOOL, Builder, FLOAT, Function, Result, ScalarTypes, Value, at, emit};

#[derive(Default)]
pub(super) struct Locals {
    pointers: [u32; 2],
    words: u32,
}

impl Locals {
    fn declare(
        &mut self,
        b: &mut Builder,
        types: &ScalarTypes,
        ty: u64,
        table: bool,
    ) -> Result<(u32, u32, u32, u32)> {
        let &(_, n, elem) = types
            .arrays
            .iter()
            .find(|e| e.0 == ty)
            .ok_or("DXIL array type")?;
        let (limit, total) = if table { (1024, 2048) } else { (256, 1024) };
        if !(1..=limit).contains(&n) || self.words + n as u32 > total {
            return Err("DXIL private array size".into());
        }
        let word = if types.integer == Some(elem) {
            UINT
        } else if types.float == Some(elem) {
            FLOAT
        } else {
            return Err("DXIL private array element".into());
        };
        self.words += n as u32;
        b.math.uint = true;
        let len = b.uint(n as u32);
        let array = b.id();
        let ptr = b.id();
        emit(&mut b.constants, 28, &[array, word, len]);
        emit(&mut b.constants, 32, &[ptr, 6, array]);
        let element_ptr = &mut self.pointers[usize::from(word == UINT)];
        if *element_ptr == 0 {
            *element_ptr = b.id();
            emit(&mut b.constants, 32, &[*element_ptr, 6, word]);
        }
        Ok((array, ptr, *element_ptr, word))
    }

    pub(super) fn table(
        &mut self,
        b: &mut Builder,
        types: &ScalarTypes,
        ty: u64,
        data: &[u64],
    ) -> Result<Value> {
        let (array, ptr, element_ptr, word) = self.declare(b, types, ty, true)?;
        let id = b.id();
        let mut init = Vec::with_capacity(data.len() + 2);
        let value = b.id();
        init.extend_from_slice(&[array, value]);
        let mut constants = std::collections::HashMap::new();
        for &raw in data {
            let bits = u32::try_from(raw).map_err(|_| "DXIL table word")?;
            init.push(*constants.entry(bits).or_insert_with(|| {
                let id = b.id();
                emit(&mut b.constants, 43, &[word, id, bits]);
                id
            }));
        }
        emit(&mut b.constants, 44, &init);
        emit(&mut b.variables, 59, &[ptr, id, 6, value]);
        Ok(Value::Table(ty, id, element_ptr))
    }
}

impl Function<'_> {
    pub(super) fn allocate(
        &mut self,
        locals: &mut Locals,
        ty: u64,
        count_ty: u64,
        size: u64,
    ) -> Result<Value> {
        if self.types.integer != Some(count_ty) || *at(&self.values, size)? != Value::Int(1) {
            return Err("DXIL variable allocation".into());
        }
        let (_, ptr, element_ptr, _) = locals.declare(self.b, &self.types, ty, false)?;
        let id = self.b.id();
        emit(&mut self.b.variables, 59, &[ptr, id, 6]);
        Ok(Value::Local(ty, id, element_ptr))
    }

    pub(super) fn address(&mut self, ty: u64, base: u64, zero: u64, index: u64) -> Result<Value> {
        let (array, id, ptr, writable) = match self.values[self.index(base)?] {
            Value::Local(ty, id, ptr) => (ty, id, ptr, true),
            Value::Table(ty, id, ptr) => (ty, id, ptr, false),
            _ => return Err("DXIL expected private array".into()),
        };
        if array != ty || self.values[self.index(zero)?] != Value::Int(0) {
            return Err("DXIL array base".into());
        }
        let &(_, n, elem) = self
            .types
            .arrays
            .iter()
            .find(|e| e.0 == ty)
            .ok_or("DXIL array type")?;
        let lane = match self.values[self.index(index)?] {
            Value::Int(i) if u64::from(i) < n => self.b.uint(i),
            Value::Integer(..) => {
                self.b.math.condition = true;
                let i = self.integer(index, false)?;
                let count = self.b.uint(n as u32);
                let valid = self.b.op(176, BOOL, &[i, count]);
                let zero = self.b.uint(0);
                self.b.op(169, UINT, &[valid, i, zero])
            }
            _ => return Err("DXIL invalid array index".into()),
        };
        Ok(Value::Address(
            elem,
            self.b.op(65, ptr, &[id, lane]),
            writable,
        ))
    }

    pub(super) fn read_local(&mut self, ptr: u64, ty: u64) -> Result<Value> {
        let Value::Address(elem, address, _) = self.values[self.index(ptr)?] else {
            return Err("DXIL load address".into());
        };
        if ty != elem {
            return Err("DXIL load type".into());
        }
        Ok(if self.types.integer == Some(elem) {
            Value::Integer(self.b.op(61, UINT, &[address]), false)
        } else {
            Value::Float(self.b.op(61, FLOAT, &[address]))
        })
    }

    pub(super) fn write_local(&mut self, ptr: u64, data: u64) -> Result<()> {
        let Value::Address(elem, address, true) = self.values[self.index(ptr)?] else {
            return Err("DXIL store address".into());
        };
        let word = if self.types.integer == Some(elem) {
            self.integer(data, false)?
        } else {
            self.scalar(self.index(data)?)?
        };
        emit(&mut self.b.body, 62, &[address, word]);
        Ok(())
    }
}
