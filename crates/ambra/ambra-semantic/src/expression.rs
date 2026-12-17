use crate::Type;
use crate::check::{Body, Checker, Local};
use crate::symbol::{ExprInfo, Intrinsic, Symbol};
use ambra_bytecode::{Access, Kind};
use ambra_syntax::{BinaryOp, Diagnostic, Expr, ExprKind, Ident, Span, UnaryOp};

impl Checker<'_> {
    pub(crate) fn symbol(&self, expr: &Expr) -> Symbol {
        self.info(expr).symbol
    }

    pub(crate) fn place_access(&self, expr: &Expr) -> Option<Access> {
        match &expr.kind {
            ExprKind::Field { base, .. } => match self.symbol(expr) {
                Symbol::Field { .. } => match self.symbol(base) {
                    Symbol::Local(slot) => match self.locals.get(slot as usize) {
                        Some(Local::Component { access, .. }) => Some(*access),
                        _ => None,
                    },
                    _ => None,
                },
                Symbol::StructField { .. } => self.place_access(base),
                _ => None,
            },
            ExprKind::Index { base, .. } => self.place_access(base),
            ExprKind::Call { arguments, .. }
                if matches!(self.symbol(expr), Symbol::Intrinsic(Intrinsic::Unwrap))
                    && arguments.len() == 1 =>
            {
                self.place_access(&arguments[0])
            }
            _ => None,
        }
    }

    fn info(&self, expr: &Expr) -> ExprInfo {
        self.infos.get(&expr.id).cloned().unwrap_or_else(|| {
            panic!(
                "the checker holds the expression at source {}",
                expr.span.start,
            )
        })
    }

    pub(crate) fn expr(&mut self, expr: &Expr, expected: Option<Type>) -> Result<Type, Diagnostic> {
        let (ty, symbol) = match &expr.kind {
            ExprKind::Int(_) => (Type::INT, Symbol::None),
            ExprKind::Float(_) => (Type::FLOAT, Symbol::None),
            ExprKind::Bool(_) => (Type::BOOL, Symbol::None),
            ExprKind::Text(_) => (Type::TEXT, Symbol::None),
            ExprKind::NoneLiteral => self.none_value(expected, expr.span)?,
            ExprKind::Name(name) => self.name(name)?,
            ExprKind::SelfEntity => self.self_entity(expr.span)?,
            ExprKind::Field { base, name } => self.field(base, name)?,
            ExprKind::Index { base, index } => self.index(base, index)?,
            ExprKind::Call { callee, arguments } => self.call(callee, arguments, expr.span)?,
            ExprKind::Unary { op, operand } => self.unary(*op, operand)?,
            ExprKind::Binary { op, lhs, rhs } => self.binary(*op, lhs, rhs)?,
            ExprKind::List(items) => self.list(items, expected, expr.span)?,
            ExprKind::Construct { name, fields } => {
                self.construct_value(name, fields, expr.span)?
            }
        };
        self.infos.insert(
            expr.id,
            ExprInfo {
                ty: ty.clone(),
                symbol,
            },
        );
        Ok(ty)
    }

    pub(crate) fn expect_assignable(
        &mut self,
        expr: &Expr,
        expected: &Type,
    ) -> Result<Type, Diagnostic> {
        let checked = self.expr(expr, Some(expected.clone()))?;
        if !self.assignable(expected, &checked) {
            return Err(self.mismatch(expr.span, expected, &checked));
        }
        Ok(checked)
    }

    fn none_value(&self, expected: Option<Type>, span: Span) -> Result<(Type, Symbol), Diagnostic> {
        match expected {
            Some(ty @ Type::Optional(_)) => Ok((ty, Symbol::None)),
            Some(other) => Err(self.error(
                span,
                format!("none stands where {} belongs", self.describe(&other)),
            )),
            None => Err(self.error(span, "none names its optional type")),
        }
    }

    fn name(&mut self, name: &Ident) -> Result<(Type, Symbol), Diagnostic> {
        if let Some(slot) = self.lookup(&name.name) {
            return Ok((self.local_type(slot), Symbol::Local(slot)));
        }
        if let Some(global) = self.global_index.get(&name.name).copied() {
            return Ok((
                self.globals[global as usize].ty.clone(),
                Symbol::Global(global),
            ));
        }
        if self.component_index.contains_key(&name.name) {
            return Err(self.error(
                name.span,
                format!("the component {} is no value", name.name),
            ));
        }
        if self.struct_index.contains_key(&name.name) || self.enum_index.contains_key(&name.name) {
            return Err(self.error(name.span, format!("the type {} is no value", name.name)));
        }
        if self.function_index.contains_key(&name.name) {
            return Err(self.error(name.span, format!("the function {} is called", name.name)));
        }
        if self.host_index.contains_key(&name.name) {
            return Err(self.error(
                name.span,
                format!("the host function {} is called", name.name),
            ));
        }
        if let Some(intrinsic) = Intrinsic::named(&name.name) {
            return Err(self.error(
                name.span,
                format!("the intrinsic {} is called", intrinsic.name()),
            ));
        }
        Err(self.error(name.span, format!("the source holds no {}", name.name)))
    }

    fn self_entity(&self, span: Span) -> Result<(Type, Symbol), Diagnostic> {
        match self.body {
            Body::System { entity: true } => Ok((Type::ENTITY, Symbol::Local(0))),
            _ => Err(self.error(span, "self stands outside the entity a system walks")),
        }
    }

    fn field(&mut self, base: &Expr, name: &Ident) -> Result<(Type, Symbol), Diagnostic> {
        if let ExprKind::Name(ident) = &base.kind
            && self.lookup(&ident.name).is_none()
            && !self.global_index.contains_key(&ident.name)
            && let Some(enumeration) = self.enum_index.get(&ident.name).copied()
        {
            let held = &self.enums[enumeration as usize];
            let variant = held
                .variants
                .iter()
                .position(|held| held == &name.name)
                .ok_or_else(|| {
                    self.error(
                        name.span,
                        format!("the enum {} holds no variant {}", held.name, name.name),
                    )
                })?;
            return Ok((
                Type::Enum(enumeration),
                Symbol::EnumVariant {
                    enumeration,
                    variant: variant as u16,
                },
            ));
        }
        let ty = self.expr(base, None)?;
        if ty == Type::VECTOR {
            return match name.name.as_str() {
                "x" => Ok((Type::FLOAT, Symbol::VectorComponent(0))),
                "y" => Ok((Type::FLOAT, Symbol::VectorComponent(1))),
                "z" => Ok((Type::FLOAT, Symbol::VectorComponent(2))),
                _ => Err(self.error(name.span, format!("a vec3 holds no field {}", name.name))),
            };
        }
        match ty {
            Type::Component(component) => {
                let field = self.components[component as usize]
                    .fields
                    .iter()
                    .position(|held| held.name == name.name)
                    .ok_or_else(|| {
                        self.error(
                            name.span,
                            format!(
                                "the component {} holds no field {}",
                                self.components[component as usize].name, name.name,
                            ),
                        )
                    })?;
                let ty = self.components[component as usize].fields[field].ty.clone();
                Ok((
                    ty,
                    Symbol::Field {
                        component,
                        field: field as u16,
                    },
                ))
            }
            Type::Struct(structure) => {
                let field = self.structs[structure as usize]
                    .fields
                    .iter()
                    .position(|held| held.name == name.name)
                    .ok_or_else(|| {
                        self.error(
                            name.span,
                            format!(
                                "the struct {} holds no field {}",
                                self.structs[structure as usize].name, name.name,
                            ),
                        )
                    })?;
                let ty = self.structs[structure as usize].fields[field].ty.clone();
                Ok((
                    ty,
                    Symbol::StructField {
                        structure,
                        field: field as u16,
                    },
                ))
            }
            other => Err(self.error(
                name.span,
                format!("{} holds no field {}", self.describe(&other), name.name),
            )),
        }
    }

    fn index(&mut self, base: &Expr, index: &Expr) -> Result<(Type, Symbol), Diagnostic> {
        let ty = self.expr(base, None)?;
        let Type::List(element) = ty else {
            return Err(self.error(base.span, format!("{} holds no item", self.describe(&ty))));
        };
        let checked = self.expr(index, Some(Type::INT))?;
        if checked != Type::INT {
            return Err(self.mismatch(index.span, &Type::INT, &checked));
        }
        Ok((*element, Symbol::None))
    }

    fn list(
        &mut self,
        items: &[Expr],
        expected: Option<Type>,
        span: Span,
    ) -> Result<(Type, Symbol), Diagnostic> {
        let mut expected = expected;
        while let Some(Type::Optional(inner)) = expected {
            expected = Some(*inner);
        }
        let mut element = match expected {
            Some(Type::List(element)) => Some(*element),
            _ => None,
        };
        if items.is_empty() {
            let Some(element) = element else {
                return Err(self.error(span, "an empty list names its element type"));
            };
            return Ok((Type::List(Box::new(element)), Symbol::None));
        }
        for item in items {
            let checked = self.expr(item, element.clone())?;
            match &element {
                Some(expected) => {
                    if !self.assignable(expected, &checked) {
                        return match (expected, &checked) {
                            (Type::Value(left), Type::Value(right)) => Err(self.error(
                                item.span,
                                format!("the list holds {} and {}", left.name(), right.name()),
                            )),
                            _ => Err(self.mismatch(item.span, expected, &checked)),
                        };
                    }
                }
                None => element = Some(checked),
            }
        }
        Ok((
            Type::List(Box::new(element.expect("a list holds an element"))),
            Symbol::None,
        ))
    }

    fn construct_value(
        &mut self,
        name: &Ident,
        fields: &[(Ident, Expr)],
        span: Span,
    ) -> Result<(Type, Symbol), Diagnostic> {
        if self.component_index.contains_key(&name.name) {
            return Err(self.error(
                name.span,
                format!("the component {} is built by add", name.name),
            ));
        }
        let Some(structure) = self.struct_index.get(&name.name).copied() else {
            return Err(self.error(
                name.span,
                format!("the source holds no struct {}", name.name),
            ));
        };
        let definition = self.structs[structure as usize]
            .fields
            .iter()
            .map(|field| {
                (
                    field.name.clone(),
                    field.ty.clone(),
                    field.default.is_some(),
                )
            })
            .collect::<Vec<_>>();
        let mut seen = vec![false; definition.len()];
        for (field_name, value) in fields {
            let Some(index) = definition.iter().position(|held| held.0 == field_name.name) else {
                return Err(self.error(
                    field_name.span,
                    format!(
                        "the struct {} holds no field {}",
                        name.name, field_name.name
                    ),
                ));
            };
            if std::mem::replace(&mut seen[index], true) {
                return Err(self.error(
                    field_name.span,
                    format!("the field {} stands twice", field_name.name),
                ));
            }
            self.expect_assignable(value, &definition[index].1)?;
        }
        for (index, (field, _, defaulted)) in definition.iter().enumerate() {
            if !seen[index] && !defaulted {
                return Err(self.error(
                    span,
                    format!("the struct {} builds no field {field}", name.name),
                ));
            }
        }
        Ok((Type::Struct(structure), Symbol::Struct(structure)))
    }

    fn unary(&mut self, op: UnaryOp, operand: &Expr) -> Result<(Type, Symbol), Diagnostic> {
        match op {
            UnaryOp::Not => {
                self.expect_assignable(operand, &Type::BOOL)?;
                Ok((Type::BOOL, Symbol::None))
            }
            UnaryOp::Negate => {
                let checked = self.expr(operand, None)?;
                match checked {
                    Type::Value(Kind::Int | Kind::Float | Kind::Vector) => {
                        Ok((checked, Symbol::None))
                    }
                    other => Err(self.error(
                        operand.span,
                        format!("{} takes no minus", self.describe(&other)),
                    )),
                }
            }
        }
    }

    fn binary(
        &mut self,
        op: BinaryOp,
        lhs: &Expr,
        rhs: &Expr,
    ) -> Result<(Type, Symbol), Diagnostic> {
        let (left, right) = if matches!(lhs.kind, ExprKind::NoneLiteral)
            && !matches!(rhs.kind, ExprKind::NoneLiteral)
        {
            let right = self.expr(rhs, None)?;
            let left = self.expr(lhs, Some(right.clone()))?;
            (left, right)
        } else {
            let left = self.expr(lhs, None)?;
            let right = self.expr(rhs, Some(left.clone()))?;
            (left, right)
        };
        let ty = self.binary_type(op, &left, &right, lhs.span)?;
        Ok((ty, Symbol::None))
    }

    fn supports_equality(&self, ty: &Type) -> bool {
        match ty {
            Type::Value(_) | Type::Enum(_) => true,
            Type::Optional(inner) => self.supports_equality(inner),
            _ => false,
        }
    }

    pub(crate) fn binary_type(
        &self,
        op: BinaryOp,
        left: &Type,
        right: &Type,
        span: Span,
    ) -> Result<Type, Diagnostic> {
        use Kind::{Bool, Entity, Float, Int, Text, Vector};
        let both = |kind: Kind| {
            if left == &Type::Value(kind) && right == &Type::Value(kind) {
                Ok(Type::Value(kind))
            } else {
                Err(self.operands(op, left, right, span))
            }
        };
        match op {
            BinaryOp::And | BinaryOp::Or => {
                if left == &Type::BOOL && right == &Type::BOOL {
                    Ok(Type::BOOL)
                } else {
                    Err(self.operands(op, left, right, span))
                }
            }
            BinaryOp::Equal | BinaryOp::NotEqual => {
                if left != right {
                    return Err(self.mismatch(span, left, right));
                }
                match left {
                    Type::Value(Bool | Int | Float | Text | Vector | Entity) | Type::Enum(_) => {
                        Ok(Type::BOOL)
                    }
                    Type::Optional(_) if self.supports_equality(left) => Ok(Type::BOOL),
                    other => Err(self.error(
                        span,
                        format!("{} compares equal to nothing", self.describe(other)),
                    )),
                }
            }
            BinaryOp::Less | BinaryOp::LessEqual | BinaryOp::Greater | BinaryOp::GreaterEqual => {
                match (left, right) {
                    (Type::Value(Int), Type::Value(Int)) => Ok(Type::BOOL),
                    (Type::Value(Float), Type::Value(Float)) => Ok(Type::BOOL),
                    _ => Err(self.operands(op, left, right, span)),
                }
            }
            BinaryOp::Add => match (left, right) {
                (Type::Value(Int), Type::Value(Int)) => Ok(Type::Value(Int)),
                (Type::Value(Float), Type::Value(Float)) => Ok(Type::Value(Float)),
                (Type::Value(Text), Type::Value(Text)) => Ok(Type::Value(Text)),
                (Type::Value(Vector), Type::Value(Vector)) => Ok(Type::Value(Vector)),
                _ => Err(self.operands(op, left, right, span)),
            },
            BinaryOp::Subtract => match (left, right) {
                (Type::Value(Int), Type::Value(Int)) => Ok(Type::Value(Int)),
                (Type::Value(Float), Type::Value(Float)) => Ok(Type::Value(Float)),
                (Type::Value(Vector), Type::Value(Vector)) => Ok(Type::Value(Vector)),
                _ => Err(self.operands(op, left, right, span)),
            },
            BinaryOp::Multiply => match (left, right) {
                (Type::Value(Int), Type::Value(Int)) => Ok(Type::Value(Int)),
                (Type::Value(Float), Type::Value(Float)) => Ok(Type::Value(Float)),
                (Type::Value(Vector), Type::Value(Float))
                | (Type::Value(Float), Type::Value(Vector)) => Ok(Type::Value(Vector)),
                _ => Err(self.operands(op, left, right, span)),
            },
            BinaryOp::Divide => match (left, right) {
                (Type::Value(Int), Type::Value(Int)) => Ok(Type::Value(Int)),
                (Type::Value(Float), Type::Value(Float)) => Ok(Type::Value(Float)),
                (Type::Value(Vector), Type::Value(Float)) => Ok(Type::Value(Vector)),
                _ => Err(self.operands(op, left, right, span)),
            },
            BinaryOp::Remainder => {
                if left != right {
                    return Err(self.mismatch(span, left, right));
                }
                both(Int).or_else(|_| both(Float))
            }
        }
    }

    fn operands(&self, op: BinaryOp, left: &Type, right: &Type, span: Span) -> Diagnostic {
        self.error(
            span,
            format!(
                "{} and {} hold no {}",
                self.describe(left),
                self.describe(right),
                op.text(),
            ),
        )
    }

    fn call(
        &mut self,
        callee: &Ident,
        arguments: &[Expr],
        span: Span,
    ) -> Result<(Type, Symbol), Diagnostic> {
        if let Some(intrinsic) = Intrinsic::named(&callee.name) {
            return self.intrinsic(intrinsic, arguments, span);
        }
        if let Some(index) = self.host_index.get(&callee.name).copied() {
            let host = &self.hosts[index as usize];
            let params = host.params.clone();
            let result = host.result.clone();
            self.argument_count(callee, arguments, params.len())?;
            for (argument, param) in arguments.iter().zip(&params) {
                self.expect_assignable(argument, param)?;
            }
            return Ok((result, Symbol::Host(index)));
        }
        if let Some(index) = self.function_index.get(&callee.name).copied() {
            let signature = &self.signatures[index as usize];
            let params = signature.params.clone();
            let access = signature.access.clone();
            let result = signature.result.clone();
            self.argument_count(callee, arguments, params.len())?;
            for (position, argument) in arguments.iter().enumerate() {
                let param = &params[position];
                match param {
                    Type::Component(component) => {
                        let required =
                            access[position].expect("a component parameter names its access");
                        self.component_argument(argument, *component, required)?;
                    }
                    other => {
                        self.expect_assignable(argument, other)?;
                    }
                }
            }
            return Ok((result, Symbol::Function(index)));
        }
        Err(self.error(
            callee.span,
            format!("the source holds no function {}", callee.name),
        ))
    }

    fn argument_count(
        &self,
        callee: &Ident,
        arguments: &[Expr],
        expected: usize,
    ) -> Result<(), Diagnostic> {
        if arguments.len() == expected {
            return Ok(());
        }
        Err(self.error(
            callee.span,
            format!(
                "{} takes {} and {} stand here",
                callee.name,
                count(expected),
                count(arguments.len()),
            ),
        ))
    }

    fn component_argument(
        &mut self,
        argument: &Expr,
        component: u16,
        required: Access,
    ) -> Result<(), Diagnostic> {
        let checked = self.expr(argument, Some(Type::Component(component)))?;
        if checked != Type::Component(component) {
            return Err(self.mismatch(argument.span, &Type::Component(component), &checked));
        }
        let symbol = self.symbol(argument);
        let Symbol::Local(slot) = symbol else {
            return Err(self.error(argument.span, "a component passes out of a parameter"));
        };
        let Local::Component { access, .. } = self.locals[slot as usize] else {
            return Err(self.error(argument.span, "the value holds no component"));
        };
        if required == Access::Write && access == Access::Read {
            return Err(self.error(
                argument.span,
                format!(
                    "the {} component is read and written where it passes",
                    self.components[component as usize].name,
                ),
            ));
        }
        Ok(())
    }
}

fn count(count: usize) -> String {
    if count == 1 {
        String::from("one argument")
    } else {
        format!("{count} arguments")
    }
}
