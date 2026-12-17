use ambra_bytecode::{Constant, Function, Instruction, Op, fielded, pair};
use ambra_semantic::{Checked, Intrinsic, StmtInfo, Symbol, Type};
use ambra_syntax::{
    AssignOp, BinaryOp, Block, Diagnostic, Expr, ExprKind, Sources, Span, Statement, StatementKind,
};

pub(crate) struct FunctionSpec<'a> {
    pub(crate) name: String,
    pub(crate) locals: u16,
    pub(crate) result: Type,
    pub(crate) system: bool,
    pub(crate) span: Span,
    pub(crate) body: &'a Block,
}

pub(crate) struct FunctionBuilder<'a> {
    pub(crate) checked: &'a Checked,
    pub(crate) constants: &'a mut Vec<Constant>,
    pub(crate) code: Vec<Instruction>,
    pub(crate) next: u16,
    pub(crate) registers: u16,
    sources: &'a Sources,
    name: String,
    span: Span,
    result: Type,
    system: bool,
    loops: Vec<Loop>,
    ends: Vec<usize>,
}

struct Loop {
    breaks: Vec<usize>,
    continues: Vec<usize>,
}

enum RawStep<'a> {
    Struct(u16),
    Index(&'a Expr),
    Unwrap,
}

pub(crate) enum PlaceStep {
    Struct(u16),
    Index(u8),
    Unwrap,
}

pub(crate) struct ComponentPlace {
    pub(crate) row: u8,
    pub(crate) component: u16,
    pub(crate) field: u16,
    pub(crate) root: u8,
    pub(crate) steps: Vec<PlaceStep>,
}

pub(crate) fn aliasable(ty: &Type) -> bool {
    match ty {
        Type::List(_) | Type::Struct(_) => true,
        Type::Optional(inner) => aliasable(inner),
        _ => false,
    }
}

impl<'a> FunctionBuilder<'a> {
    pub(crate) fn new(
        checked: &'a Checked,
        constants: &'a mut Vec<Constant>,
        sources: &'a Sources,
        spec: FunctionSpec<'_>,
    ) -> Self {
        Self {
            checked,
            constants,
            sources,
            code: Vec::new(),
            next: spec.locals,
            registers: spec.locals,
            name: spec.name,
            span: spec.span,
            result: spec.result,
            system: spec.system,
            loops: Vec::new(),
            ends: Vec::new(),
        }
    }

    pub(crate) fn coerce(&mut self, dst: u8, from: &Type, to: &Type) {
        if from == to {
            return;
        }
        if let Type::Optional(inner) = to {
            self.coerce(dst, from, inner);
            self.emit(Op::WrapOptional, dst, u16::from(dst), 0);
            return;
        }
        panic!("the compiler coerces {from:?} into {to:?}");
    }

    pub(crate) fn expr_as(
        &mut self,
        expr: &Expr,
        dst: u8,
        expected: &Type,
    ) -> Result<(), Diagnostic> {
        self.expr(expr, dst)?;
        let from = self.checked.info(expr).ty.clone();
        self.coerce(dst, &from, expected);
        Ok(())
    }

    pub(crate) fn body(mut self, block: &Block) -> Result<Function, Diagnostic> {
        self.block(block)?;
        let end = self.code.len();
        let ends = std::mem::take(&mut self.ends);
        for jump in ends {
            self.patch_to(jump, end);
        }
        self.emit(Op::ReturnUnit, 0, 0, 0);
        Ok(Function {
            name: self.name,
            registers: self.registers,
            code: self.code,
        })
    }

    pub(crate) fn block(&mut self, block: &Block) -> Result<(), Diagnostic> {
        for statement in &block.statements {
            self.statement(statement)?;
        }
        Ok(())
    }

    fn statement(&mut self, statement: &Statement) -> Result<(), Diagnostic> {
        let entry = self.next;
        match &statement.kind {
            StatementKind::Let { value, .. } => {
                let StmtInfo::Let { slot, ty } = self.checked.statement(statement) else {
                    panic!("the compiler declares a let without a slot");
                };
                self.expr_as(value, slot, &ty)?;
            }
            StatementKind::Set { target, op, value } => self.set(target, *op, value)?,
            StatementKind::If {
                condition,
                then,
                otherwise,
            } => {
                let register = self.temp()?;
                self.expr(condition, register)?;
                let otherwise_jump = self.emit(Op::JumpIfFalse, 0, u16::from(register), 0);
                self.next = entry;
                self.block(then)?;
                let end_jump = otherwise.as_ref().map(|_| self.emit(Op::Jump, 0, 0, 0));
                self.patch(otherwise_jump);
                if let Some(otherwise) = otherwise {
                    self.block(otherwise)?;
                }
                if let Some(end_jump) = end_jump {
                    self.patch(end_jump);
                }
            }
            StatementKind::While { condition, body } => {
                let start = self.code.len();
                let register = self.temp()?;
                self.expr(condition, register)?;
                let out = self.emit(Op::JumpIfFalse, 0, u16::from(register), 0);
                self.next = entry;
                self.loops.push(Loop {
                    breaks: Vec::new(),
                    continues: Vec::new(),
                });
                self.block(body)?;
                let held = self.loops.pop().expect("a while holds its loop");
                self.emit(Op::Jump, 0, 0, start as u32);
                let end = self.code.len();
                self.patch_to(out, end);
                for jump in held.breaks {
                    self.patch_to(jump, end);
                }
                for jump in held.continues {
                    self.patch_to(jump, start);
                }
            }
            StatementKind::For { list, body, .. } => self.for_statement(statement, list, body)?,
            StatementKind::Return(value) => match value {
                Some(value) => {
                    let register = self.temp()?;
                    let result = self.result.clone();
                    self.expr_as(value, register, &result)?;
                    self.emit(Op::Return, 0, u16::from(register), 0);
                }
                None => {
                    self.emit(Op::ReturnUnit, 0, 0, 0);
                }
            },
            StatementKind::Break => self.break_control(),
            StatementKind::Continue => self.continue_control(),
            StatementKind::Call(expr) => {
                let register = self.temp()?;
                self.expr(expr, register)?;
            }
        }
        self.next = entry;
        Ok(())
    }

    fn for_statement(
        &mut self,
        statement: &Statement,
        list: &Expr,
        body: &Block,
    ) -> Result<(), Diagnostic> {
        let StmtInfo::For {
            binder,
            list: list_slot,
            index,
        } = self.checked.statement(statement)
        else {
            panic!("the compiler walks a for without its slots");
        };
        let entry = self.next;
        let list_type = self.checked.info(list).ty.clone();
        self.expr_as(list, list_slot, &list_type)?;
        self.load(Constant::Int(0), index);
        let start = self.code.len();
        let length = self.temp()?;
        self.emit(Op::ListLength, length, u16::from(list_slot), 0);
        let condition = self.temp()?;
        self.emit(Op::LessInt, condition, pair(index, length), 0);
        let out = self.emit(Op::JumpIfFalse, 0, u16::from(condition), 0);
        self.next = entry;
        self.emit(Op::ListGet, binder, pair(list_slot, index), 0);
        self.loops.push(Loop {
            breaks: Vec::new(),
            continues: Vec::new(),
        });
        self.block(body)?;
        let held = self.loops.pop().expect("a for holds its loop");
        let step = self.code.len();
        let one = self.temp()?;
        self.load(Constant::Int(1), one);
        self.emit(Op::AddInt, index, pair(index, one), 0);
        self.emit(Op::Jump, 0, 0, start as u32);
        let end = self.code.len();
        self.patch_to(out, end);
        for jump in held.breaks {
            self.patch_to(jump, end);
        }
        for jump in held.continues {
            self.patch_to(jump, step);
        }
        self.next = entry;
        Ok(())
    }

    fn set(&mut self, target: &Expr, op: AssignOp, value: &Expr) -> Result<(), Diagnostic> {
        let symbol = self.checked.info(target).symbol;
        let ty = self.checked.info(target).ty;
        if let Some(place) = self.lower_component_place(target)? {
            match op.binary() {
                None => {
                    let register = self.temp()?;
                    self.expr_as(value, register, &ty)?;
                    self.write_component_place(&place, register)?;
                }
                Some(binary) => {
                    let current = self.read_component_place(&place)?;
                    let right = self.temp()?;
                    self.expr(value, right)?;
                    let (instruction, swap) = operation(binary, ty, self.checked.info(value).ty);
                    self.emit(instruction, current, operands(swap, current, right), 0);
                    self.write_component_place(&place, current)?;
                }
            }
            return Ok(());
        }
        match (&target.kind, symbol) {
            (ExprKind::Name(_) | ExprKind::SelfEntity, Symbol::Local(slot)) => {
                let Some(binary) = op.binary() else {
                    self.expr_as(value, slot, &ty)?;
                    return Ok(());
                };
                let right = self.temp()?;
                self.expr(value, right)?;
                let (instruction, swap) = operation(binary, ty, self.checked.info(value).ty);
                self.emit(instruction, slot, operands(swap, slot, right), 0);
            }
            (ExprKind::Name(_), Symbol::Global(global)) => {
                let Some(binary) = op.binary() else {
                    let register = self.temp()?;
                    self.expr_as(value, register, &ty)?;
                    self.emit(Op::StoreGlobal, 0, u16::from(register), u32::from(global));
                    return Ok(());
                };
                let current = self.temp()?;
                self.emit(Op::LoadGlobal, current, 0, u32::from(global));
                let right = self.temp()?;
                self.expr(value, right)?;
                let (instruction, swap) = operation(binary, ty, self.checked.info(value).ty);
                self.emit(instruction, current, operands(swap, current, right), 0);
                self.emit(Op::StoreGlobal, 0, u16::from(current), u32::from(global));
            }
            (ExprKind::Field { base, .. }, Symbol::Field { component, field }) => {
                let at = self.reference(base)?;
                let Some(binary) = op.binary() else {
                    let register = self.temp()?;
                    self.expr_as(value, register, &ty)?;
                    self.emit(
                        Op::WriteField,
                        at,
                        u16::from(register),
                        fielded(component, field),
                    );
                    return Ok(());
                };
                let current = self.temp()?;
                self.emit(
                    Op::ReadField,
                    current,
                    u16::from(at),
                    fielded(component, field),
                );
                let right = self.temp()?;
                self.expr(value, right)?;
                let (instruction, swap) = operation(binary, ty, self.checked.info(value).ty);
                self.emit(instruction, current, operands(swap, current, right), 0);
                self.emit(
                    Op::WriteField,
                    at,
                    u16::from(current),
                    fielded(component, field),
                );
            }
            (ExprKind::Field { base, .. }, Symbol::StructField { field, .. }) => {
                let structure = self.reference(base)?;
                let Some(binary) = op.binary() else {
                    let register = self.temp()?;
                    self.expr_as(value, register, &ty)?;
                    self.emit(
                        Op::WriteStructField,
                        structure,
                        u16::from(register),
                        u32::from(field),
                    );
                    return Ok(());
                };
                let current = self.temp()?;
                self.emit(
                    Op::ReadStructField,
                    current,
                    u16::from(structure),
                    u32::from(field),
                );
                let right = self.temp()?;
                self.expr(value, right)?;
                let (instruction, swap) =
                    operation(binary, ty.clone(), self.checked.info(value).ty);
                self.emit(instruction, current, operands(swap, current, right), 0);
                self.emit(
                    Op::WriteStructField,
                    structure,
                    u16::from(current),
                    u32::from(field),
                );
            }
            (ExprKind::Index { base, index }, _) => {
                let list = self.reference(base)?;
                let at = self.temp()?;
                self.expr(index, at)?;
                let Some(binary) = op.binary() else {
                    let register = self.temp()?;
                    self.expr_as(value, register, &ty)?;
                    self.emit(Op::ListSet, list, pair(at, register), 0);
                    return Ok(());
                };
                let current = self.temp()?;
                self.emit(Op::ListGet, current, pair(list, at), 0);
                let right = self.temp()?;
                self.expr(value, right)?;
                let (instruction, swap) = operation(binary, ty, self.checked.info(value).ty);
                self.emit(instruction, current, operands(swap, current, right), 0);
                self.emit(Op::ListSet, list, pair(at, current), 0);
            }
            _ => panic!("the compiler sets a place that holds no value"),
        }
        Ok(())
    }

    fn raw_place<'b>(
        &self,
        expr: &'b Expr,
        steps: &mut Vec<RawStep<'b>>,
    ) -> Option<(&'b Expr, u16, u16)> {
        match &expr.kind {
            ExprKind::Field { base, .. } => match self.checked.info(expr).symbol {
                Symbol::Field { component, field } => Some((base, component, field)),
                Symbol::StructField { field, .. } => {
                    let root = self.raw_place(base, steps)?;
                    steps.push(RawStep::Struct(field));
                    Some(root)
                }
                _ => None,
            },
            ExprKind::Index { base, index } => {
                let root = self.raw_place(base, steps)?;
                steps.push(RawStep::Index(index));
                Some(root)
            }
            ExprKind::Call { arguments, .. }
                if matches!(
                    self.checked.info(expr).symbol,
                    Symbol::Intrinsic(Intrinsic::Unwrap)
                ) && arguments.len() == 1 =>
            {
                let root = self.raw_place(&arguments[0], steps)?;
                steps.push(RawStep::Unwrap);
                Some(root)
            }
            _ => None,
        }
    }

    pub(crate) fn lower_component_place(
        &mut self,
        expr: &Expr,
    ) -> Result<Option<ComponentPlace>, Diagnostic> {
        let mut raw = Vec::new();
        let Some((base, component, field)) = self.raw_place(expr, &mut raw) else {
            return Ok(None);
        };
        let row = self.reference(base)?;
        let root = self.temp()?;
        self.emit(
            Op::ReadField,
            root,
            u16::from(row),
            fielded(component, field),
        );
        let mut steps = Vec::with_capacity(raw.len());
        for step in raw {
            match step {
                RawStep::Struct(field) => steps.push(PlaceStep::Struct(field)),
                RawStep::Index(index) => {
                    let register = self.temp()?;
                    self.expr(index, register)?;
                    steps.push(PlaceStep::Index(register));
                }
                RawStep::Unwrap => steps.push(PlaceStep::Unwrap),
            }
        }
        Ok(Some(ComponentPlace {
            row,
            component,
            field,
            root,
            steps,
        }))
    }

    pub(crate) fn read_component_place(
        &mut self,
        place: &ComponentPlace,
    ) -> Result<u8, Diagnostic> {
        let value = self.temp()?;
        self.read_component_place_into(place, value)?;
        Ok(value)
    }

    pub(crate) fn read_component_place_into(
        &mut self,
        place: &ComponentPlace,
        dst: u8,
    ) -> Result<(), Diagnostic> {
        if place.steps.is_empty() {
            if dst != place.root {
                self.emit(Op::Move, dst, u16::from(place.root), 0);
            }
            return Ok(());
        }
        let mut current = place.root;
        let last = place.steps.len() - 1;
        for (at, step) in place.steps.iter().enumerate() {
            let target = if at == last { dst } else { self.temp()? };
            match step {
                PlaceStep::Struct(field) => {
                    self.emit(
                        Op::ReadStructField,
                        target,
                        u16::from(current),
                        u32::from(*field),
                    );
                }
                PlaceStep::Index(register) => {
                    self.emit(Op::ListGet, target, pair(current, *register), 0);
                }
                PlaceStep::Unwrap => {
                    self.emit(Op::UnwrapOptional, target, u16::from(current), 0);
                }
            }
            current = target;
        }
        Ok(())
    }

    pub(crate) fn write_component_place(
        &mut self,
        place: &ComponentPlace,
        value: u8,
    ) -> Result<(), Diagnostic> {
        if place.steps.is_empty() {
            if place.root != value {
                self.emit(Op::Move, place.root, u16::from(value), 0);
            }
        } else {
            let mut current = place.root;
            let last = place.steps.len() - 1;
            for (at, step) in place.steps.iter().enumerate() {
                match (at == last, step) {
                    (true, PlaceStep::Struct(field)) => {
                        self.emit(
                            Op::WriteStructField,
                            current,
                            u16::from(value),
                            u32::from(*field),
                        );
                    }
                    (true, PlaceStep::Index(register)) => {
                        self.emit(Op::ListSet, current, pair(*register, value), 0);
                    }
                    (true, PlaceStep::Unwrap) => {
                        panic!("a component place writes through an unwrap");
                    }
                    (false, PlaceStep::Struct(field)) => {
                        let next = self.temp()?;
                        self.emit(
                            Op::ReadStructField,
                            next,
                            u16::from(current),
                            u32::from(*field),
                        );
                        current = next;
                    }
                    (false, PlaceStep::Index(register)) => {
                        let next = self.temp()?;
                        self.emit(Op::ListGet, next, pair(current, *register), 0);
                        current = next;
                    }
                    (false, PlaceStep::Unwrap) => {
                        let next = self.temp()?;
                        self.emit(Op::UnwrapOptional, next, u16::from(current), 0);
                        current = next;
                    }
                }
            }
        }
        self.flush_component_place(place);
        Ok(())
    }

    pub(crate) fn flush_component_place(&mut self, place: &ComponentPlace) {
        self.emit(
            Op::WriteField,
            place.row,
            u16::from(place.root),
            fielded(place.component, place.field),
        );
    }

    fn break_control(&mut self) {
        if self.loops.is_empty() {
            assert!(self.system, "the compiler breaks outside a system");
            self.emit(Op::Stop, 0, 0, 0);
            return;
        }
        let jump = self.emit(Op::Jump, 0, 0, 0);
        self.loops
            .last_mut()
            .expect("a loop holds its breaks")
            .breaks
            .push(jump);
    }

    fn continue_control(&mut self) {
        if self.loops.is_empty() {
            assert!(self.system, "the compiler continues outside a system");
            let jump = self.emit(Op::Jump, 0, 0, 0);
            self.ends.push(jump);
            return;
        }
        let jump = self.emit(Op::Jump, 0, 0, 0);
        self.loops
            .last_mut()
            .expect("a loop holds its continues")
            .continues
            .push(jump);
    }

    pub(crate) fn emit(&mut self, op: Op, a: u8, b: u16, imm: u32) -> usize {
        let at = self.code.len();
        self.code.push(Instruction::new(op, a, b, imm));
        at
    }

    pub(crate) fn patch(&mut self, at: usize) {
        let target = self.code.len();
        self.patch_to(at, target);
    }

    fn patch_to(&mut self, at: usize, target: usize) {
        self.code[at].imm = target as u32;
    }

    pub(crate) fn temp(&mut self) -> Result<u8, Diagnostic> {
        self.reserve(1)
    }

    pub(crate) fn reserve(&mut self, count: u16) -> Result<u8, Diagnostic> {
        if self.next + count > u16::from(u8::MAX) + 1 {
            return Err(self.error(format!(
                "the function {} holds more registers than the machine has",
                self.name
            )));
        }
        let base = self.next as u8;
        self.next += count;
        self.registers = self.registers.max(self.next);
        Ok(base)
    }

    pub(crate) fn load(&mut self, value: Constant, dst: u8) {
        self.constants.push(value);
        let index = (self.constants.len() - 1) as u32;
        self.emit(Op::LoadConstant, dst, 0, index);
    }

    pub(crate) fn error(&self, message: impl Into<String>) -> Diagnostic {
        self.sources.diagnostic(self.span, message)
    }
}

fn operands(swap: bool, left: u8, right: u8) -> u16 {
    if swap {
        ambra_bytecode::pair(right, left)
    } else {
        ambra_bytecode::pair(left, right)
    }
}

pub(crate) fn operation(
    op: BinaryOp,
    left: ambra_semantic::Type,
    right: ambra_semantic::Type,
) -> (Op, bool) {
    use ambra_bytecode::Kind;
    let kinds = (left.kind(), right.kind());
    match op {
        BinaryOp::Add => match kinds.0 {
            Some(Kind::Int) => (Op::AddInt, false),
            Some(Kind::Float) => (Op::AddFloat, false),
            Some(Kind::Text) => (Op::Concat, false),
            Some(Kind::Vector) => (Op::AddVector, false),
            _ => panic!("the compiler adds values that hold no sum"),
        },
        BinaryOp::Subtract => match kinds.0 {
            Some(Kind::Int) => (Op::SubtractInt, false),
            Some(Kind::Float) => (Op::SubtractFloat, false),
            Some(Kind::Vector) => (Op::SubtractVector, false),
            _ => panic!("the compiler subtracts values that hold no difference"),
        },
        BinaryOp::Multiply => match kinds {
            (Some(Kind::Vector), Some(Kind::Float)) => (Op::ScaleVector, false),
            (Some(Kind::Float), Some(Kind::Vector)) => (Op::ScaleVector, true),
            (Some(Kind::Int), _) => (Op::MultiplyInt, false),
            (Some(Kind::Float), _) => (Op::MultiplyFloat, false),
            _ => panic!("the compiler multiplies values that hold no product"),
        },
        BinaryOp::Divide => match kinds {
            (Some(Kind::Vector), _) => (Op::DivideVector, false),
            (Some(Kind::Int), _) => (Op::DivideInt, false),
            (Some(Kind::Float), _) => (Op::DivideFloat, false),
            _ => panic!("the compiler divides values that hold no quotient"),
        },
        BinaryOp::Remainder => match kinds.0 {
            Some(Kind::Int) => (Op::RemainderInt, false),
            _ => (Op::RemainderFloat, false),
        },
        BinaryOp::Equal | BinaryOp::NotEqual => {
            let equal = op == BinaryOp::Equal;
            if matches!(left, ambra_semantic::Type::Enum(_)) {
                let instruction = if equal {
                    Op::EqualEnum
                } else {
                    Op::NotEqualEnum
                };
                return (instruction, false);
            }
            if matches!(left, ambra_semantic::Type::Optional(_)) {
                let instruction = if equal {
                    Op::EqualOptional
                } else {
                    Op::NotEqualOptional
                };
                return (instruction, false);
            }
            let instruction = match kinds.0 {
                Some(Kind::Bool) => {
                    if equal {
                        Op::EqualBool
                    } else {
                        Op::NotEqualBool
                    }
                }
                Some(Kind::Int) => {
                    if equal {
                        Op::EqualInt
                    } else {
                        Op::NotEqualInt
                    }
                }
                Some(Kind::Float) => {
                    if equal {
                        Op::EqualFloat
                    } else {
                        Op::NotEqualFloat
                    }
                }
                Some(Kind::Text) => {
                    if equal {
                        Op::EqualText
                    } else {
                        Op::NotEqualText
                    }
                }
                Some(Kind::Vector) => {
                    if equal {
                        Op::EqualVector
                    } else {
                        Op::NotEqualVector
                    }
                }
                Some(Kind::Entity) => {
                    if equal {
                        Op::EqualEntity
                    } else {
                        Op::NotEqualEntity
                    }
                }
                _ => panic!("the compiler compares values that hold no equality"),
            };
            (instruction, false)
        }
        BinaryOp::Less | BinaryOp::LessEqual | BinaryOp::Greater | BinaryOp::GreaterEqual => {
            let order = match op {
                BinaryOp::Less => 0,
                BinaryOp::LessEqual => 1,
                BinaryOp::Greater => 2,
                _ => 3,
            };
            let instruction = match (kinds.0, order) {
                (Some(Kind::Int), 0) => Op::LessInt,
                (Some(Kind::Int), 1) => Op::LessEqualInt,
                (Some(Kind::Int), 2) => Op::GreaterInt,
                (Some(Kind::Int), _) => Op::GreaterEqualInt,
                (_, 0) => Op::LessFloat,
                (_, 1) => Op::LessEqualFloat,
                (_, 2) => Op::GreaterFloat,
                _ => Op::GreaterEqualFloat,
            };
            (instruction, false)
        }
        BinaryOp::And | BinaryOp::Or => {
            panic!("the compiler short circuits the logic it holds")
        }
    }
}
