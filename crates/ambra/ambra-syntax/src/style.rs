use crate::ast::{
    Block, ComponentDecl, EnumDecl, EventHandlerDecl, FunctionDecl, GlobalDecl, Item, Program,
    ScheduleDecl, Statement, StatementKind, StructDecl, SystemDecl,
};
use crate::span::{Diagnostic, Sources, Span};

pub(crate) fn validate(program: &Program) -> Result<(), Diagnostic> {
    for source in 0..program.sources.len() as u32 {
        validate_text(&program.sources, source)?;
    }
    Checker {
        sources: &program.sources,
    }
    .items(&program.items)
}

fn validate_text(sources: &Sources, source: u32) -> Result<(), Diagnostic> {
    let held = sources.source(source);
    for line in 1..=held.line_count() as u32 {
        let text = held.line_chars(line);
        let start = held.line_start(line);
        for (at, ch) in text.chars().enumerate() {
            let offset = start + at as u32;
            if ch == '\t' {
                return Err(diagnostic(
                    sources,
                    source,
                    offset,
                    "the source holds a tab, which indents with spaces",
                ));
            }
            if ch == '\r' {
                return Err(diagnostic(
                    sources,
                    source,
                    offset,
                    "the source holds a carriage return",
                ));
            }
        }
        if text.ends_with(' ') {
            let offset = start + text.chars().count() as u32 - 1;
            return Err(diagnostic(
                sources,
                source,
                offset,
                format!("line {line} ends with whitespace"),
            ));
        }
        if text.chars().all(|ch| ch == ' ') {
            continue;
        }
        let indent = text.chars().take_while(|ch| *ch == ' ').count() as u32;
        if !indent.is_multiple_of(4) {
            return Err(diagnostic(
                sources,
                source,
                start,
                format!("line {line} indents {indent} spaces outside four"),
            ));
        }
    }
    Ok(())
}

fn diagnostic(
    sources: &Sources,
    source: u32,
    offset: u32,
    message: impl Into<String>,
) -> Diagnostic {
    sources.diagnostic(
        Span::new(source, offset as usize, offset as usize + 1),
        message,
    )
}

struct Checker<'a> {
    sources: &'a Sources,
}

impl Checker<'_> {
    fn items(&self, items: &[Item]) -> Result<(), Diagnostic> {
        let mut previous_source: Option<u32> = None;
        let mut previous_end = 0u32;
        let mut first_in_source = true;
        for item in items {
            let span = item.full_span();
            let line = self.sources.line_of(span);
            let (_, column) = self.position(span);
            if previous_source != Some(span.source) {
                previous_source = Some(span.source);
                previous_end = 0;
                first_in_source = true;
            }
            if !first_in_source && line <= previous_end {
                return Err(self.error(span, "a top level declaration stands on a line of its own"));
            }
            if column != 1 || self.sources.line_indent(span) != 0 {
                return Err(self.error(span, "a top level declaration starts at the first column"));
            }
            match item {
                Item::Component(decl) => self.component(decl)?,
                Item::Struct(decl) => self.structure(decl)?,
                Item::Enum(decl) => self.enumeration(decl)?,
                Item::Global(decl) => self.global(decl)?,
                Item::Function(decl) => self.function(decl)?,
                Item::System(decl) => self.system(decl)?,
                Item::Schedule(decl) => self.schedule(decl)?,
                Item::Boot(decl) => {
                    let header = self.sources.line_of(decl.span);
                    if self.sources.line_of(decl.body.span) != header {
                        return Err(self.error(decl.span, "the boot header stays on one line"));
                    }
                    self.block(&decl.body, 0)?;
                }
                Item::Event(decl) => self.event(decl)?,
            }
            previous_end = self.sources.end_line(span);
            first_in_source = false;
        }
        Ok(())
    }

    fn component(&self, decl: &ComponentDecl) -> Result<(), Diagnostic> {
        let header = self.sources.line_of(decl.span);
        if self.sources.line_of(decl.name.span) != header
            || self.sources.line_of(decl.brace) != header
        {
            return Err(self.error(decl.span, "the component header stays on one line"));
        }
        self.open_brace(decl.brace, 0)?;
        let open = self.sources.line_of(decl.brace);
        self.close_brace(decl.span, 0)?;
        let close = self.sources.end_line(decl.span);
        let mut last = open;
        for field in &decl.fields {
            let line = self.sources.line_of(field.span);
            if line <= last {
                return Err(self.error(field.span, "a component field stands on a line of its own"));
            }
            self.statement_start(field.span, 4, true)?;
            self.single_line(field.span, "component field")?;
            last = self.sources.end_line(field.span);
        }
        if close <= last {
            return Err(self.error(
                decl.span,
                "the closing brace stands on a line below its fields",
            ));
        }
        Ok(())
    }

    fn structure(&self, decl: &StructDecl) -> Result<(), Diagnostic> {
        let header = self.sources.line_of(decl.span);
        if self.sources.line_of(decl.name.span) != header
            || self.sources.line_of(decl.brace) != header
        {
            return Err(self.error(decl.span, "the struct header stays on one line"));
        }
        self.open_brace(decl.brace, 0)?;
        let open = self.sources.line_of(decl.brace);
        self.close_brace(decl.span, 0)?;
        let close = self.sources.end_line(decl.span);
        let mut last = open;
        for field in &decl.fields {
            let line = self.sources.line_of(field.span);
            if line <= last {
                return Err(self.error(field.span, "a struct field stands on a line of its own"));
            }
            self.statement_start(field.span, 4, true)?;
            self.single_line(field.span, "struct field")?;
            last = self.sources.end_line(field.span);
        }
        if close <= last {
            return Err(self.error(
                decl.span,
                "the closing brace stands on a line below its fields",
            ));
        }
        Ok(())
    }

    fn enumeration(&self, decl: &EnumDecl) -> Result<(), Diagnostic> {
        let header = self.sources.line_of(decl.span);
        if self.sources.line_of(decl.name.span) != header
            || self.sources.line_of(decl.brace) != header
        {
            return Err(self.error(decl.span, "the enum header stays on one line"));
        }
        self.open_brace(decl.brace, 0)?;
        let open = self.sources.line_of(decl.brace);
        self.close_brace(decl.span, 0)?;
        let close = self.sources.end_line(decl.span);
        let mut last = open;
        for variant in &decl.variants {
            let line = self.sources.line_of(variant.span);
            if line <= last {
                return Err(self.error(variant.span, "an enum variant stands on a line of its own"));
            }
            self.statement_start(variant.span, 4, true)?;
            self.single_line(variant.span, "enum variant")?;
            last = line;
        }
        if close <= last {
            return Err(self.error(
                decl.span,
                "the closing brace stands on a line below its variants",
            ));
        }
        Ok(())
    }

    fn global(&self, decl: &GlobalDecl) -> Result<(), Diagnostic> {
        self.single_line(decl.span, "global declaration")
    }

    fn function(&self, decl: &FunctionDecl) -> Result<(), Diagnostic> {
        let header = self.sources.line_of(decl.span);
        if self.sources.line_of(decl.name.span) != header
            || self.sources.line_of(decl.body.span) != header
        {
            return Err(self.error(decl.span, "the function header stays on one line"));
        }
        for param in &decl.params {
            if self.sources.line_of(param.name.span) != header {
                return Err(self.error(param.name.span, "the parameters stay on one line"));
            }
        }
        if let Some(result) = &decl.result
            && self.sources.line_of(result.span) != header
        {
            return Err(self.error(result.span, "the result stays on the function header"));
        }
        self.block(&decl.body, 0)
    }

    fn system(&self, decl: &SystemDecl) -> Result<(), Diagnostic> {
        let header = self.sources.line_of(decl.span);
        if self.sources.line_of(decl.name.span) != header
            || self.sources.line_of(decl.body.span) != header
        {
            return Err(self.error(decl.span, "the system header stays on one line"));
        }
        for param in &decl.params {
            if self.sources.line_of(param.name.span) != header {
                return Err(self.error(param.name.span, "the parameters stay on one line"));
            }
        }
        self.block(&decl.body, 0)
    }

    fn event(&self, decl: &EventHandlerDecl) -> Result<(), Diagnostic> {
        let header = self.sources.line_of(decl.span);
        if self.sources.line_of(decl.name.span) != header
            || self.sources.line_of(decl.body.span) != header
        {
            return Err(self.error(decl.span, "the event header stays on one line"));
        }
        for param in &decl.params {
            if self.sources.line_of(param.name.span) != header {
                return Err(self.error(param.name.span, "the parameters stay on one line"));
            }
        }
        self.block(&decl.body, 0)
    }

    fn schedule(&self, decl: &ScheduleDecl) -> Result<(), Diagnostic> {
        let header = self.sources.line_of(decl.span);
        if self.sources.line_of(decl.brace) != header {
            return Err(self.error(decl.span, "the schedule header stays on one line"));
        }
        self.open_brace(decl.brace, 0)?;
        let open = self.sources.line_of(decl.brace);
        self.close_brace(decl.span, 0)?;
        let mut last = open;
        for system in &decl.systems {
            let line = self.sources.line_of(system.span);
            if line <= last {
                return Err(self.error(system.span, "a schedule entry stands on a line of its own"));
            }
            self.statement_start(system.span, 4, true)?;
            self.single_line(system.span, "schedule entry")?;
            last = line;
        }
        if self.sources.end_line(decl.span) <= last {
            return Err(self.error(
                decl.span,
                "the closing brace stands on a line below its entries",
            ));
        }
        Ok(())
    }

    fn block(&self, block: &Block, indent: u32) -> Result<(), Diagnostic> {
        if self
            .sources
            .source(block.span.source)
            .char_at(block.span.start)
            != Some('{')
        {
            for statement in &block.statements {
                self.statement(statement, indent, false)?;
            }
            return Ok(());
        }
        let brace = Span {
            source: block.span.source,
            start: block.span.start,
            end: block.span.start + 1,
        };
        self.open_brace(brace, indent)?;
        let open = self.sources.line_of(brace);
        self.close_brace(block.span, indent)?;
        let close = self.sources.end_line(block.span);
        let mut previous = open;
        for statement in &block.statements {
            let line = self.sources.line_of(statement.span);
            if line <= previous {
                return Err(self.error(statement.span, "a statement stands on a line of its own"));
            }
            self.statement(statement, indent + 4, true)?;
            let end = self.sources.end_line(statement.span);
            if end >= close {
                return Err(
                    self.error(statement.span, "a statement stands above the closing brace")
                );
            }
            previous = end;
        }
        if close <= open {
            return Err(self.error(
                block.span,
                "the block closes on a line below its opening brace",
            ));
        }
        Ok(())
    }

    fn statement(
        &self,
        statement: &Statement,
        indent: u32,
        from_line_start: bool,
    ) -> Result<(), Diagnostic> {
        self.statement_start(statement.span, indent, from_line_start)?;
        match &statement.kind {
            StatementKind::Let { .. }
            | StatementKind::Set { .. }
            | StatementKind::Call(_)
            | StatementKind::Return(_)
            | StatementKind::Break
            | StatementKind::Continue => self.single_line(statement.span, "statement"),
            StatementKind::If {
                condition,
                then,
                otherwise,
            } => {
                let header = self.sources.line_of(statement.span);
                if self.sources.line_of(condition.span) != header
                    || self.sources.end_line(condition.span) != header
                {
                    return Err(
                        self.error(condition.span, "the condition stays on the header line")
                    );
                }
                if self.sources.line_of(then.span) != header {
                    return Err(self.error(then.span, "the then brace ends the header line"));
                }
                self.block(then, indent)?;
                if let Some(otherwise) = otherwise {
                    let then_end = self.sources.end_line(then.span);
                    let else_line = self.sources.line_of(otherwise.span);
                    if else_line != then_end {
                        return Err(self.error(otherwise.span, "else follows the closing brace"));
                    }
                    if self
                        .sources
                        .source(otherwise.span.source)
                        .char_at(otherwise.span.start)
                        == Some('{')
                    {
                        self.block(otherwise, indent)?;
                    } else {
                        for nested in &otherwise.statements {
                            self.statement(nested, indent, false)?;
                        }
                    }
                }
                Ok(())
            }
            StatementKind::While { condition, body } => {
                let header = self.sources.line_of(statement.span);
                if self.sources.line_of(condition.span) != header
                    || self.sources.end_line(condition.span) != header
                {
                    return Err(
                        self.error(condition.span, "the condition stays on the header line")
                    );
                }
                if self.sources.line_of(body.span) != header {
                    return Err(self.error(body.span, "the loop brace ends the header line"));
                }
                self.block(body, indent)
            }
            StatementKind::For { name, list, body } => {
                let header = self.sources.line_of(statement.span);
                if self.sources.line_of(name.span) != header
                    || self.sources.line_of(list.span) != header
                    || self.sources.end_line(list.span) != header
                {
                    return Err(self.error(statement.span, "the loop header stays on one line"));
                }
                if self.sources.line_of(body.span) != header {
                    return Err(self.error(body.span, "the loop brace ends the header line"));
                }
                self.block(body, indent)
            }
        }
    }

    fn statement_start(
        &self,
        span: Span,
        indent: u32,
        from_line_start: bool,
    ) -> Result<(), Diagnostic> {
        let (_, column) = self.position(span);
        let held = self.sources.line_indent(span);
        if held != indent {
            return Err(self.error(
                span,
                format!("the line indents {held} spaces where {indent} belong"),
            ));
        }
        if from_line_start && column != indent + 1 {
            return Err(self.error(span, "the line starts its statement at the indent"));
        }
        Ok(())
    }

    fn open_brace(&self, brace: Span, indent: u32) -> Result<(), Diagnostic> {
        if self.sources.source(brace.source).char_at(brace.start) != Some('{') {
            return Err(self.error(brace, "an opening brace stands here"));
        }
        if self.sources.line_indent(brace) != indent {
            return Err(self.error(brace, "the opening brace closes its header line"));
        }
        let tail = self.tail(brace.source, brace.end);
        let trimmed = tail.trim();
        if !trimmed.is_empty() && !trimmed.starts_with("//") {
            return Err(self.error(brace, "the opening brace ends its line"));
        }
        Ok(())
    }

    fn close_brace(&self, span: Span, indent: u32) -> Result<(), Diagnostic> {
        let at = span.end.saturating_sub(1);
        let source = self.sources.source(span.source);
        if source.char_at(at) != Some('}') {
            return Err(self.error(span, "the block closes with a brace"));
        }
        let (line, column) = source.position(at);
        let line_indent = source
            .line_chars(line)
            .chars()
            .take_while(|ch| *ch == ' ')
            .count() as u32;
        if line_indent != indent || column != indent + 1 {
            return Err(self.error(span, "the closing brace stands at the header indent"));
        }
        let tail = self.tail(span.source, at + 1);
        let trimmed = tail.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with("else") {
            return Ok(());
        }
        Err(self.error(span, "a closing brace ends its line"))
    }

    fn single_line(&self, span: Span, what: &str) -> Result<(), Diagnostic> {
        if self.sources.line_of(span) != self.sources.end_line(span) {
            return Err(self.error(span, format!("a {what} stays on one line")));
        }
        Ok(())
    }

    fn tail(&self, source: u32, at: u32) -> String {
        let held = self.sources.source(source);
        let (line, column) = held.position(at);
        held.line_chars(line)
            .chars()
            .skip(column.saturating_sub(1) as usize)
            .collect()
    }

    fn position(&self, span: Span) -> (u32, u32) {
        self.sources.source(span.source).position(span.start)
    }

    fn error(&self, span: Span, message: impl Into<String>) -> Diagnostic {
        self.sources.diagnostic(span, message)
    }
}
