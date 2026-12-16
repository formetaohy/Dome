use std::collections::HashMap;
use std::fmt::Write as _;

#[derive(Clone, Copy, PartialEq)]
enum Value {
    Integer(u64),
    Real(f64),
}

impl Value {
    fn real(self) -> f64 {
        match self {
            Value::Integer(value) => value as f64,
            Value::Real(value) => value,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Token {
    Identifier,
    Integer(u64),
    Real(f64),
    Add,
    Subtract,
    Multiply,
    Divide,
    Open,
    Close,
    Equal,
    Less,
    LessEqual,
    End,
}

struct Lexer<'a> {
    rest: &'a [u8],
    token: Token,
    span: &'a str,
}

impl<'a> Lexer<'a> {
    fn new(source: &'a str) -> Self {
        let mut lexer = Self {
            rest: source.as_bytes(),
            token: Token::End,
            span: "",
        };
        lexer.advance(source);
        lexer
    }

    fn advance(&mut self, source: &'a str) {
        while self.rest.first().is_some_and(u8::is_ascii_whitespace) {
            self.rest = &self.rest[1..];
        }
        let Some(&first) = self.rest.first() else {
            self.token = Token::End;
            self.span = "";
            return;
        };
        let offset = source.len() - self.rest.len();
        let mut taken = 1;
        self.token = match first {
            b'+' => Token::Add,
            b'-' => Token::Subtract,
            b'*' => Token::Multiply,
            b'/' => Token::Divide,
            b'(' => Token::Open,
            b')' => Token::Close,
            b'=' => {
                assert!(
                    self.rest.get(1) == Some(&b'='),
                    "an expression at byte {offset} writes == where it compares"
                );
                taken = 2;
                Token::Equal
            }
            b'<' => {
                if self.rest.get(1) == Some(&b'=') {
                    taken = 2;
                    Token::LessEqual
                } else {
                    Token::Less
                }
            }
            b'0'..=b'9' | b'.' => {
                let mut end = 0;
                let mut point = false;
                while end < self.rest.len() {
                    let byte = self.rest[end];
                    if byte == b'_' {
                        end += 1;
                        continue;
                    }
                    if byte == b'.' && !point {
                        point = true;
                        end += 1;
                        continue;
                    }
                    if byte.is_ascii_digit() {
                        end += 1;
                        continue;
                    }
                    break;
                }
                taken = end;
                let digits: String = self.rest[..end]
                    .iter()
                    .filter(|byte| **byte != b'_')
                    .map(|byte| *byte as char)
                    .collect();
                if point {
                    Token::Real(digits.parse::<f64>().unwrap_or_else(|error| {
                        panic!("a real literal at byte {offset} parses: {error}")
                    }))
                } else {
                    Token::Integer(digits.parse::<u64>().unwrap_or_else(|error| {
                        panic!("an integer literal at byte {offset} parses: {error}")
                    }))
                }
            }
            b'A'..=b'Z' | b'a'..=b'z' => {
                let mut end = 0;
                while end < self.rest.len()
                    && (self.rest[end].is_ascii_alphanumeric() || self.rest[end] == b'_')
                {
                    end += 1;
                }
                taken = end;
                Token::Identifier
            }
            byte => panic!(
                "an expression names no token of byte {} at byte {offset}",
                byte as char
            ),
        };
        let length = source.len() - self.rest.len();
        self.span = &source[length..length + taken];
        self.rest = &self.rest[taken..];
    }

    fn expect(&mut self, source: &'a str, token: Token) {
        assert!(
            self.token == token,
            "an expression of {source} expects {token:?} where it holds {:?}",
            self.token
        );
        self.advance(source);
    }
}

struct Parser<'a> {
    lexer: Lexer<'a>,
    source: &'a str,
}

impl<'a> Parser<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            lexer: Lexer::new(source),
            source,
        }
    }

    fn parse(&mut self) -> Node {
        let node = self.sums();
        self.lexer.expect(self.source, Token::End);
        node
    }

    fn sums(&mut self) -> Node {
        let mut node = self.products();
        loop {
            let operation = match self.lexer.token {
                Token::Add => Operation::Add,
                Token::Subtract => Operation::Subtract,
                _ => return node,
            };
            self.lexer.advance(self.source);
            let right = self.products();
            node = Node::Binary(operation, Box::new(node), Box::new(right));
        }
    }

    fn products(&mut self) -> Node {
        let mut node = self.value();
        loop {
            let operation = match self.lexer.token {
                Token::Multiply => Operation::Multiply,
                Token::Divide => Operation::Divide,
                _ => return node,
            };
            self.lexer.advance(self.source);
            let right = self.value();
            node = Node::Binary(operation, Box::new(node), Box::new(right));
        }
    }

    fn value(&mut self) -> Node {
        match self.lexer.token {
            Token::Integer(value) => {
                self.lexer.advance(self.source);
                Node::Integer(value)
            }
            Token::Real(value) => {
                self.lexer.advance(self.source);
                Node::Real(value)
            }
            Token::Identifier => {
                let name = self.lexer.span.to_owned();
                self.lexer.advance(self.source);
                Node::Name(name)
            }
            Token::Subtract => {
                self.lexer.advance(self.source);
                let operand = self.value();
                Node::Binary(
                    Operation::Subtract,
                    Box::new(Node::Integer(0)),
                    Box::new(operand),
                )
            }
            Token::Open => {
                self.lexer.advance(self.source);
                let node = self.sums();
                self.lexer.expect(self.source, Token::Close);
                node
            }
            token => panic!(
                "an expression of {} opens no value of {token:?}",
                self.source
            ),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Operation {
    Add,
    Subtract,
    Multiply,
    Divide,
}

enum Node {
    Integer(u64),
    Real(f64),
    Name(String),
    Binary(Operation, Box<Node>, Box<Node>),
}

impl Node {
    fn evaluate(
        &self,
        source: &str,
        constants: &HashMap<String, String>,
        values: &mut HashMap<String, Value>,
        visiting: &mut Vec<String>,
    ) -> Value {
        match self {
            Node::Integer(value) => Value::Integer(*value),
            Node::Real(value) => Value::Real(*value),
            Node::Name(name) => resolve(name, source, constants, values, visiting),
            Node::Binary(operation, left, right) => {
                let left = left.evaluate(source, constants, values, visiting);
                let right = right.evaluate(source, constants, values, visiting);
                operate(*operation, left, right, source)
            }
        }
    }

    fn dependencies(&self, names: &mut Vec<String>) {
        match self {
            Node::Integer(_) | Node::Real(_) => {}
            Node::Name(name) => names.push(name.clone()),
            Node::Binary(_, left, right) => {
                left.dependencies(names);
                right.dependencies(names);
            }
        }
    }
}

fn operate(operation: Operation, left: Value, right: Value, source: &str) -> Value {
    if let (Value::Integer(left), Value::Integer(right)) = (left, right) {
        return match operation {
            Operation::Add => Value::Integer(
                left.checked_add(right)
                    .unwrap_or_else(|| panic!("the addition of {source} overflows a word")),
            ),
            Operation::Subtract => Value::Integer(
                left.checked_sub(right)
                    .unwrap_or_else(|| panic!("the subtraction of {source} underflows a word")),
            ),
            Operation::Multiply => Value::Integer(
                left.checked_mul(right)
                    .unwrap_or_else(|| panic!("the multiplication of {source} overflows a word")),
            ),
            Operation::Divide => {
                assert!(right != 0, "the division of {source} divides by zero");
                assert!(
                    left % right == 0,
                    "the division of {source} truncates {left} against {right}"
                );
                Value::Integer(left / right)
            }
        };
    }
    let left = left.real();
    let right = right.real();
    match operation {
        Operation::Add => Value::Real(left + right),
        Operation::Subtract => Value::Real(left - right),
        Operation::Multiply => Value::Real(left * right),
        Operation::Divide => {
            assert!(right != 0.0, "the division of {source} divides by zero");
            Value::Real(left / right)
        }
    }
}

fn resolve(
    name: &str,
    source: &str,
    constants: &HashMap<String, String>,
    values: &mut HashMap<String, Value>,
    visiting: &mut Vec<String>,
) -> Value {
    if let Some(value) = values.get(name) {
        return *value;
    }
    let expression = constants
        .get(name)
        .unwrap_or_else(|| panic!("the expression of {source} names no constant {name}"));
    assert!(
        !visiting.iter().any(|held| held == name),
        "the constant {name} cycles through {}",
        visiting.join(" then ")
    );
    visiting.push(name.to_owned());
    let node = Parser::new(expression).parse();
    let value = node.evaluate(expression, constants, values, visiting);
    visiting.pop();
    values.insert(name.to_owned(), value);
    value
}

fn integral(value: Value, name: &str) -> u64 {
    match value {
        Value::Integer(value) => value,
        Value::Real(value) if value.fract() == 0.0 && value >= 0.0 => value as u64,
        Value::Real(value) => panic!("the constant {name} holds the fractional {value}"),
    }
}

fn order(expressions: &[(String, String)]) -> Vec<String> {
    let mut names = Vec::new();
    let mut visited: Vec<String> = Vec::new();
    let mut active: Vec<String> = Vec::new();
    fn visit(
        name: &str,
        expressions: &HashMap<String, String>,
        visited: &mut Vec<String>,
        active: &mut Vec<String>,
        names: &mut Vec<String>,
    ) {
        if visited.iter().any(|held| held == name) {
            return;
        }
        assert!(
            !active.iter().any(|held| held == name),
            "the constant {name} cycles through {}",
            active.join(" then ")
        );
        let Some(expression) = expressions.get(name) else {
            return;
        };
        active.push(name.to_owned());
        let mut dependencies = Vec::new();
        Parser::new(expression)
            .parse()
            .dependencies(&mut dependencies);
        for dependency in dependencies {
            visit(&dependency, expressions, visited, active, names);
        }
        active.pop();
        visited.push(name.to_owned());
        names.push(name.to_owned());
    }
    let lookup: HashMap<String, String> = expressions.iter().cloned().collect();
    for (name, _) in expressions {
        visit(name, &lookup, &mut visited, &mut active, &mut names);
    }
    names
}

fn relation(
    source: &str,
    constants: &HashMap<String, String>,
    values: &mut HashMap<String, Value>,
    visiting: &mut Vec<String>,
) {
    let separators = ["==", "<=", "<"];
    let (separator, at) = separators
        .iter()
        .filter_map(|separator| source.find(separator).map(|at| (*separator, at)))
        .min_by_key(|(_, at)| *at)
        .unwrap_or_else(|| panic!("the constraint {source} names no comparison"));
    let left = Parser::new(source[..at].trim()).parse();
    let right = Parser::new(source[at + separator.len()..].trim()).parse();
    let left = left.evaluate(source, constants, values, visiting);
    let right = right.evaluate(source, constants, values, visiting);
    match (left, right) {
        (Value::Integer(left), Value::Integer(right)) => {
            let holds = match separator {
                "==" => left == right,
                "<=" => left <= right,
                "<" => left < right,
                separator => panic!("the constraint {source} names no comparison of {separator}"),
            };
            assert!(holds, "the constraint {source} fails of {left} and {right}");
        }
        (left, right) => {
            let left = left.real();
            let right = right.real();
            let holds = match separator {
                "==" => left == right,
                "<=" => left <= right,
                "<" => left < right,
                separator => panic!("the constraint {source} names no comparison of {separator}"),
            };
            assert!(holds, "the constraint {source} fails of {left} and {right}");
        }
    }
}

fn main() {
    println!("cargo:rerun-if-changed=constants.toml");
    let source = std::fs::read_to_string("constants.toml")
        .unwrap_or_else(|error| panic!("constants.toml reads: {error}"));
    let document: toml::Table = source
        .parse()
        .unwrap_or_else(|error| panic!("constants.toml parses: {error}"));
    let entries = document["constants"]
        .as_table()
        .expect("constants.toml declares a constants table");
    let types = document
        .get("types")
        .and_then(toml::Value::as_table)
        .cloned()
        .unwrap_or_default();
    let mut expressions: Vec<(String, String)> = Vec::new();
    for (name, value) in entries {
        let expression = value
            .as_str()
            .unwrap_or_else(|| panic!("the constant {name} writes its expression as a string"));
        expressions.push((name.clone(), expression.to_owned()));
    }
    let lookup: HashMap<String, String> = expressions.iter().cloned().collect();
    let mut values: HashMap<String, Value> = HashMap::new();
    let mut visiting: Vec<String> = Vec::new();
    for (name, _) in &expressions {
        resolve(name, name, &lookup, &mut values, &mut visiting);
    }
    if let Some(constraints) = document.get("constraints") {
        let relations = constraints["relations"]
            .as_array()
            .expect("constants.toml declares constraint relations as a list");
        for constraint in relations {
            let source = constraint
                .as_str()
                .expect("constants.toml writes every constraint as a string");
            relation(source, &lookup, &mut values, &mut visiting);
        }
    }
    let kind_of = |name: &str| {
        types
            .get(name)
            .map(|kind| {
                kind.as_str()
                    .unwrap_or_else(|| panic!("the type of {name} writes as a string"))
                    .to_owned()
            })
            .unwrap_or_else(|| "u32".to_owned())
    };
    let ordered = order(&expressions);
    let mut rust = String::new();
    let mut wgsl = String::from("enable wgpu_binding_array;\n\n");
    for name in &ordered {
        let value = values[name];
        match kind_of(name).as_str() {
            "u32" => {
                let integer = integral(value, name);
                assert!(
                    integer <= u64::from(u32::MAX),
                    "the constant {name} of {integer} fits a u32"
                );
                writeln!(rust, "pub const {name}: u32 = {integer};").unwrap();
                writeln!(wgsl, "const {name} = {integer};").unwrap();
            }
            "u64" => {
                let integer = integral(value, name);
                writeln!(rust, "pub const {name}: u64 = {integer};").unwrap();
            }
            "f32" => {
                let real = value.real();
                assert!(real.is_finite(), "the constant {name} stays finite");
                let expression = lookup
                    .get(name.as_str())
                    .unwrap_or_else(|| panic!("the constant {name} writes its expression"));
                writeln!(rust, "pub const {name}: f32 = {expression};").unwrap();
                writeln!(wgsl, "const {name} = {expression};").unwrap();
            }
            kind => panic!("the constant {name} types no kind {kind}"),
        }
    }
    let out = std::env::var("OUT_DIR").expect("the build script owns its output directory");
    std::fs::write(format!("{out}/constants.rs"), rust)
        .unwrap_or_else(|error| panic!("constants.rs writes: {error}"));
    std::fs::write(format!("{out}/constants.wgsl"), wgsl)
        .unwrap_or_else(|error| panic!("constants.wgsl writes: {error}"));
    generate(&out);
    assemble(&out);
}

const TEXTURE_TABLE_EXTENT: &str = "TEXTURE_TABLE_EXTENT";
const SAMPLER_TABLE_EXTENT: &str = "SAMPLER_TABLE_EXTENT";
const TABLE_EXTENT: usize = 16;
const SHADER: &str = "src/program/wgsl";

fn assemble(out: &str) {
    println!("cargo:rerun-if-changed=shaders.toml");
    let source = std::fs::read_to_string("shaders.toml")
        .unwrap_or_else(|error| panic!("shaders.toml reads: {error}"));
    let document: toml::Table = source
        .parse()
        .unwrap_or_else(|error| panic!("shaders.toml parses: {error}"));
    let entries = document["shader"]
        .as_table()
        .expect("shaders.toml declares a shader table");
    let constants = std::fs::read_to_string(format!("{out}/constants.wgsl"))
        .expect("constants.wgsl reads back its own output");
    let directory = format!("{out}/shaders");
    std::fs::create_dir_all(&directory).unwrap_or_else(|error| panic!("shaders create: {error}"));
    for (name, parts) in entries {
        let mut assembled = constants.clone();
        for part in parts
            .as_array()
            .unwrap_or_else(|| panic!("the shader {name} lists no parts"))
        {
            let part = part.as_str().expect("every shader part names a module");
            let path = format!("{SHADER}/{part}.wgsl");
            println!("cargo:rerun-if-changed={path}");
            let held = std::fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("the shader {name} reads {path}: {error}"));
            assembled.push_str(&held);
            assembled.push('\n');
        }
        validate(name, &assembled);
        std::fs::write(format!("{directory}/{name}.wgsl"), &assembled)
            .unwrap_or_else(|error| panic!("the shader {name} writes: {error}"));
    }
}

fn replace_once(source: &str, placeholder: &str) -> (String, usize) {
    let count = source.matches(placeholder).count();
    assert_eq!(
        count, 1,
        "a shader names {placeholder} {count} times where once it stands"
    );
    let replaced = source.replace(placeholder, &TABLE_EXTENT.to_string());
    assert_eq!(
        replaced.matches(placeholder).count(),
        0,
        "the placeholder {placeholder} replaces every occurrence"
    );
    (replaced, count)
}

fn validate(name: &str, assembled: &str) {
    let textures = assembled.matches(TEXTURE_TABLE_EXTENT).count();
    let samplers = assembled.matches(SAMPLER_TABLE_EXTENT).count();
    assert_eq!(
        textures, samplers,
        "the shader {name} names both table extent placeholders together"
    );
    assert!(
        textures <= 1,
        "the shader {name} names the table extent placeholder {textures} times"
    );
    let (checked, replaced) = if textures == 0 {
        (String::from(assembled), 0)
    } else {
        let (checked, first) = replace_once(assembled, TEXTURE_TABLE_EXTENT);
        let (checked, second) = replace_once(&checked, SAMPLER_TABLE_EXTENT);
        (checked, first + second)
    };
    assert_eq!(
        replaced,
        textures * 2,
        "the shader {name} replaces its every table extent placeholder"
    );
    let module = naga::front::wgsl::parse_str(&checked).unwrap_or_else(|error| {
        panic!(
            "the shader {name} parses: {}",
            error.emit_to_string(&checked)
        )
    });
    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    );
    if let Err(error) = validator.validate(&module) {
        panic!("the shader {name} validates: {error:?}");
    }
}

const ABI: &str = "src/program/wgsl/abi.wgsl";

struct Record {
    name: String,
    fields: Vec<(String, String)>,
    size: usize,
    align: usize,
}

fn records() -> Vec<Record> {
    println!("cargo:rerun-if-changed={ABI}");
    let source =
        std::fs::read_to_string(ABI).unwrap_or_else(|error| panic!("{ABI} reads: {error}"));
    let mut records: Vec<Record> = Vec::new();
    let mut current: Option<(String, Vec<(String, String)>)> = None;
    for line in source.lines() {
        let line = line.trim();
        if let Some(name) = line
            .strip_prefix("struct ")
            .and_then(|held| held.strip_suffix(" {"))
        {
            assert!(
                current.is_none(),
                "the struct {name} opens inside another struct"
            );
            current = Some((name.to_owned(), Vec::new()));
            continue;
        }
        if line == "};" {
            let (name, fields) = current
                .take()
                .unwrap_or_else(|| panic!("a struct closes where no struct opens"));
            let (size, align) = layout(&name, &fields, &records);
            records.push(Record {
                name,
                fields,
                size,
                align,
            });
            continue;
        }
        if let Some((_, fields)) = current.as_mut() {
            let (name, kind) = line
                .strip_suffix(',')
                .and_then(|held| held.split_once(':'))
                .unwrap_or_else(|| panic!("the field {line} writes no type"));
            fields.push((name.trim().to_owned(), kind.trim().to_owned()));
        }
    }
    assert!(
        !records.is_empty(),
        "{ABI} declares the records its shaders read"
    );
    records
}

fn kind(kind: &str, records: &[Record]) -> (usize, usize, String) {
    match kind {
        "f32" => (4, 4, "f32".to_owned()),
        "u32" => (4, 4, "u32".to_owned()),
        "vec4<f32>" => (16, 16, "Fvec4".to_owned()),
        "vec4<u32>" => (16, 16, "Uvec4".to_owned()),
        held => {
            let record = records
                .iter()
                .find(|record| record.name == held)
                .unwrap_or_else(|| panic!("the record {held} declares its layout before its use"));
            (record.size, record.align, format!("{held}Record"))
        }
    }
}

fn layout(name: &str, fields: &[(String, String)], records: &[Record]) -> (usize, usize) {
    let mut offset = 0usize;
    let mut align = 1;
    for (_, held) in fields {
        let (size, field_align, _) = kind(held, records);
        offset = offset.next_multiple_of(field_align);
        offset += size;
        align = align.max(field_align);
    }
    assert!(
        align.is_power_of_two(),
        "the record {name} holds no alignment"
    );
    (offset.next_multiple_of(align), align)
}

fn generate(out: &str) {
    let records = records();
    let mut generated = String::new();
    for record in &records {
        generated.push_str(
            "#[repr(C)]\n#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]\n",
        );
        writeln!(generated, "pub struct {}Record {{", record.name).unwrap();
        let mut offset = 0usize;
        let mut pads = record
            .fields
            .iter()
            .filter(|(name, _)| name.starts_with("pad"))
            .count();
        for (name, held) in &record.fields {
            let (size, align, rust_kind) = kind(held, &records);
            let at = offset.next_multiple_of(align);
            while offset < at {
                writeln!(generated, "    pub pad{pads}: u32,").unwrap();
                pads += 1;
                offset += 4;
            }
            writeln!(generated, "    pub {name}: {rust_kind},").unwrap();
            offset += size;
        }
        while offset < record.size {
            writeln!(generated, "    pub pad{pads}: u32,").unwrap();
            pads += 1;
            offset += 4;
        }
        assert_eq!(
            offset, record.size,
            "the record {} spans its shader layout",
            record.name
        );
        generated.push_str("}\n\n");
        writeln!(
            generated,
            "const _: () = assert!(\n    size_of::<{}Record>() == {},\n    \"the {} record keeps the layout its shader reads\",\n);\n",
            record.name, record.size, record.name
        )
        .unwrap();
    }
    std::fs::write(format!("{out}/records.rs"), generated)
        .unwrap_or_else(|error| panic!("records.rs writes: {error}"));
}
