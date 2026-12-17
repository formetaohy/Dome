use crate::Type;
use crate::symbol::{ExprInfo, StmtInfo};
use ambra_bytecode::{ComponentParam, Constant, Kind, Phase};
use ambra_syntax::{Expr, ExprId, Span, Statement, StmtId};
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct HostSignature {
    pub name: String,
    pub params: Vec<Type>,
    pub result: Type,
}

#[derive(Clone, Debug)]
pub struct EventSignature {
    pub name: String,
    pub params: Vec<Kind>,
    pub phases: Vec<Phase>,
}

#[derive(Clone, Debug)]
pub struct CheckedEvent {
    pub name: String,
    pub span: Span,
    pub phase: Phase,
    pub params: Vec<Kind>,
    pub locals: u16,
}

#[derive(Clone, Debug)]
pub struct CheckedField {
    pub name: String,
    pub kind: Kind,
    pub default: Option<Constant>,
}

#[derive(Clone, Debug)]
pub struct CheckedComponent {
    pub name: String,
    pub fields: Vec<CheckedField>,
}

#[derive(Clone, Debug)]
pub struct CheckedStructField {
    pub name: String,
    pub ty: Type,
    pub default: Option<Constant>,
}

#[derive(Clone, Debug)]
pub struct CheckedStruct {
    pub name: String,
    pub fields: Vec<CheckedStructField>,
}

#[derive(Clone, Debug)]
pub struct CheckedEnum {
    pub name: String,
    pub variants: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct CheckedGlobal {
    pub name: String,
    pub ty: Type,
    pub value: Constant,
}

#[derive(Clone, Debug)]
pub struct CheckedFunction {
    pub name: String,
    pub arity: u8,
    pub locals: u16,
    pub params: Vec<Type>,
    pub result: Type,
}

#[derive(Clone, Debug)]
pub struct CheckedSystem {
    pub name: String,
    pub span: Span,
    pub params: Vec<ComponentParam>,
    pub locals: u16,
}

#[derive(Clone, Copy, Debug)]
pub struct CheckedRun {
    pub phase: Phase,
    pub system: u16,
}

#[derive(Clone, Debug)]
pub struct CheckedBoot {
    pub locals: u16,
}

#[derive(Default)]
pub struct Checked {
    pub components: Vec<CheckedComponent>,
    pub structs: Vec<CheckedStruct>,
    pub enums: Vec<CheckedEnum>,
    pub globals: Vec<CheckedGlobal>,
    pub functions: Vec<CheckedFunction>,
    pub systems: Vec<CheckedSystem>,
    pub events: Vec<CheckedEvent>,
    pub runs: Vec<CheckedRun>,
    pub boot: Option<CheckedBoot>,
    pub hosts: usize,
    pub host_params: Vec<Vec<Type>>,
    pub(crate) infos: HashMap<ExprId, ExprInfo>,
    pub(crate) statements: HashMap<StmtId, StmtInfo>,
}

impl Checked {
    pub fn info(&self, expr: &Expr) -> ExprInfo {
        self.infos.get(&expr.id).cloned().unwrap_or_else(|| {
            panic!(
                "the checked program holds the expression at {}",
                expr.span.start
            )
        })
    }

    pub fn statement(&self, statement: &Statement) -> StmtInfo {
        self.statements
            .get(&statement.id)
            .cloned()
            .unwrap_or_else(|| {
                panic!(
                    "the checked program holds the statement at {}",
                    statement.span.start,
                )
            })
    }

    pub fn fields(&self, component: u16) -> &[CheckedField] {
        &self.components[component as usize].fields
    }
}
