use crate::Type;
use crate::checked::{
    Checked, CheckedBoot, CheckedComponent, CheckedEnum, CheckedEvent, CheckedField,
    CheckedFunction, CheckedGlobal, CheckedRun, CheckedStruct, CheckedStructField, CheckedSystem,
    EventSignature, HostSignature,
};
use crate::symbol::{ExprInfo, Intrinsic, StmtInfo};
use ambra_bytecode::{Access, ComponentParam, Kind, Phase};
use ambra_syntax::{
    ComponentDecl, Diagnostic, EnumDecl, EventHandlerDecl, ExprId, FunctionDecl, GlobalDecl, Item,
    ParamDecl, Program, ScheduleDecl, Sources, Span, StmtId, StructDecl, SystemDecl, TypeExpr,
    TypeExprKind,
};
use std::collections::HashMap;

pub fn check(
    program: &Program,
    hosts: &[HostSignature],
    events: &[EventSignature],
) -> Result<Checked, Diagnostic> {
    let mut checker = Checker::new(program, hosts, events);
    checker.declare(program)?;
    checker.bodies(program)?;
    Ok(checker.finish())
}

fn describe_kinds(kinds: &[Kind]) -> String {
    if kinds.is_empty() {
        return String::from("no values");
    }
    kinds
        .iter()
        .map(|kind| kind.name())
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) fn snake_case(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_lowercase()
        && chars.all(|held| held.is_ascii_lowercase() || held.is_ascii_digit() || held == '_')
        && !name.ends_with('_')
        && !name.contains("__")
}

fn pascal_case(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_uppercase() && chars.all(|held| held.is_ascii_alphanumeric())
}

pub(crate) fn access_of(access: ambra_syntax::Access) -> Access {
    match access {
        ambra_syntax::Access::Read => Access::Read,
        ambra_syntax::Access::Write => Access::Write,
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Local {
    Value(Type),
    Component { component: u16, access: Access },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Body {
    Function,
    System { entity: bool },
    Boot,
    Event,
}

#[derive(Clone)]
pub(crate) struct Setup {
    pub(crate) locals: Vec<Local>,
    pub(crate) names: Vec<Option<String>>,
    pub(crate) result: Type,
    pub(crate) body: Body,
}

struct Declared {
    types: Vec<Type>,
    locals: Vec<Local>,
    names: Vec<Option<String>>,
}

pub(crate) struct Signature {
    pub(crate) params: Vec<Type>,
    pub(crate) access: Vec<Option<Access>>,
    pub(crate) result: Type,
}

pub(crate) struct Checker<'a> {
    pub(crate) sources: &'a Sources,
    pub(crate) hosts: &'a [HostSignature],
    pub(crate) components: Vec<CheckedComponent>,
    pub(crate) component_index: HashMap<String, u16>,
    pub(crate) structs: Vec<CheckedStruct>,
    pub(crate) struct_index: HashMap<String, u16>,
    pub(crate) enums: Vec<CheckedEnum>,
    pub(crate) enum_index: HashMap<String, u16>,
    pub(crate) globals: Vec<CheckedGlobal>,
    pub(crate) global_index: HashMap<String, u16>,
    pub(crate) functions: Vec<CheckedFunction>,
    pub(crate) function_index: HashMap<String, u16>,
    pub(crate) signatures: Vec<Signature>,
    pub(crate) systems: Vec<CheckedSystem>,
    pub(crate) events: Vec<CheckedEvent>,
    pub(crate) runs: Vec<CheckedRun>,
    pub(crate) boot: Option<CheckedBoot>,
    pub(crate) host_index: HashMap<String, u16>,
    pub(crate) event_signatures: HashMap<String, EventSignature>,
    pub(crate) infos: HashMap<ExprId, ExprInfo>,
    pub(crate) statements: HashMap<StmtId, StmtInfo>,
    pub(crate) locals: Vec<Local>,
    pub(crate) scopes: Vec<HashMap<String, u8>>,
    pub(crate) result: Type,
    pub(crate) body: Body,
    pub(crate) loops: usize,
    function_setups: Vec<Setup>,
    system_setups: Vec<Setup>,
    event_setups: Vec<Setup>,
    schedules: Vec<Schedule>,
    boot_setup: Option<Setup>,
    names: HashMap<String, Span>,
}

struct Schedule {
    phase: Phase,
    names: Vec<(String, Span)>,
}

impl<'a> Checker<'a> {
    fn new(program: &'a Program, hosts: &'a [HostSignature], events: &'a [EventSignature]) -> Self {
        let host_index = hosts
            .iter()
            .enumerate()
            .map(|(index, host)| (host.name.clone(), index as u16))
            .collect();
        let event_signatures = events
            .iter()
            .map(|event| (event.name.clone(), event.clone()))
            .collect();
        Self {
            sources: &program.sources,
            hosts,
            components: Vec::new(),
            component_index: HashMap::new(),
            structs: Vec::new(),
            struct_index: HashMap::new(),
            enums: Vec::new(),
            enum_index: HashMap::new(),
            globals: Vec::new(),
            global_index: HashMap::new(),
            functions: Vec::new(),
            function_index: HashMap::new(),
            signatures: Vec::new(),
            systems: Vec::new(),
            events: Vec::new(),
            runs: Vec::new(),
            boot: None,
            host_index,
            event_signatures,
            infos: HashMap::new(),
            statements: HashMap::new(),
            locals: Vec::new(),
            scopes: Vec::new(),
            result: Type::VOID,
            body: Body::Boot,
            loops: 0,
            function_setups: Vec::new(),
            system_setups: Vec::new(),
            event_setups: Vec::new(),
            schedules: Vec::new(),
            boot_setup: None,
            names: HashMap::new(),
        }
    }

    fn finish(self) -> Checked {
        let host_params = self.hosts.iter().map(|host| host.params.clone()).collect();
        Checked {
            components: self.components,
            structs: self.structs,
            enums: self.enums,
            globals: self.globals,
            functions: self.functions,
            systems: self.systems,
            events: self.events,
            runs: self.runs,
            boot: self.boot,
            hosts: self.hosts.len(),
            host_params,
            infos: self.infos,
            statements: self.statements,
        }
    }

    pub(crate) fn error(&self, span: Span, message: impl Into<String>) -> Diagnostic {
        self.sources.diagnostic(span, message)
    }

    pub(crate) fn describe(&self, ty: &Type) -> String {
        match ty {
            Type::Void => String::from("no value"),
            Type::Value(kind) => String::from(kind.name()),
            Type::List(element) => format!("a list of {}", self.describe(element)),
            Type::Optional(inner) => format!("an optional {}", self.describe(inner)),
            Type::Struct(id) => format!("the {} struct", self.structs[*id as usize].name),
            Type::Enum(id) => format!("the {} enum", self.enums[*id as usize].name),
            Type::Component(id) => {
                format!("the {} component", self.components[*id as usize].name)
            }
        }
    }

    pub(crate) fn mismatch(&self, span: Span, expected: &Type, found: &Type) -> Diagnostic {
        self.error(
            span,
            format!(
                "{} stands where {} belongs",
                self.describe(found),
                self.describe(expected),
            ),
        )
    }

    pub(crate) fn assignable(&self, expected: &Type, found: &Type) -> bool {
        if expected == found {
            return true;
        }
        match expected {
            Type::Optional(inner) => self.assignable(inner, found),
            _ => false,
        }
    }

    fn declare(&mut self, program: &Program) -> Result<(), Diagnostic> {
        for item in &program.items {
            self.declare_name(item)?;
        }
        for item in &program.items {
            match item {
                Item::Component(decl) => self.declare_component(decl)?,
                Item::Struct(decl) => self.declare_struct_shape(decl)?,
                Item::Enum(decl) => self.declare_enum(decl)?,
                _ => {}
            }
        }
        for item in &program.items {
            if let Item::Struct(decl) = item {
                self.check_struct_cycle(decl)?;
            }
        }
        for item in &program.items {
            if let Item::Struct(decl) = item {
                self.declare_struct_defaults(decl)?;
            }
        }
        for item in &program.items {
            match item {
                Item::Component(_) | Item::Struct(_) | Item::Enum(_) => {}
                _ => self.declare_item(item)?,
            }
        }
        self.order()
    }

    fn order(&mut self) -> Result<(), Diagnostic> {
        let index = self
            .systems
            .iter()
            .enumerate()
            .map(|(index, system)| (system.name.clone(), index as u16))
            .collect::<HashMap<_, _>>();
        let mut placed = vec![false; self.systems.len()];
        let mut runs = Vec::new();
        for schedule in &self.schedules {
            for (name, span) in &schedule.names {
                let Some(system) = index.get(name).copied() else {
                    return Err(self.error(
                        *span,
                        format!("the schedule names the system {name}, which stands nowhere"),
                    ));
                };
                if std::mem::replace(&mut placed[system as usize], true) {
                    return Err(
                        self.error(*span, format!("the schedule names the system {name} twice"))
                    );
                }
                runs.push(CheckedRun {
                    phase: schedule.phase,
                    system,
                });
            }
        }
        for (index, system) in self.systems.iter().enumerate() {
            if !placed[index] {
                return Err(self.error(
                    system.span,
                    format!("the system {} stands in no schedule", system.name),
                ));
            }
        }
        self.runs = runs;
        Ok(())
    }

    fn declare_name(&mut self, item: &Item) -> Result<(), Diagnostic> {
        let Some(name) = item.name().map(ToString::to_string) else {
            return Ok(());
        };
        let span = item.span();
        if self.names.insert(name.clone(), span).is_some() {
            return Err(self.error(span, format!("the name {name} stands twice")));
        }
        if let Some(intrinsic) = Intrinsic::named(&name) {
            return Err(self.error(
                span,
                format!(
                    "the name {name} belongs to the {} intrinsic",
                    intrinsic.name()
                ),
            ));
        }
        match item {
            Item::Component(decl) => {
                if !decl
                    .name
                    .name
                    .starts_with(|held: char| held.is_ascii_uppercase())
                {
                    return Err(self.error(
                        decl.name.span,
                        format!("the component {name} holds no PascalCase name"),
                    ));
                }
                if !pascal_case(&name) {
                    return Err(self.error(
                        decl.name.span,
                        format!("the component {name} holds no PascalCase name"),
                    ));
                }
                let id = self.component_index.len() as u16;
                self.component_index.insert(name, id);
            }
            Item::Struct(decl) => {
                self.declare_type_name(decl.name.span, &name, "struct")?;
                if !pascal_case(&name) {
                    return Err(self.error(
                        decl.name.span,
                        format!("the struct {name} holds no PascalCase name"),
                    ));
                }
                let id = self.struct_index.len() as u16;
                self.struct_index.insert(name, id);
            }
            Item::Enum(decl) => {
                self.declare_type_name(decl.name.span, &name, "enum")?;
                if !pascal_case(&name) {
                    return Err(self.error(
                        decl.name.span,
                        format!("the enum {name} holds no PascalCase name"),
                    ));
                }
                let id = self.enum_index.len() as u16;
                self.enum_index.insert(name, id);
            }
            Item::Global(decl) => {
                self.declare_value_name(decl.name.span, &name, "global")?;
                let id = self.global_index.len() as u16;
                self.global_index.insert(name, id);
            }
            Item::Function(decl) => {
                self.declare_value_name(decl.name.span, &name, "function")?;
                let id = self.function_index.len() as u16;
                self.function_index.insert(name, id);
            }
            Item::System(decl) => {
                if !snake_case(&name) {
                    return Err(self.error(
                        decl.name.span,
                        format!("the system {name} holds no snake_case name"),
                    ));
                }
            }
            Item::Schedule(_) | Item::Boot(_) | Item::Event(_) => {}
        }
        Ok(())
    }

    fn declare_type_name(&self, _span: Span, _name: &str, _what: &str) -> Result<(), Diagnostic> {
        Ok(())
    }

    fn declare_value_name(&self, span: Span, name: &str, what: &str) -> Result<(), Diagnostic> {
        if self.host_index.contains_key(name) {
            return Err(self.error(
                span,
                format!("the {what} {name} shares the name of a host function"),
            ));
        }
        if !snake_case(name) {
            return Err(self.error(span, format!("the {what} {name} holds no snake_case name")));
        }
        Ok(())
    }

    fn declare_item(&mut self, item: &Item) -> Result<(), Diagnostic> {
        match item {
            Item::Component(decl) => self.declare_component(decl),
            Item::Struct(_) | Item::Enum(_) => Ok(()),
            Item::Global(decl) => self.declare_global(decl),
            Item::Function(decl) => self.declare_function(decl),
            Item::System(decl) => self.declare_system(decl),
            Item::Schedule(decl) => self.declare_schedule(decl),
            Item::Boot(_) => self.declare_boot(),
            Item::Event(decl) => self.declare_event(decl),
        }
    }

    fn declare_event(&mut self, decl: &EventHandlerDecl) -> Result<(), Diagnostic> {
        let name = decl.name.name.clone();
        if !snake_case(&name) {
            return Err(self.error(
                decl.name.span,
                format!("the event {name} holds no snake_case name"),
            ));
        }
        let signature = self.event_signatures.get(&name).cloned().ok_or_else(|| {
            self.error(decl.name.span, format!("the host declares no event {name}"))
        })?;
        let phase = match decl.phase {
            ambra_syntax::Phase::Update => Phase::Update,
            ambra_syntax::Phase::Fixed => Phase::Fixed,
        };
        if !signature.phases.contains(&phase) {
            let phases = signature
                .phases
                .iter()
                .map(|held| match held {
                    Phase::Update => "update",
                    Phase::Fixed => "fixed",
                })
                .collect::<Vec<_>>()
                .join(", ");
            return Err(self.error(
                decl.name.span,
                format!(
                    "the event {name} dispatches in {phases}, not {}",
                    ambra_syntax::Phase::name(decl.phase),
                ),
            ));
        }
        let mut params = Vec::new();
        let mut locals = Vec::new();
        let mut names: Vec<Option<String>> = Vec::new();
        for param in &decl.params {
            if !snake_case(&param.name.name) {
                return Err(self.error(
                    param.name.span,
                    format!("the parameter {} holds no snake_case name", param.name.name),
                ));
            }
            if names
                .iter()
                .any(|held| held.as_deref() == Some(param.name.name.as_str()))
            {
                return Err(self.error(
                    param.name.span,
                    format!("the name {} stands twice", param.name.name),
                ));
            }
            if param.access.is_some() {
                return Err(self.error(param.ty.span, "an event parameter names no access"));
            }
            let ty = self.value_type(&param.ty)?;
            let Type::Value(kind) = &ty else {
                return Err(self.error(
                    param.ty.span,
                    format!(
                        "an event parameter holds one scalar, not {}",
                        self.describe(&ty)
                    ),
                ));
            };
            let kind = *kind;
            params.push(kind);
            locals.push(Local::Value(ty));
            names.push(Some(param.name.name.clone()));
        }
        if params != signature.params {
            return Err(self.error(
                decl.name.span,
                format!(
                    "the event {name} passes {} where its handler takes {}",
                    describe_kinds(&signature.params),
                    describe_kinds(&params),
                ),
            ));
        }
        self.events.push(CheckedEvent {
            name,
            span: decl.name.span,
            phase,
            params,
            locals: 0,
        });
        self.event_setups.push(Setup {
            locals,
            names,
            result: Type::VOID,
            body: Body::Event,
        });
        Ok(())
    }

    fn declare_schedule(&mut self, decl: &ScheduleDecl) -> Result<(), Diagnostic> {
        let phase = match decl.phase {
            ambra_syntax::Phase::Update => Phase::Update,
            ambra_syntax::Phase::Fixed => Phase::Fixed,
        };
        if self.schedules.iter().any(|held| held.phase == phase) {
            return Err(self.error(
                decl.span,
                format!(
                    "the script schedules the {} phase twice",
                    ambra_syntax::Phase::name(decl.phase),
                ),
            ));
        }
        self.schedules.push(Schedule {
            phase,
            names: decl
                .systems
                .iter()
                .map(|ident| (ident.name.clone(), ident.span))
                .collect(),
        });
        Ok(())
    }

    fn declare_component(&mut self, decl: &ComponentDecl) -> Result<(), Diagnostic> {
        let name = decl.name.name.clone();
        let mut fields: Vec<CheckedField> = Vec::new();
        for field in &decl.fields {
            if !snake_case(&field.name.name) {
                return Err(self.error(
                    field.name.span,
                    format!("the field {} holds no snake_case name", field.name.name),
                ));
            }
            if fields.iter().any(|held| held.name == field.name.name) {
                return Err(self.error(
                    field.name.span,
                    format!(
                        "the component {name} holds the field {} twice",
                        field.name.name
                    ),
                ));
            }
            let kind = self.scalar_kind(&field.ty, "a field")?;
            let default = match &field.default {
                Some(expr) => Some(self.constant(expr, &Type::Value(kind))?),
                None => None,
            };
            fields.push(CheckedField {
                name: field.name.name.clone(),
                kind,
                default,
            });
        }
        let id = self.components.len() as u16;
        assert_eq!(
            self.component_index.get(&name),
            Some(&id),
            "a component holds the identifier its name declared",
        );
        self.components.push(CheckedComponent { name, fields });
        Ok(())
    }

    fn declare_struct_shape(&mut self, decl: &StructDecl) -> Result<(), Diagnostic> {
        let name = decl.name.name.clone();
        let mut fields: Vec<CheckedStructField> = Vec::new();
        for field in &decl.fields {
            if !snake_case(&field.name.name) {
                return Err(self.error(
                    field.name.span,
                    format!("the field {} holds no snake_case name", field.name.name),
                ));
            }
            if fields.iter().any(|held| held.name == field.name.name) {
                return Err(self.error(
                    field.name.span,
                    format!(
                        "the struct {name} holds the field {} twice",
                        field.name.name
                    ),
                ));
            }
            let ty = self.value_type(&field.ty)?;
            fields.push(CheckedStructField {
                name: field.name.name.clone(),
                ty,
                default: None,
            });
        }
        let id = self.structs.len() as u16;
        assert_eq!(
            self.struct_index.get(&name),
            Some(&id),
            "a struct holds the identifier its name declared",
        );
        self.structs.push(CheckedStruct { name, fields });
        Ok(())
    }

    fn declare_enum(&mut self, decl: &EnumDecl) -> Result<(), Diagnostic> {
        let name = decl.name.name.clone();
        if decl.variants.is_empty() {
            return Err(self.error(decl.name.span, format!("the enum {name} holds no variant")));
        }
        let mut variants: Vec<String> = Vec::new();
        for variant in &decl.variants {
            if !pascal_case(&variant.name) {
                return Err(self.error(
                    variant.span,
                    format!("the variant {} holds no PascalCase name", variant.name),
                ));
            }
            if variants.contains(&variant.name) {
                return Err(self.error(
                    variant.span,
                    format!("the enum {name} holds the variant {} twice", variant.name),
                ));
            }
            variants.push(variant.name.clone());
        }
        let id = self.enums.len() as u16;
        assert_eq!(
            self.enum_index.get(&name),
            Some(&id),
            "an enum holds the identifier its name declared",
        );
        self.enums.push(CheckedEnum { name, variants });
        Ok(())
    }

    fn check_struct_cycle(&self, decl: &StructDecl) -> Result<(), Diagnostic> {
        let id = *self
            .struct_index
            .get(&decl.name.name)
            .expect("a struct declaration holds its identifier");
        for field in &decl.fields {
            let ty = &self.structs[id as usize].fields[decl
                .fields
                .iter()
                .position(|held| held.name.name == field.name.name)
                .expect("a struct field keeps its order")]
            .ty;
            let mut seen = vec![false; self.structs.len()];
            if self.struct_reaches(ty, id, &mut seen) {
                return Err(self.error(
                    field.ty.span,
                    format!(
                        "the struct {} holds itself by value through the field {}",
                        decl.name.name, field.name.name,
                    ),
                ));
            }
        }
        Ok(())
    }

    fn struct_reaches(&self, ty: &Type, target: u16, seen: &mut Vec<bool>) -> bool {
        match ty {
            Type::Struct(id) => {
                if *id == target {
                    return true;
                }
                if seen[*id as usize] {
                    return false;
                }
                seen[*id as usize] = true;
                self.structs[*id as usize]
                    .fields
                    .iter()
                    .any(|field| self.struct_reaches(&field.ty, target, seen))
            }
            Type::List(_) | Type::Optional(_) => false,
            _ => false,
        }
    }

    fn declare_struct_defaults(&mut self, decl: &StructDecl) -> Result<(), Diagnostic> {
        let id = *self
            .struct_index
            .get(&decl.name.name)
            .expect("a struct declaration holds its identifier") as usize;
        for (position, field) in decl.fields.iter().enumerate() {
            let Some(expr) = &field.default else {
                continue;
            };
            let ty = self.structs[id].fields[position].ty.clone();
            let default = self.constant(expr, &ty)?;
            self.structs[id].fields[position].default = Some(default);
        }
        Ok(())
    }

    fn declare_global(&mut self, decl: &GlobalDecl) -> Result<(), Diagnostic> {
        let name = decl.name.name.clone();
        let ty = self.value_type(&decl.ty)?;
        let value = self.constant(&decl.value, &ty)?;
        let id = self.globals.len() as u16;
        assert_eq!(
            self.global_index.get(&name),
            Some(&id),
            "a global holds the identifier its name declared",
        );
        self.globals.push(CheckedGlobal { name, ty, value });
        Ok(())
    }

    fn declare_function(&mut self, decl: &FunctionDecl) -> Result<(), Diagnostic> {
        let name = decl.name.name.clone();
        let Declared {
            types: params,
            locals,
            names,
        } = self.params(&decl.params)?;
        let result = match &decl.result {
            Some(ty) => self.value_type(ty)?,
            None => Type::VOID,
        };
        let access = locals
            .iter()
            .map(|local| match local {
                Local::Component { access, .. } => Some(*access),
                Local::Value(_) => None,
            })
            .collect();
        let id = self.functions.len() as u16;
        assert_eq!(
            self.function_index.get(&name),
            Some(&id),
            "a function holds the identifier its name declared",
        );
        self.signatures.push(Signature {
            params: params.clone(),
            access,
            result: result.clone(),
        });
        self.functions.push(CheckedFunction {
            name,
            arity: params.len() as u8,
            locals: 0,
            params,
            result: result.clone(),
        });
        self.function_setups.push(Setup {
            locals,
            names,
            result,
            body: Body::Function,
        });
        Ok(())
    }

    fn declare_system(&mut self, decl: &SystemDecl) -> Result<(), Diagnostic> {
        let name = decl.name.name.clone();
        let mut params = Vec::new();
        let mut locals = Vec::new();
        let mut names = Vec::new();
        if !decl.params.is_empty() {
            locals.push(Local::Value(Type::ENTITY));
            names.push(None);
        }
        for param in &decl.params {
            if !snake_case(&param.name.name) {
                return Err(self.error(
                    param.name.span,
                    format!("the parameter {} holds no snake_case name", param.name.name),
                ));
            }
            let Type::Component(component) = self.param(param)? else {
                return Err(self.error(
                    param.ty.span,
                    format!("the system {name} walks components only"),
                ));
            };
            let access = access_of(
                param
                    .access
                    .expect("a component parameter names its access"),
            );
            if params
                .iter()
                .any(|held: &ComponentParam| held.component == component)
            {
                return Err(self.error(
                    param.name.span,
                    format!("the system {name} walks one component twice"),
                ));
            }
            if names
                .iter()
                .any(|held| held.as_deref() == Some(param.name.name.as_str()))
            {
                return Err(self.error(
                    param.name.span,
                    format!("the system {name} names {} twice", param.name.name),
                ));
            }
            params.push(ComponentParam { component, access });
            locals.push(Local::Component { component, access });
            names.push(Some(param.name.name.clone()));
        }
        self.systems.push(CheckedSystem {
            name: name.clone(),
            span: decl.name.span,
            params,
            locals: 0,
        });
        self.system_setups.push(Setup {
            locals,
            names,
            result: Type::VOID,
            body: Body::System {
                entity: !decl.params.is_empty(),
            },
        });
        Ok(())
    }

    fn declare_boot(&mut self) -> Result<(), Diagnostic> {
        self.boot = Some(CheckedBoot { locals: 0 });
        self.boot_setup = Some(Setup {
            locals: Vec::new(),
            names: Vec::new(),
            result: Type::VOID,
            body: Body::Boot,
        });
        Ok(())
    }

    fn params(&mut self, params: &[ParamDecl]) -> Result<Declared, Diagnostic> {
        let mut types = Vec::new();
        let mut locals = Vec::new();
        let mut names: Vec<Option<String>> = Vec::new();
        for param in params {
            if !snake_case(&param.name.name) {
                return Err(self.error(
                    param.name.span,
                    format!("the parameter {} holds no snake_case name", param.name.name),
                ));
            }
            if names
                .iter()
                .any(|held| held.as_deref() == Some(param.name.name.as_str()))
            {
                return Err(self.error(
                    param.name.span,
                    format!("the name {} stands twice", param.name.name),
                ));
            }
            let ty = self.param(param)?;
            let local = match &ty {
                Type::Component(component) => Local::Component {
                    component: *component,
                    access: access_of(
                        param
                            .access
                            .expect("a component parameter names its access"),
                    ),
                },
                _ => Local::Value(ty.clone()),
            };
            types.push(ty);
            locals.push(local);
            names.push(Some(param.name.name.clone()));
        }
        Ok(Declared {
            types,
            locals,
            names,
        })
    }

    fn param(&self, param: &ParamDecl) -> Result<Type, Diagnostic> {
        match &param.ty.kind {
            TypeExprKind::Named(ident) => match self.component_index.get(&ident.name) {
                Some(component) => {
                    if param.access.is_none() {
                        return Err(self.error(
                            param.name.span,
                            format!("the component {} is read or written", ident.name),
                        ));
                    }
                    Ok(Type::Component(*component))
                }
                None => {
                    if param.access.is_some() {
                        return Err(self.error(param.ty.span, "an access names a component"));
                    }
                    self.value_type(&param.ty)
                }
            },
            _ => {
                if param.access.is_some() {
                    return Err(self.error(param.ty.span, "an access names a component"));
                }
                self.value_type(&param.ty)
            }
        }
    }

    pub(crate) fn value_type(&self, ty: &TypeExpr) -> Result<Type, Diagnostic> {
        match &ty.kind {
            TypeExprKind::Bool => Ok(Type::BOOL),
            TypeExprKind::Int => Ok(Type::INT),
            TypeExprKind::Float => Ok(Type::FLOAT),
            TypeExprKind::Text => Ok(Type::TEXT),
            TypeExprKind::Vector => Ok(Type::VECTOR),
            TypeExprKind::Entity => Ok(Type::ENTITY),
            TypeExprKind::List(element) => Ok(Type::List(Box::new(self.value_type(element)?))),
            TypeExprKind::Optional(inner) => Ok(Type::Optional(Box::new(self.value_type(inner)?))),
            TypeExprKind::Named(ident) => match self.component_index.get(&ident.name) {
                Some(_) => Err(self.error(
                    ident.span,
                    format!("the component {} is no value", ident.name),
                )),
                None => {
                    if let Some(id) = self.struct_index.get(&ident.name) {
                        return Ok(Type::Struct(*id));
                    }
                    if let Some(id) = self.enum_index.get(&ident.name) {
                        return Ok(Type::Enum(*id));
                    }
                    Err(self.error(
                        ident.span,
                        format!("the source holds no type {}", ident.name),
                    ))
                }
            },
        }
    }

    fn scalar_kind(&self, ty: &TypeExpr, what: &str) -> Result<Kind, Diagnostic> {
        match &ty.kind {
            TypeExprKind::Bool => Ok(Kind::Bool),
            TypeExprKind::Int => Ok(Kind::Int),
            TypeExprKind::Float => Ok(Kind::Float),
            TypeExprKind::Text => Ok(Kind::Text),
            TypeExprKind::Vector => Ok(Kind::Vector),
            TypeExprKind::Entity => Ok(Kind::Entity),
            TypeExprKind::List(_) => Err(self.error(ty.span, format!("{what} holds no list"))),
            TypeExprKind::Optional(_) => {
                Err(self.error(ty.span, format!("{what} holds no optional")))
            }
            TypeExprKind::Named(ident) => match self.component_index.get(&ident.name) {
                Some(_) => Err(self.error(
                    ident.span,
                    format!("{what} holds no {} component", ident.name),
                )),
                None => {
                    if self.struct_index.contains_key(&ident.name) {
                        return Err(self
                            .error(ident.span, format!("{what} holds no {} struct", ident.name)));
                    }
                    if self.enum_index.contains_key(&ident.name) {
                        return Err(
                            self.error(ident.span, format!("{what} holds no {} enum", ident.name))
                        );
                    }
                    Err(self.error(
                        ident.span,
                        format!("the source holds no type {}", ident.name),
                    ))
                }
            },
        }
    }

    fn bodies(&mut self, program: &Program) -> Result<(), Diagnostic> {
        let mut functions = 0;
        let mut systems = 0;
        let mut events = 0;
        for item in &program.items {
            match item {
                Item::Function(decl) => {
                    let setup = self.function_setups[functions].clone();
                    self.begin(setup);
                    self.block(&decl.body)?;
                    self.end();
                    if self.functions[functions].result != Type::VOID
                        && !crate::statement::diverges(&decl.body)
                    {
                        return Err(self.error(
                            decl.name.span,
                            format!(
                                "the function {} returns {} on no path",
                                decl.name.name,
                                self.describe(&self.functions[functions].result),
                            ),
                        ));
                    }
                    self.functions[functions].locals = self.locals.len() as u16;
                    functions += 1;
                }
                Item::System(decl) => {
                    let setup = self.system_setups[systems].clone();
                    self.begin(setup);
                    self.block(&decl.body)?;
                    self.end();
                    self.systems[systems].locals = self.locals.len() as u16;
                    systems += 1;
                }
                Item::Boot(decl) => {
                    let setup = self
                        .boot_setup
                        .clone()
                        .expect("a boot declaration holds its setup");
                    self.begin(setup);
                    self.block(&decl.body)?;
                    self.end();
                    self.boot
                        .as_mut()
                        .expect("a boot declaration holds its body")
                        .locals = self.locals.len() as u16;
                }
                Item::Event(decl) => {
                    let setup = self.event_setups[events].clone();
                    self.begin(setup);
                    self.block(&decl.body)?;
                    self.end();
                    self.events[events].locals = self.locals.len() as u16;
                    events += 1;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn begin(&mut self, setup: Setup) {
        self.locals = setup.locals;
        self.scopes = vec![
            setup
                .names
                .iter()
                .enumerate()
                .filter_map(|(slot, name)| name.as_ref().map(|name| (name.clone(), slot as u8)))
                .collect(),
        ];
        self.result = setup.result;
        self.body = setup.body;
        self.loops = 0;
    }

    fn end(&mut self) {
        self.scopes.clear();
    }

    pub(crate) fn declare_local(
        &mut self,
        name: &str,
        span: Span,
        local: Local,
    ) -> Result<u8, Diagnostic> {
        if !snake_case(name) {
            return Err(self.error(span, format!("the name {name} holds no snake_case name")));
        }
        for scope in &self.scopes {
            if scope.contains_key(name) {
                return Err(self.error(span, format!("the name {name} stays in scope")));
            }
        }
        let slot = self.hidden(local, span)?;
        self.scopes
            .last_mut()
            .expect("a body holds its scope")
            .insert(String::from(name), slot);
        Ok(slot)
    }

    pub(crate) fn hidden(&mut self, local: Local, span: Span) -> Result<u8, Diagnostic> {
        if self.locals.len() >= u8::MAX as usize {
            return Err(self.error(span, "the body holds more than 255 slots"));
        }
        self.locals.push(local);
        Ok(self.locals.len() as u8 - 1)
    }

    pub(crate) fn lookup(&self, name: &str) -> Option<u8> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name).copied())
    }

    pub(crate) fn local_type(&self, slot: u8) -> Type {
        match &self.locals[slot as usize] {
            Local::Value(ty) => ty.clone(),
            Local::Component { component, .. } => Type::Component(*component),
        }
    }
}
