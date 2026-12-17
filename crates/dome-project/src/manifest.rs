use dome_scene::{FieldMetadata, FieldType, ObjectFields, ObjectSpec};
use dome_schema::SchemaFragment;
use dome_toml::Toml;

pub const FORMAT: &str = "dome_project";

const fn text(name: &'static str) -> FieldMetadata<'static> {
    FieldMetadata {
        name,
        kind: FieldType::Text,
        range: None,
        domain: None,
        references: &[],
        allow_empty: false,
    }
}

const fn whole(name: &'static str, range: dome_scene::FieldRange) -> FieldMetadata<'static> {
    FieldMetadata {
        name,
        kind: FieldType::Whole,
        range: Some(range),
        domain: None,
        references: &[],
        allow_empty: false,
    }
}

static FIELDS: [FieldMetadata<'static>; 4] = [
    text("format"),
    text("name"),
    whole("script_instructions", dome_scene::FieldRange::positive()),
    whole("script_timeout_ms", dome_scene::FieldRange::positive()),
];
const REQUIRED: [&str; 2] = ["format", "name"];

fn no_defaults() -> Toml {
    Toml::object(std::iter::empty::<(&str, Toml)>())
}

static SPEC: ObjectSpec = ObjectSpec {
    fields: &FIELDS,
    required: &REQUIRED,
    defaults: no_defaults,
    domains: &[],
    format: Some(FORMAT),
    one_of: &[],
    objects: &[],
    scene_section: None,
};

pub fn schema() -> SchemaFragment {
    let value = dome_scene::format_object(
        SPEC.format
            .expect("the project root spec declares its format"),
        &SPEC,
        &[],
    );
    SchemaFragment::new("project", value, Vec::new())
}

#[derive(Debug)]
pub(crate) struct Manifest {
    pub(crate) name: String,
    pub(crate) script_instructions: Option<usize>,
    pub(crate) script_timeout_ms: Option<u64>,
}

impl Manifest {
    pub(crate) fn parse(text: &str, what: &str) -> Result<Self, String> {
        let mut fields = ObjectFields::of(&SPEC, dome_toml::Toml::parse(text, what)?, what)?;
        let format = fields.take_text("format")?;
        let expected = SPEC
            .format
            .expect("the project root spec declares its format");
        if format != expected {
            return Err(format!("{what} holds the format {format}"));
        }
        let name = fields.take_text("name")?;
        let script_instructions = fields
            .take_optional_whole("script_instructions")?
            .map(|value| {
                usize::try_from(value).map_err(|_| {
                    format!("{what} holds a script instruction budget beyond the machine")
                })
            })
            .transpose()?;
        let script_timeout_ms = fields.take_optional_whole("script_timeout_ms")?;
        fields.done()?;
        Ok(Self {
            name: String::from(name.trim()),
            script_instructions,
            script_timeout_ms,
        })
    }

    pub(crate) fn write(&self) -> String {
        let mut fields = vec![
            ("format", Toml::string(FORMAT)),
            ("name", Toml::string(self.name.as_str())),
        ];
        if let Some(instructions) = self.script_instructions {
            fields.push(("script_instructions", Toml::whole(instructions as u64)));
        }
        if let Some(timeout) = self.script_timeout_ms {
            fields.push(("script_timeout_ms", Toml::whole(timeout)));
        }
        Toml::object(fields).write()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_reads_required_fields_and_rejects_blank_names() {
        let held = Manifest::parse(
            "format = \"dome_project\"\nname = \"probe\"\n",
            "the manifest",
        )
        .expect("a complete manifest parses");
        assert_eq!(held.name, "probe");
        let error = Manifest::parse("format = \"dome_project\"\n", "the manifest")
            .expect_err("a manifest names no project");
        assert!(error.contains("name"), "{error}");
        let error = Manifest::parse(
            "format = \"dome_project\"\nname = \"   \"\n",
            "the manifest",
        )
        .expect_err("a blank name holds no project");
        assert!(error.contains("name"), "{error}");
        let error = Manifest::parse(
            "format = \"dome_other\"\nname = \"probe\"\n",
            "the manifest",
        )
        .expect_err("another format is rejected");
        assert!(error.contains("dome_other"), "{error}");
    }

    #[test]
    fn manifest_reads_the_optional_script_budgets() {
        let held = Manifest::parse(
            "format = \"dome_project\"\nname = \"probe\"\nscript_instructions = 512\nscript_timeout_ms = 25\n",
            "the manifest",
        )
        .expect("a budgeted manifest parses");
        assert_eq!(held.script_instructions, Some(512));
        assert_eq!(held.script_timeout_ms, Some(25));
        let written = held.write();
        let reparsed = Manifest::parse(&written, "the manifest").expect("the manifest roundtrips");
        assert_eq!(reparsed.script_instructions, Some(512));
        assert_eq!(reparsed.script_timeout_ms, Some(25));
        let error = Manifest::parse(
            "format = \"dome_project\"\nname = \"probe\"\nscript_instructions = 0\n",
            "the manifest",
        )
        .expect_err("a zero instruction budget is rejected");
        assert!(error.contains("script_instructions"), "{error}");
        let error = Manifest::parse(
            "format = \"dome_project\"\nname = \"probe\"\nscript_timeout_ms = 0\n",
            "the manifest",
        )
        .expect_err("a zero timeout budget is rejected");
        assert!(error.contains("script_timeout_ms"), "{error}");
    }
}
