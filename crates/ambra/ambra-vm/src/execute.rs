use crate::context::Context;
use crate::limits::{Budget, Exhausted};
use crate::trap::Trap;
use crate::value::Value;
use crate::vm::{Frame, MAXIMUM_DEPTH, Outcome, Vm};
use ambra_bytecode::{Instruction, Module, Op};
use dome_ecs::Entity;
use dome_math::Vec3;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

impl Vm {
    pub(crate) fn execute(
        &mut self,
        module: &Module,
        context: &mut dyn Context,
        budget: &mut Budget,
    ) -> Result<Outcome, Trap> {
        loop {
            if let Err(exhausted) = budget.spend() {
                let frame = *self.frames.last().expect("an ambra frame executes");
                let message = match exhausted {
                    Exhausted::Instructions { limit } => {
                        format!("the call runs past its {limit} instruction budget")
                    }
                    Exhausted::Timeout { timeout } => {
                        format!("the call runs past its {timeout:?} timeout budget")
                    }
                };
                return Err(fault(module, frame, message));
            }
            let frame = *self.frames.last().expect("an ambra frame executes");
            let instruction = module.functions[frame.function as usize].code[frame.pc];
            self.frames.last_mut().expect("an ambra frame executes").pc += 1;
            let base = frame.base;
            let dst = base + instruction.a as usize;
            match instruction.op {
                Op::LoadConstant => {
                    self.stack[dst] =
                        Value::constant(&module.constants[instruction.imm as usize], module);
                }
                Op::LoadGlobal => {
                    self.stack[dst] = self.globals[instruction.imm as usize].clone();
                }
                Op::StoreGlobal => {
                    let value = self.stack[base + instruction.b as usize].clone();
                    self.globals[instruction.imm as usize] = value;
                }
                Op::Move => {
                    if instruction.a != instruction.low() {
                        self.stack[dst] = self.stack[base + instruction.low() as usize].clone();
                    }
                }
                Op::LoadUnit => self.stack[dst] = Value::Unit,
                Op::Not => {
                    let value = self.stack[base + instruction.b as usize].boolean();
                    self.stack[dst] = Value::Bool(!value);
                }
                Op::NegateInt => {
                    let value = self.stack[base + instruction.b as usize].integer();
                    let value = value
                        .checked_neg()
                        .ok_or_else(|| fault(module, frame, "the int holds no minus"))?;
                    self.stack[dst] = Value::Int(value);
                }
                Op::NegateFloat => {
                    let value = self.stack[base + instruction.b as usize].float();
                    self.stack[dst] = Value::Float(-value);
                }
                Op::NegateVector => {
                    let value = self.stack[base + instruction.b as usize].vector();
                    self.stack[dst] = Value::Vector(-value);
                }
                Op::AddInt => {
                    let (left, right) = self.integers(base, instruction);
                    let value = integer(module, frame, left.checked_add(right), right, false)?;
                    self.stack[dst] = Value::Int(value);
                }
                Op::SubtractInt => {
                    let (left, right) = self.integers(base, instruction);
                    let value = integer(module, frame, left.checked_sub(right), right, false)?;
                    self.stack[dst] = Value::Int(value);
                }
                Op::MultiplyInt => {
                    let (left, right) = self.integers(base, instruction);
                    let value = integer(module, frame, left.checked_mul(right), right, false)?;
                    self.stack[dst] = Value::Int(value);
                }
                Op::DivideInt => {
                    let (left, right) = self.integers(base, instruction);
                    let value = integer(module, frame, left.checked_div(right), right, true)?;
                    self.stack[dst] = Value::Int(value);
                }
                Op::RemainderInt => {
                    let (left, right) = self.integers(base, instruction);
                    let value = integer(module, frame, left.checked_rem(right), right, true)?;
                    self.stack[dst] = Value::Int(value);
                }
                Op::AddFloat => {
                    let (left, right) = self.floats(base, instruction);
                    self.stack[dst] = Value::Float(left + right);
                }
                Op::SubtractFloat => {
                    let (left, right) = self.floats(base, instruction);
                    self.stack[dst] = Value::Float(left - right);
                }
                Op::MultiplyFloat => {
                    let (left, right) = self.floats(base, instruction);
                    self.stack[dst] = Value::Float(left * right);
                }
                Op::DivideFloat => {
                    let (left, right) = self.floats(base, instruction);
                    self.stack[dst] = Value::Float(left / right);
                }
                Op::RemainderFloat => {
                    let (left, right) = self.floats(base, instruction);
                    self.stack[dst] = Value::Float(left % right);
                }
                Op::AddVector => {
                    let (left, right) = self.vectors(base, instruction);
                    self.stack[dst] = Value::Vector(left + right);
                }
                Op::SubtractVector => {
                    let (left, right) = self.vectors(base, instruction);
                    self.stack[dst] = Value::Vector(left - right);
                }
                Op::ScaleVector => {
                    let vector = self.stack[base + instruction.low() as usize].vector();
                    let scalar = self.stack[base + instruction.high() as usize].float() as f32;
                    self.stack[dst] = Value::Vector(vector * scalar);
                }
                Op::DivideVector => {
                    let vector = self.stack[base + instruction.low() as usize].vector();
                    let scalar = self.stack[base + instruction.high() as usize].float() as f32;
                    self.stack[dst] = Value::Vector(vector / scalar);
                }
                Op::Concat => {
                    let text = {
                        let (left, right) = self.texts(base, instruction);
                        format!("{left}{right}")
                    };
                    self.stack[dst] = Value::Text(Arc::from(text));
                }
                Op::EqualInt => {
                    let (left, right) = self.integers(base, instruction);
                    self.stack[dst] = Value::Bool(left == right);
                }
                Op::NotEqualInt => {
                    let (left, right) = self.integers(base, instruction);
                    self.stack[dst] = Value::Bool(left != right);
                }
                Op::EqualFloat => {
                    let (left, right) = self.floats(base, instruction);
                    self.stack[dst] = Value::Bool(left == right);
                }
                Op::NotEqualFloat => {
                    let (left, right) = self.floats(base, instruction);
                    self.stack[dst] = Value::Bool(left != right);
                }
                Op::EqualBool => {
                    let (left, right) = self.booleans(base, instruction);
                    self.stack[dst] = Value::Bool(left == right);
                }
                Op::NotEqualBool => {
                    let (left, right) = self.booleans(base, instruction);
                    self.stack[dst] = Value::Bool(left != right);
                }
                Op::EqualText => {
                    let equal = {
                        let (left, right) = self.texts(base, instruction);
                        left == right
                    };
                    self.stack[dst] = Value::Bool(equal);
                }
                Op::NotEqualText => {
                    let equal = {
                        let (left, right) = self.texts(base, instruction);
                        left != right
                    };
                    self.stack[dst] = Value::Bool(equal);
                }
                Op::EqualEntity => {
                    let (left, right) = self.entities(base, instruction);
                    self.stack[dst] = Value::Bool(left == right);
                }
                Op::NotEqualEntity => {
                    let (left, right) = self.entities(base, instruction);
                    self.stack[dst] = Value::Bool(left != right);
                }
                Op::EqualVector => {
                    let (left, right) = self.vectors(base, instruction);
                    self.stack[dst] = Value::Bool(left == right);
                }
                Op::NotEqualVector => {
                    let (left, right) = self.vectors(base, instruction);
                    self.stack[dst] = Value::Bool(left != right);
                }
                Op::LessInt => {
                    let (left, right) = self.integers(base, instruction);
                    self.stack[dst] = Value::Bool(left < right);
                }
                Op::LessEqualInt => {
                    let (left, right) = self.integers(base, instruction);
                    self.stack[dst] = Value::Bool(left <= right);
                }
                Op::GreaterInt => {
                    let (left, right) = self.integers(base, instruction);
                    self.stack[dst] = Value::Bool(left > right);
                }
                Op::GreaterEqualInt => {
                    let (left, right) = self.integers(base, instruction);
                    self.stack[dst] = Value::Bool(left >= right);
                }
                Op::LessFloat => {
                    let (left, right) = self.floats(base, instruction);
                    self.stack[dst] = Value::Bool(left < right);
                }
                Op::LessEqualFloat => {
                    let (left, right) = self.floats(base, instruction);
                    self.stack[dst] = Value::Bool(left <= right);
                }
                Op::GreaterFloat => {
                    let (left, right) = self.floats(base, instruction);
                    self.stack[dst] = Value::Bool(left > right);
                }
                Op::GreaterEqualFloat => {
                    let (left, right) = self.floats(base, instruction);
                    self.stack[dst] = Value::Bool(left >= right);
                }
                Op::Jump => {
                    self.frames.last_mut().expect("an ambra frame executes").pc =
                        instruction.imm as usize;
                }
                Op::JumpIfFalse => {
                    let jump = !self.stack[base + instruction.b as usize].boolean();
                    if jump {
                        self.frames.last_mut().expect("an ambra frame executes").pc =
                            instruction.imm as usize;
                    }
                }
                Op::JumpIfTrue => {
                    let jump = self.stack[base + instruction.b as usize].boolean();
                    if jump {
                        self.frames.last_mut().expect("an ambra frame executes").pc =
                            instruction.imm as usize;
                    }
                }
                Op::Call => {
                    let callee = instruction.imm as usize;
                    let at = base + instruction.b as usize;
                    if self.frames.len() >= MAXIMUM_DEPTH {
                        return Err(fault(module, frame, "the ambra call stack overflows"));
                    }
                    let registers = module.functions[callee].registers as usize;
                    self.stack.resize(at + registers, Value::Unit);
                    self.frames.push(Frame {
                        function: instruction.imm,
                        base: at,
                        pc: 0,
                        dst: instruction.a,
                    });
                }
                Op::CallHost => {
                    let arity = instruction.high() as usize;
                    let at = base + instruction.low() as usize;
                    let value = context
                        .host(instruction.imm as u16, &self.stack[at..at + arity])
                        .map_err(|trap| {
                            trap.locate(&module.functions[frame.function as usize].name, frame.pc)
                        })?;
                    self.stack[dst] = value;
                }
                Op::EmitEvent => {
                    let arity = instruction.high() as usize;
                    let at = base + instruction.low() as usize;
                    let name = match &module.constants[instruction.imm as usize] {
                        ambra_bytecode::Constant::Text(name) => name,
                        _ => panic!("an emitted event names its host event in text"),
                    };
                    context
                        .emit(name, &self.stack[at..at + arity])
                        .map_err(|trap| {
                            trap.locate(&module.functions[frame.function as usize].name, frame.pc)
                        })?;
                }
                Op::Return | Op::ReturnUnit => {
                    let value = if instruction.op == Op::Return {
                        self.stack[base + instruction.b as usize].clone()
                    } else {
                        Value::Unit
                    };
                    let frame = self.frames.pop().expect("an ambra frame returns");
                    match self.frames.last().copied() {
                        Some(caller) => {
                            let registers =
                                module.functions[caller.function as usize].registers as usize;
                            let target = caller.base + frame.dst as usize;
                            self.stack.resize(caller.base + registers, Value::Unit);
                            self.stack[target] = value;
                        }
                        None => {
                            self.stack.clear();
                            return Ok(Outcome::Returned(value));
                        }
                    }
                }
                Op::Stop => {
                    self.stack.clear();
                    self.frames.clear();
                    return Ok(Outcome::Stopped);
                }
                Op::MakeList => {
                    let count = instruction.imm as usize;
                    let at = base + instruction.b as usize;
                    let mut items = Vec::with_capacity(count);
                    for index in at..at + count {
                        items.push(self.stack[index].clone());
                    }
                    self.stack[dst] = Value::List(Rc::new(RefCell::new(items)));
                }
                Op::MakeStruct => {
                    let definition = &module.structs[instruction.imm as usize];
                    let count = definition.fields.len();
                    let at = base + instruction.b as usize;
                    let mut fields = Vec::with_capacity(count);
                    for index in at..at + count {
                        fields.push(self.stack[index].clone());
                    }
                    self.stack[dst] = Value::Struct {
                        name: Arc::from(definition.name.as_str()),
                        fields: Rc::new(RefCell::new(fields)),
                    };
                }
                Op::MakeEnum => {
                    let definition = &module.enums[instruction.component() as usize];
                    self.stack[dst] = Value::Enum {
                        domain: Arc::from(definition.name.as_str()),
                        variant: Arc::from(
                            definition.variants[instruction.field() as usize].as_str(),
                        ),
                    };
                }
                Op::WrapOptional => {
                    let value = self.stack[base + instruction.b as usize].clone();
                    self.stack[dst] = Value::Optional(Some(Box::new(value)));
                }
                Op::UnwrapOptional => {
                    let held = self.stack[base + instruction.b as usize].clone();
                    match held {
                        Value::Optional(Some(value)) => self.stack[dst] = *value,
                        Value::Optional(None) => {
                            return Err(fault(module, frame, "the optional holds no value"));
                        }
                        other => {
                            panic!("an ambra {} stands where an optional belongs", other.kind())
                        }
                    }
                }
                Op::ReadStructField => {
                    let structure = self.stack[base + instruction.b as usize].structure();
                    let value = structure
                        .borrow()
                        .get(instruction.imm as usize)
                        .cloned()
                        .expect("a checked struct field stands inside its struct");
                    self.stack[dst] = value;
                }
                Op::WriteStructField => {
                    let structure = self.stack[base + instruction.a as usize].structure();
                    let value = self.stack[base + instruction.b as usize].clone();
                    let previous = {
                        let mut fields = structure.borrow_mut();
                        std::mem::replace(&mut fields[instruction.imm as usize], value)
                    };
                    self.journal.record_struct_field(
                        &structure,
                        instruction.imm as usize,
                        previous,
                    );
                }
                Op::EqualOptional | Op::NotEqualOptional => {
                    let equal = {
                        let left = &self.stack[base + instruction.low() as usize];
                        let right = &self.stack[base + instruction.high() as usize];
                        left == right
                    };
                    self.stack[dst] = Value::Bool(if instruction.op == Op::EqualOptional {
                        equal
                    } else {
                        !equal
                    });
                }
                Op::EqualEnum | Op::NotEqualEnum => {
                    let equal = {
                        let left = &self.stack[base + instruction.low() as usize];
                        let right = &self.stack[base + instruction.high() as usize];
                        left == right
                    };
                    self.stack[dst] = Value::Bool(if instruction.op == Op::EqualEnum {
                        equal
                    } else {
                        !equal
                    });
                }
                Op::MakeVector => {
                    let at = base + instruction.b as usize;
                    let vector = Vec3::new(
                        self.stack[at].float() as f32,
                        self.stack[at + 1].float() as f32,
                        self.stack[at + 2].float() as f32,
                    );
                    self.stack[dst] = Value::Vector(vector);
                }
                Op::ListLength => {
                    let length = self.stack[base + instruction.b as usize]
                        .list()
                        .borrow()
                        .len();
                    self.stack[dst] = Value::Int(length as i64);
                }
                Op::TextLength => {
                    let length = self.stack[base + instruction.b as usize]
                        .text()
                        .chars()
                        .count();
                    self.stack[dst] = Value::Int(length as i64);
                }
                Op::ListPush => {
                    let value = self.stack[base + instruction.b as usize].clone();
                    let list = self.stack[base + instruction.a as usize].list();
                    list.borrow_mut().push(value);
                    self.journal.record_push(&list);
                }
                Op::ListGet => {
                    let index = self.stack[base + instruction.high() as usize].integer();
                    let list = self.stack[base + instruction.low() as usize].list();
                    let value = read_item(module, frame, &list, index)?;
                    self.stack[dst] = value;
                }
                Op::ListSet => {
                    let index = self.stack[base + instruction.low() as usize].integer();
                    let value = self.stack[base + instruction.high() as usize].clone();
                    let list = self.stack[base + instruction.a as usize].list();
                    let (at, previous) = write_item(module, frame, &list, index, value)?;
                    self.journal.record_replace(&list, at, previous);
                }
                Op::ReadField => {
                    let row = self.stack[base + instruction.b as usize].component();
                    let value = context.read(row, instruction.component(), instruction.field());
                    self.stack[dst] = value;
                }
                Op::WriteField => {
                    let row = self.stack[base + instruction.a as usize].component();
                    let value = self.stack[base + instruction.b as usize].clone();
                    context.write(row, instruction.component(), instruction.field(), value);
                }
                Op::Has => {
                    let entity = self.stack[base + instruction.b as usize].entity();
                    let has = context.has(entity, instruction.component());
                    self.stack[dst] = Value::Bool(has);
                }
                Op::Spawn => {
                    let entity = context.spawn();
                    self.stack[dst] = Value::Entity(entity);
                }
                Op::Despawn => {
                    let entity = self.stack[base + instruction.b as usize].entity();
                    context.despawn(entity);
                }
                Op::AddComponent => {
                    let component = instruction.component();
                    let count = module.components[component as usize].fields.len();
                    let at = base + instruction.a as usize;
                    let mut fields = Vec::with_capacity(count);
                    for index in at..at + count {
                        fields.push(self.stack[index].clone());
                    }
                    let entity = self.stack[base + instruction.b as usize].entity();
                    context.add(entity, component, &fields);
                }
                Op::RemoveComponent => {
                    let entity = self.stack[base + instruction.b as usize].entity();
                    context.remove(entity, instruction.component());
                }
                Op::IntToFloat => {
                    let value = self.stack[base + instruction.b as usize].integer();
                    self.stack[dst] = Value::Float(value as f64);
                }
                Op::FloatToInt => {
                    let value = self.stack[base + instruction.b as usize].float();
                    if !(value.is_finite()
                        && value >= i64::MIN as f64
                        && value < -(i64::MIN as f64))
                    {
                        return Err(fault(module, frame, format!("{value} holds no int")));
                    }
                    self.stack[dst] = Value::Int(value.trunc() as i64);
                }
                Op::ToText => {
                    let value = self.stack[base + instruction.b as usize].clone();
                    let text = match value {
                        Value::Text(text) => text,
                        other => Arc::from(other.describe()),
                    };
                    self.stack[dst] = Value::Text(text);
                }
                Op::SquareRoot => {
                    let value = self.stack[base + instruction.b as usize].float();
                    self.stack[dst] = Value::Float(value.sqrt());
                }
                Op::Sine => {
                    let value = self.stack[base + instruction.b as usize].float();
                    self.stack[dst] = Value::Float(value.sin());
                }
                Op::Cosine => {
                    let value = self.stack[base + instruction.b as usize].float();
                    self.stack[dst] = Value::Float(value.cos());
                }
                Op::Floor => {
                    let value = self.stack[base + instruction.b as usize].float();
                    self.stack[dst] = Value::Float(value.floor());
                }
                Op::Absolute => {
                    let value = self.stack[base + instruction.b as usize].float();
                    self.stack[dst] = Value::Float(value.abs());
                }
                Op::Minimum => {
                    let (left, right) = self.floats(base, instruction);
                    self.stack[dst] = Value::Float(left.min(right));
                }
                Op::Maximum => {
                    let (left, right) = self.floats(base, instruction);
                    self.stack[dst] = Value::Float(left.max(right));
                }
                Op::LengthVector => {
                    let value = self.stack[base + instruction.b as usize].vector();
                    self.stack[dst] = Value::Float(value.length() as f64);
                }
                Op::NormalizeVector => {
                    let value = self.stack[base + instruction.b as usize].vector();
                    self.stack[dst] = Value::Vector(value.normalize());
                }
                Op::DotVector => {
                    let (left, right) = self.vectors(base, instruction);
                    self.stack[dst] = Value::Float(left.dot(right) as f64);
                }
                Op::VectorComponent => {
                    let vector = self.stack[base + instruction.b as usize].vector();
                    let value = match instruction.imm {
                        0 => vector.x,
                        1 => vector.y,
                        2 => vector.z,
                        other => panic!("a vector component holds the axis {other}"),
                    };
                    self.stack[dst] = Value::Float(f64::from(value));
                }
            }
        }
    }

    fn integers(&self, base: usize, instruction: Instruction) -> (i64, i64) {
        (
            self.stack[base + instruction.low() as usize].integer(),
            self.stack[base + instruction.high() as usize].integer(),
        )
    }

    fn floats(&self, base: usize, instruction: Instruction) -> (f64, f64) {
        (
            self.stack[base + instruction.low() as usize].float(),
            self.stack[base + instruction.high() as usize].float(),
        )
    }

    fn vectors(&self, base: usize, instruction: Instruction) -> (Vec3, Vec3) {
        (
            self.stack[base + instruction.low() as usize].vector(),
            self.stack[base + instruction.high() as usize].vector(),
        )
    }

    fn booleans(&self, base: usize, instruction: Instruction) -> (bool, bool) {
        (
            self.stack[base + instruction.low() as usize].boolean(),
            self.stack[base + instruction.high() as usize].boolean(),
        )
    }

    fn texts(&self, base: usize, instruction: Instruction) -> (&str, &str) {
        (
            self.stack[base + instruction.low() as usize].text(),
            self.stack[base + instruction.high() as usize].text(),
        )
    }

    fn entities(&self, base: usize, instruction: Instruction) -> (Entity, Entity) {
        (
            self.stack[base + instruction.low() as usize].entity(),
            self.stack[base + instruction.high() as usize].entity(),
        )
    }
}

fn integer(
    module: &Module,
    frame: Frame,
    value: Option<i64>,
    right: i64,
    divides: bool,
) -> Result<i64, Trap> {
    value.ok_or_else(|| {
        if divides && right == 0 {
            fault(module, frame, "the int divides by zero")
        } else {
            fault(module, frame, "the int overflows")
        }
    })
}

fn item_index(module: &Module, frame: Frame, index: i64) -> Result<usize, Trap> {
    if index < 0 {
        return Err(fault(module, frame, "the list holds no negative item"));
    }
    usize::try_from(index).map_err(|_| item_absent(module, frame, index))
}

fn read_item(
    module: &Module,
    frame: Frame,
    list: &RefCell<Vec<Value>>,
    index: i64,
) -> Result<Value, Trap> {
    let at = item_index(module, frame, index)?;
    list.borrow()
        .get(at)
        .cloned()
        .ok_or_else(|| item_absent(module, frame, index))
}

fn write_item(
    module: &Module,
    frame: Frame,
    list: &RefCell<Vec<Value>>,
    index: i64,
    value: Value,
) -> Result<(usize, Value), Trap> {
    let at = item_index(module, frame, index)?;
    match list.borrow_mut().get_mut(at) {
        Some(item) => Ok((at, std::mem::replace(item, value))),
        None => Err(item_absent(module, frame, index)),
    }
}

fn item_absent(module: &Module, frame: Frame, index: i64) -> Trap {
    fault(module, frame, format!("the list holds no item {index}"))
}

fn fault(module: &Module, frame: Frame, message: impl Into<String>) -> Trap {
    Trap::located(
        &module.functions[frame.function as usize].name,
        frame.pc,
        message,
    )
}
