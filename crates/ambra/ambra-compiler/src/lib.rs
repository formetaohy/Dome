mod builder;
mod expression;

use crate::builder::{FunctionBuilder, FunctionSpec};
use ambra_bytecode::{
    Component, Constant, Enum, Field, Function, Global, Module, Struct, StructField, System,
    ValueType,
};
use ambra_semantic::{Checked, CheckedRun, Type};
use ambra_syntax::{Diagnostic, Item, Program, SystemDecl};
use std::collections::HashMap;

fn value_type(ty: &Type) -> ValueType {
    match ty {
        Type::Value(kind) => ValueType::Value(*kind),
        Type::List(element) => ValueType::List(Box::new(value_type(element))),
        Type::Optional(inner) => ValueType::Optional(Box::new(value_type(inner))),
        Type::Struct(id) => ValueType::Struct(*id),
        Type::Enum(id) => ValueType::Enum(*id),
        Type::Void | Type::Component(_) => {
            panic!("a value type holds {ty:?}")
        }
    }
}

pub fn compile(program: &Program, checked: &Checked) -> Result<Module, Diagnostic> {
    let mut module = Module::new();
    for component in &checked.components {
        module.components.push(Component {
            name: component.name.clone(),
            fields: component
                .fields
                .iter()
                .map(|field| Field {
                    name: field.name.clone(),
                    ty: value_type(&field.ty),
                    default: field.default.clone(),
                })
                .collect(),
        });
    }
    for structure in &checked.structs {
        module.structs.push(Struct {
            name: structure.name.clone(),
            fields: structure
                .fields
                .iter()
                .map(|field| StructField {
                    name: field.name.clone(),
                    ty: value_type(&field.ty),
                    default: field.default.clone(),
                })
                .collect(),
        });
    }
    for enumeration in &checked.enums {
        module.enums.push(Enum {
            name: enumeration.name.clone(),
            variants: enumeration.variants.clone(),
        });
    }
    for global in &checked.globals {
        module.globals.push(Global {
            name: global.name.clone(),
            ty: value_type(&global.ty),
            value: global.value.clone(),
        });
    }
    let mut constants = Vec::new();
    let mut functions = 0;
    for item in &program.items {
        match item {
            Item::Function(decl) => {
                let function = &checked.functions[functions];
                let locals = function.locals;
                let result = function.result.clone();
                module.functions.push(build(
                    checked,
                    &mut constants,
                    &program.sources,
                    FunctionSpec {
                        name: decl.name.name.clone(),
                        locals,
                        result,
                        system: false,
                        span: decl.body.span,
                        body: &decl.body,
                    },
                )?);
                functions += 1;
            }
            Item::Boot(decl) => {
                let locals = checked
                    .boot
                    .as_ref()
                    .expect("a boot declaration holds its slots")
                    .locals;
                let function = module.functions.len() as u32;
                module.functions.push(build(
                    checked,
                    &mut constants,
                    &program.sources,
                    FunctionSpec {
                        name: String::from("boot"),
                        locals,
                        result: Type::VOID,
                        system: false,
                        span: decl.body.span,
                        body: &decl.body,
                    },
                )?);
                module.boot = Some(function);
            }
            _ => {}
        }
    }
    let bodies = program
        .items
        .iter()
        .filter_map(|item| match item {
            Item::System(decl) => Some((decl.name.name.as_str(), decl)),
            _ => None,
        })
        .collect::<HashMap<_, _>>();
    for CheckedRun { phase, system } in &checked.runs {
        let system = &checked.systems[*system as usize];
        let decl: &SystemDecl = bodies
            .get(system.name.as_str())
            .expect("a checked system holds the declaration it names");
        let function = module.functions.len() as u32;
        module.functions.push(build(
            checked,
            &mut constants,
            &program.sources,
            FunctionSpec {
                name: system.name.clone(),
                locals: system.locals,
                result: Type::VOID,
                system: true,
                span: decl.body.span,
                body: &decl.body,
            },
        )?);
        module.systems.push(System {
            name: system.name.clone(),
            phase: *phase,
            function,
            components: system.params.clone(),
        });
    }
    let mut events = 0;
    for item in &program.items {
        if let Item::Event(decl) = item {
            let event = &checked.events[events];
            let function = module.functions.len() as u32;
            module.functions.push(build(
                checked,
                &mut constants,
                &program.sources,
                FunctionSpec {
                    name: event.name.clone(),
                    locals: event.locals,
                    result: Type::VOID,
                    system: false,
                    span: decl.body.span,
                    body: &decl.body,
                },
            )?);
            module.events.push(ambra_bytecode::Event {
                name: event.name.clone(),
                phase: event.phase,
                function,
                params: event.params.clone(),
            });
            events += 1;
        }
    }
    module.constants = constants;
    Ok(module)
}

fn build(
    checked: &Checked,
    constants: &mut Vec<Constant>,
    sources: &ambra_syntax::Sources,
    spec: FunctionSpec<'_>,
) -> Result<Function, Diagnostic> {
    let body = spec.body;
    FunctionBuilder::new(checked, constants, sources, spec).body(body)
}
