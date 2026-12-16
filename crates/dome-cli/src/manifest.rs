use dome_scene::{FieldMetadata, FieldType, ObjectFields, ObjectSpec, field_maps};
use dome_schema::SchemaFragment;
use dome_toml::Toml;

pub(crate) const FORMAT: &str = "dome_project";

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

static FIELDS: [FieldMetadata<'static>; 2] = [text("format"), text("name")];
const REQUIRED: [&str; 2] = ["format", "name"];

fn no_defaults() -> Toml {
    Toml::object(std::iter::empty::<(&str, Toml)>())
}

static SPEC: ObjectSpec = ObjectSpec {
    fields: &FIELDS,
    required: &REQUIRED,
    defaults: no_defaults,
    domains: &[],
};

fn strings(values: &[&str]) -> Toml {
    Toml::array(values.iter().map(|value| Toml::string(*value)).collect())
}

pub(crate) fn schema() -> SchemaFragment {
    let names = FIELDS.iter().map(|field| field.name).collect::<Vec<_>>();
    let mut format = vec![
        ("format", Toml::string(FORMAT)),
        ("fields", strings(&names)),
        ("required_fields", strings(&REQUIRED)),
        ("defaults", no_defaults()),
        ("objects", Toml::array(Vec::new())),
    ];
    format.extend(field_maps(FIELDS.iter().copied()));
    SchemaFragment::new("project", Toml::object(format), Vec::new())
}

#[derive(Debug)]
pub(crate) struct Manifest {
    pub(crate) name: String,
}

impl Manifest {
    pub(crate) fn parse(text: &str, what: &str) -> Result<Self, String> {
        let mut fields = ObjectFields::of(&SPEC, dome_toml::Toml::parse(text, what)?, what)?;
        let format = fields
            .take("format")?
            .string_value(&format!("the format of {what}"))?;
        if format != FORMAT {
            return Err(format!("{what} holds the format {format}"));
        }
        let name = fields
            .take("name")?
            .string_value(&format!("the name of {what}"))?;
        fields.done()?;
        Ok(Self {
            name: String::from(name.trim()),
        })
    }

    pub(crate) fn write(&self) -> String {
        Toml::object([
            ("format", Toml::string(FORMAT)),
            ("name", Toml::string(self.name.as_str())),
        ])
        .write()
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
}
