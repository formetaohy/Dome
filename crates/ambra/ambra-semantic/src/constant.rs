use crate::Type;
use crate::check::Checker;
use ambra_bytecode::{Constant, Kind};
use ambra_syntax::{BinaryOp, Diagnostic, Expr, ExprKind, UnaryOp};
use dome_math::Vec3;
use std::sync::Arc;

impl Checker<'_> {
    pub(crate) fn constant(&self, expr: &Expr, expected: &Type) -> Result<Constant, Diagnostic> {
        if let Type::Optional(inner) = expected {
            if matches!(expr.kind, ExprKind::NoneLiteral) {
                return Ok(Constant::Optional(None));
            }
            return Ok(Constant::Optional(Some(Box::new(
                self.constant(expr, inner)?,
            ))));
        }
        match (&expr.kind, expected) {
            (ExprKind::Int(value), Type::Value(Kind::Int)) => Ok(Constant::Int(*value)),
            (ExprKind::Float(value), Type::Value(Kind::Float)) => Ok(Constant::Float(*value)),
            (ExprKind::Bool(value), Type::Value(Kind::Bool)) => Ok(Constant::Bool(*value)),
            (ExprKind::Text(value), Type::Value(Kind::Text)) => {
                Ok(Constant::Text(Arc::from(value.as_str())))
            }
            (
                ExprKind::Unary {
                    op: UnaryOp::Negate,
                    operand,
                },
                Type::Value(kind @ (Kind::Int | Kind::Float)),
            ) => Ok(match self.constant(operand, &Type::Value(*kind))? {
                Constant::Int(value) => Constant::Int(
                    value
                        .checked_neg()
                        .ok_or_else(|| self.error(expr.span, "the constant overflows"))?,
                ),
                Constant::Float(value) => Constant::Float(-value),
                _ => unreachable!("a negated constant holds a number"),
            }),
            (ExprKind::Binary { op, lhs, rhs }, Type::Value(_)) => {
                let left = self.constant(lhs, expected)?;
                let right = self.constant(rhs, expected)?;
                self.fold(*op, left, right, expr.span)
            }
            (ExprKind::List(items), Type::List(element)) => {
                let mut values = Vec::with_capacity(items.len());
                for item in items {
                    values.push(self.constant(item, element)?);
                }
                Ok(Constant::List(values))
            }
            (ExprKind::Call { callee, arguments }, Type::Value(Kind::Vector))
                if callee.name == "vec3" =>
            {
                if arguments.len() != 3 {
                    return Err(self.error(expr.span, "vec3 holds three numbers"));
                }
                let mut numbers = [0.0f32; 3];
                for (at, argument) in arguments.iter().enumerate() {
                    match self.constant(argument, &Type::FLOAT)? {
                        Constant::Float(value) => numbers[at] = value as f32,
                        _ => unreachable!("a vec3 constant holds numbers"),
                    }
                }
                Ok(Constant::Vector(Vec3::new(
                    numbers[0], numbers[1], numbers[2],
                )))
            }
            (ExprKind::Field { base, name }, Type::Enum(definition)) => {
                self.enum_constant(base, name, *definition, expr.span)
            }
            (ExprKind::Construct { name, fields }, Type::Struct(definition)) => {
                self.struct_constant(name, fields, *definition, expr.span)
            }
            _ => Err(self.error(expr.span, "a declaration holds a constant here")),
        }
    }

    fn enum_constant(
        &self,
        base: &Expr,
        name: &ambra_syntax::Ident,
        definition: u16,
        span: ambra_syntax::Span,
    ) -> Result<Constant, Diagnostic> {
        let ExprKind::Name(enum_name) = &base.kind else {
            return Err(self.error(span, "a declaration holds a constant here"));
        };
        let held = &self.enums[definition as usize];
        if held.name != enum_name.name {
            return Err(self.error(
                span,
                format!(
                    "the enum {} stands where the {} enum belongs",
                    enum_name.name, held.name,
                ),
            ));
        }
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
        Ok(Constant::Enum {
            definition,
            variant: variant as u16,
        })
    }

    fn struct_constant(
        &self,
        name: &ambra_syntax::Ident,
        fields: &[(ambra_syntax::Ident, Expr)],
        definition: u16,
        span: ambra_syntax::Span,
    ) -> Result<Constant, Diagnostic> {
        let held = &self.structs[definition as usize];
        if held.name != name.name {
            return Err(self.error(
                span,
                format!(
                    "the struct {} stands where the {} struct belongs",
                    name.name, held.name,
                ),
            ));
        }
        let mut seen = vec![false; held.fields.len()];
        for (field_name, value) in fields {
            let Some(index) = held
                .fields
                .iter()
                .position(|field| field.name == field_name.name)
            else {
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
            self.constant(value, &held.fields[index].ty)?;
        }
        let mut values = Vec::with_capacity(held.fields.len());
        for (index, field) in held.fields.iter().enumerate() {
            if seen[index] {
                let (_, value) = fields
                    .iter()
                    .find(|(field_name, _)| field_name.name == field.name)
                    .expect("a seen field holds its value");
                values.push(self.constant(value, &field.ty)?);
            } else {
                let default = field.default.clone().ok_or_else(|| {
                    self.error(
                        span,
                        format!("the struct {} builds no field {}", name.name, field.name),
                    )
                })?;
                values.push(default);
            }
        }
        Ok(Constant::Struct {
            definition,
            fields: values,
        })
    }

    fn fold(
        &self,
        op: BinaryOp,
        left: Constant,
        right: Constant,
        span: ambra_syntax::Span,
    ) -> Result<Constant, Diagnostic> {
        match (left, right) {
            (Constant::Int(left), Constant::Int(right)) => {
                let value = match op {
                    BinaryOp::Add => left.checked_add(right),
                    BinaryOp::Subtract => left.checked_sub(right),
                    BinaryOp::Multiply => left.checked_mul(right),
                    BinaryOp::Divide => left.checked_div(right),
                    BinaryOp::Remainder => left.checked_rem(right),
                    other => {
                        return Err(
                            self.error(span, format!("{} folds no constants", other.text()))
                        );
                    }
                };
                value
                    .map(Constant::Int)
                    .ok_or_else(|| self.error(span, "the constant overflows or divides by zero"))
            }
            (Constant::Float(left), Constant::Float(right)) => {
                let value = match op {
                    BinaryOp::Add => left + right,
                    BinaryOp::Subtract => left - right,
                    BinaryOp::Multiply => left * right,
                    BinaryOp::Divide => left / right,
                    BinaryOp::Remainder => left % right,
                    other => {
                        return Err(
                            self.error(span, format!("{} folds no constants", other.text()))
                        );
                    }
                };
                Ok(Constant::Float(value))
            }
            (Constant::Text(left), Constant::Text(right)) if op == BinaryOp::Add => {
                Ok(Constant::Text(Arc::from(format!("{left}{right}"))))
            }
            _ => Err(self.error(span, format!("{} folds no constants", op.text()))),
        }
    }
}
