use crate::builder::{ComponentPlace, FunctionBuilder, aliasable, operation};
use ambra_bytecode::{Constant, Op, fielded, pair};
use ambra_semantic::{Intrinsic, Symbol, Type};
use ambra_syntax::{Diagnostic, Expr, ExprKind, UnaryOp};

impl FunctionBuilder<'_> {
    pub(crate) fn expr(&mut self, expr: &Expr, dst: u8) -> Result<(), Diagnostic> {
        let entry = self.next;
        match &expr.kind {
            ExprKind::Int(value) => self.load(Constant::Int(*value), dst),
            ExprKind::Float(value) => self.load(Constant::Float(*value), dst),
            ExprKind::Bool(value) => self.load(Constant::Bool(*value), dst),
            ExprKind::Text(value) => {
                self.load(Constant::Text(std::sync::Arc::from(value.as_str())), dst)
            }
            ExprKind::NoneLiteral => self.load(Constant::Optional(None), dst),
            ExprKind::Name(_) | ExprKind::SelfEntity => match self.checked.info(expr).symbol {
                Symbol::Local(slot) => {
                    if dst != slot {
                        self.emit(Op::Move, dst, u16::from(slot), 0);
                    }
                }
                Symbol::Global(global) => {
                    self.emit(Op::LoadGlobal, dst, 0, u32::from(global));
                }
                _ => panic!("the compiler reads a name that holds no value"),
            },
            ExprKind::Field { base, .. } => match self.checked.info(expr).symbol {
                Symbol::Field { component, field } => {
                    let at = self.reference(base)?;
                    self.emit(
                        Op::ReadField,
                        dst,
                        u16::from(at),
                        ambra_bytecode::fielded(component, field),
                    );
                }
                Symbol::StructField { field, .. } => {
                    let structure = self.reference(base)?;
                    self.emit(
                        Op::ReadStructField,
                        dst,
                        u16::from(structure),
                        u32::from(field),
                    );
                }
                Symbol::EnumVariant {
                    enumeration,
                    variant,
                } => {
                    self.emit(Op::MakeEnum, dst, 0, fielded(enumeration, variant));
                }
                Symbol::VectorComponent(axis) => {
                    let source = self.temp()?;
                    self.expr(base, source)?;
                    self.emit(Op::VectorComponent, dst, u16::from(source), u32::from(axis));
                }
                _ => panic!("the compiler reads a field that holds no position"),
            },
            ExprKind::Index { base, index } => {
                let list = self.reference(base)?;
                let at = self.temp()?;
                self.expr(index, at)?;
                self.emit(Op::ListGet, dst, pair(list, at), 0);
            }
            ExprKind::Unary { op, operand } => {
                let source = self.temp()?;
                self.expr(operand, source)?;
                let operand_type = self.checked.info(operand).ty;
                let instruction = match (op, &operand_type) {
                    (UnaryOp::Not, _) => Op::Not,
                    (UnaryOp::Negate, Type::Value(kind)) => match kind {
                        ambra_bytecode::Kind::Int => Op::NegateInt,
                        ambra_bytecode::Kind::Float => Op::NegateFloat,
                        _ => Op::NegateVector,
                    },
                    (UnaryOp::Negate, _) => {
                        panic!("the compiler negates a value that holds no minus")
                    }
                };
                self.emit(instruction, dst, u16::from(source), 0);
            }
            ExprKind::Binary { op, lhs, rhs } => {
                if matches!(op, ambra_syntax::BinaryOp::And | ambra_syntax::BinaryOp::Or) {
                    self.expr(lhs, dst)?;
                    let skip = if *op == ambra_syntax::BinaryOp::And {
                        self.emit(Op::JumpIfFalse, 0, u16::from(dst), 0)
                    } else {
                        self.emit(Op::JumpIfTrue, 0, u16::from(dst), 0)
                    };
                    self.expr(rhs, dst)?;
                    self.patch(skip);
                } else {
                    let left_type = self.checked.info(lhs).ty;
                    let right_type = self.checked.info(rhs).ty;
                    let left = self.temp()?;
                    self.expr(lhs, left)?;
                    let right = self.temp()?;
                    self.expr(rhs, right)?;
                    let (instruction, swap) = operation(*op, left_type, right_type);
                    let operands = if swap {
                        pair(right, left)
                    } else {
                        pair(left, right)
                    };
                    self.emit(instruction, dst, operands, 0);
                }
            }
            ExprKind::List(items) => {
                let Type::List(element) = self.checked.info(expr).ty else {
                    panic!("the compiler lists items of a non-list type");
                };
                let base = self.reserve(items.len() as u16)?;
                for (position, item) in items.iter().enumerate() {
                    self.expr_as(item, base + position as u8, &element)?;
                }
                self.emit(Op::MakeList, dst, u16::from(base), items.len() as u32);
            }
            ExprKind::Call { .. } => self.call(expr, dst)?,
            ExprKind::Construct { fields, .. } => {
                let Symbol::Struct(structure) = self.checked.info(expr).symbol else {
                    panic!("the compiler builds a component outside of add")
                };
                let definition = self.checked.structs[structure as usize].fields.clone();
                let base = self.reserve(definition.len() as u16)?;
                for (position, field) in definition.iter().enumerate() {
                    let target = base + position as u8;
                    match fields
                        .iter()
                        .find(|(field_name, _)| field_name.name == field.name)
                    {
                        Some((_, value)) => self.expr_as(value, target, &field.ty)?,
                        None => {
                            let value = field
                                .default
                                .clone()
                                .expect("the checker fills a field that stands omitted");
                            self.load(value, target);
                        }
                    }
                }
                self.emit(Op::MakeStruct, dst, u16::from(base), u32::from(structure));
            }
        }
        self.next = entry;
        Ok(())
    }

    pub(crate) fn reference(&mut self, expr: &Expr) -> Result<u8, Diagnostic> {
        if let Symbol::Local(slot) = self.checked.info(expr).symbol {
            return Ok(slot);
        }
        let register = self.temp()?;
        self.expr(expr, register)?;
        Ok(register)
    }

    fn call_arguments(
        &mut self,
        arguments: &[Expr],
        params: &[Type],
        base: u8,
    ) -> Result<Vec<ComponentPlace>, Diagnostic> {
        let mut writes = Vec::new();
        for (position, argument) in arguments.iter().enumerate() {
            let target = base + position as u8;
            let param = &params[position];
            if aliasable(param)
                && let Some(place) = self.lower_component_place(argument)?
            {
                self.read_component_place_into(&place, target)?;
                let from = self.checked.info(argument).ty.clone();
                self.coerce(target, &from, param);
                writes.push(place);
                continue;
            }
            self.expr_as(argument, target, param)?;
        }
        Ok(writes)
    }

    fn call(&mut self, expr: &Expr, dst: u8) -> Result<(), Diagnostic> {
        let ExprKind::Call { arguments, .. } = &expr.kind else {
            panic!("the compiler calls an expression that calls nothing");
        };
        match self.checked.info(expr).symbol {
            Symbol::Function(index) => {
                let arity = self.checked.functions[index as usize].arity as u16;
                let params = self.checked.functions[index as usize].params.clone();
                let base = self.reserve(arity)?;
                let writes = self.call_arguments(arguments, &params, base)?;
                self.emit(Op::Call, dst, u16::from(base), index as u32);
                for place in writes {
                    self.flush_component_place(&place);
                }
            }
            Symbol::Host(index) => {
                let arity = u8::try_from(arguments.len()).map_err(|_| {
                    self.error("a call passes more arguments than the machine holds")
                })?;
                let params = self.checked.host_params[index as usize].clone();
                let base = self.reserve(arguments.len() as u16)?;
                let writes = self.call_arguments(arguments, &params, base)?;
                self.emit(Op::CallHost, dst, pair(base, arity), u32::from(index));
                for place in writes {
                    self.flush_component_place(&place);
                }
            }
            Symbol::Intrinsic(intrinsic) => self.intrinsic(intrinsic, arguments, dst)?,
            _ => panic!("the compiler calls a symbol that calls nothing"),
        }
        Ok(())
    }

    fn intrinsic(
        &mut self,
        intrinsic: Intrinsic,
        arguments: &[Expr],
        dst: u8,
    ) -> Result<(), Diagnostic> {
        match intrinsic {
            Intrinsic::Spawn => {
                self.emit(Op::Spawn, dst, 0, 0);
            }
            Intrinsic::Despawn => {
                let entity = self.temp()?;
                self.expr(&arguments[0], entity)?;
                self.emit(Op::Despawn, 0, u16::from(entity), 0);
            }
            Intrinsic::Add => {
                let entity = self.temp()?;
                self.expr(&arguments[0], entity)?;
                let Symbol::Component(component) = self.checked.info(&arguments[1]).symbol else {
                    panic!("the compiler adds a component that holds no type");
                };
                let ExprKind::Construct { fields, .. } = &arguments[1].kind else {
                    panic!("the compiler adds a component that holds no fields");
                };
                let definition = self
                    .checked
                    .fields(component)
                    .iter()
                    .map(|field| (field.name.clone(), field.ty.clone(), field.default.clone()))
                    .collect::<Vec<_>>();
                let base = self.reserve(definition.len() as u16)?;
                for (position, (name, ty, default)) in definition.iter().enumerate() {
                    let target = base + position as u8;
                    match fields.iter().find(|(field, _)| field.name == *name) {
                        Some((_, value)) => self.expr_as(value, target, ty)?,
                        None => {
                            let value = default
                                .clone()
                                .expect("the checker fills a field that stands omitted");
                            self.load(value, target);
                        }
                    }
                }
                self.emit(
                    Op::AddComponent,
                    base,
                    u16::from(entity),
                    fielded(component, 0),
                );
            }
            Intrinsic::Remove => {
                let entity = self.temp()?;
                self.expr(&arguments[0], entity)?;
                let Symbol::Component(component) = self.checked.info(&arguments[1]).symbol else {
                    panic!("the compiler removes a component that holds no type");
                };
                self.emit(
                    Op::RemoveComponent,
                    0,
                    u16::from(entity),
                    fielded(component, 0),
                );
            }
            Intrinsic::Has => {
                let entity = self.temp()?;
                self.expr(&arguments[0], entity)?;
                let Symbol::Component(component) = self.checked.info(&arguments[1]).symbol else {
                    panic!("the compiler asks for a component that holds no type");
                };
                self.emit(Op::Has, dst, u16::from(entity), fielded(component, 0));
            }
            Intrinsic::Vector => {
                let base = self.reserve(3)?;
                for (position, argument) in arguments.iter().enumerate() {
                    self.expr(argument, base + position as u8)?;
                }
                self.emit(Op::MakeVector, dst, u16::from(base), 0);
            }
            Intrinsic::Length => {
                let checked = self.checked.info(&arguments[0]).ty;
                let source = self.temp()?;
                self.expr(&arguments[0], source)?;
                let instruction = match checked {
                    Type::List(_) => Op::ListLength,
                    Type::TEXT => Op::TextLength,
                    _ => Op::LengthVector,
                };
                self.emit(instruction, dst, u16::from(source), 0);
            }
            Intrinsic::Push => {
                let Type::List(element) = self.checked.info(&arguments[0]).ty else {
                    panic!("the compiler pushes into a non-list");
                };
                if let Some(place) = self.lower_component_place(&arguments[0])? {
                    let list = self.read_component_place(&place)?;
                    let value = self.temp()?;
                    self.expr_as(&arguments[1], value, &element)?;
                    self.emit(Op::ListPush, list, u16::from(value), 0);
                    self.flush_component_place(&place);
                } else {
                    let list = self.reference(&arguments[0])?;
                    let value = self.temp()?;
                    self.expr_as(&arguments[1], value, &element)?;
                    self.emit(Op::ListPush, list, u16::from(value), 0);
                }
            }
            Intrinsic::Unwrap => {
                let source = self.temp()?;
                self.expr(&arguments[0], source)?;
                self.emit(Op::UnwrapOptional, dst, u16::from(source), 0);
            }
            Intrinsic::Int => {
                let source = self.temp()?;
                self.expr(&arguments[0], source)?;
                self.emit(Op::FloatToInt, dst, u16::from(source), 0);
            }
            Intrinsic::Float => {
                let source = self.temp()?;
                self.expr(&arguments[0], source)?;
                self.emit(Op::IntToFloat, dst, u16::from(source), 0);
            }
            Intrinsic::Text => {
                let source = self.temp()?;
                self.expr(&arguments[0], source)?;
                self.emit(Op::ToText, dst, u16::from(source), 0);
            }
            Intrinsic::SquareRoot
            | Intrinsic::Sine
            | Intrinsic::Cosine
            | Intrinsic::Floor
            | Intrinsic::Absolute => {
                let source = self.temp()?;
                self.expr(&arguments[0], source)?;
                let instruction = match intrinsic {
                    Intrinsic::SquareRoot => Op::SquareRoot,
                    Intrinsic::Sine => Op::Sine,
                    Intrinsic::Cosine => Op::Cosine,
                    Intrinsic::Floor => Op::Floor,
                    _ => Op::Absolute,
                };
                self.emit(instruction, dst, u16::from(source), 0);
            }
            Intrinsic::Minimum | Intrinsic::Maximum => {
                let left = self.temp()?;
                self.expr(&arguments[0], left)?;
                let right = self.temp()?;
                self.expr(&arguments[1], right)?;
                let instruction = if intrinsic == Intrinsic::Minimum {
                    Op::Minimum
                } else {
                    Op::Maximum
                };
                self.emit(instruction, dst, pair(left, right), 0);
            }
            Intrinsic::Normalize => {
                let source = self.temp()?;
                self.expr(&arguments[0], source)?;
                self.emit(Op::NormalizeVector, dst, u16::from(source), 0);
            }
            Intrinsic::Dot => {
                let left = self.temp()?;
                self.expr(&arguments[0], left)?;
                let right = self.temp()?;
                self.expr(&arguments[1], right)?;
                self.emit(Op::DotVector, dst, pair(left, right), 0);
            }
            Intrinsic::Emit => {
                let ExprKind::Call {
                    callee,
                    arguments: event_arguments,
                } = &arguments[0].kind
                else {
                    panic!("the compiler emits the event call the checker names");
                };
                let arity = u8::try_from(event_arguments.len()).map_err(|_| {
                    self.error("an event passes more arguments than the machine holds")
                })?;
                let base = self.reserve(event_arguments.len() as u16)?;
                for (position, argument) in event_arguments.iter().enumerate() {
                    self.expr(argument, base + position as u8)?;
                }
                let name = (self.constants.len()) as u32;
                self.constants
                    .push(Constant::Text(std::sync::Arc::from(callee.name.as_str())));
                self.emit(Op::EmitEvent, 0, pair(base, arity), name);
            }
        }
        Ok(())
    }
}
