use crate::registry::Registry;
use dome_toml::Toml;

fn strings(values: &[&str]) -> Toml {
    Toml::array(values.iter().map(|value| Toml::string(*value)).collect())
}

impl Registry {
    pub fn schema(&self) -> Toml {
        let mut components = self
            .registrations()
            .iter()
            .map(|registration| {
                let spec = registration.spec;
                (
                    spec.name,
                    Toml::object([
                        ("name", Toml::string(spec.name)),
                        ("required", Toml::boolean(spec.required)),
                        ("reach", Toml::string(spec.reach.name())),
                        ("fields", strings(spec.fields)),
                        ("runtime_fields", strings(spec.runtime_fields)),
                    ]),
                )
            })
            .collect::<Vec<_>>();
        components.sort_by_key(|(name, _)| *name);
        Toml::object([
            ("format", Toml::string("dome_schema")),
            ("scene", dome_scene::scene_schema()),
            (
                "components",
                Toml::array(components.into_iter().map(|(_, value)| value).collect()),
            ),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_lists_every_component_with_its_fields() {
        let registry = Registry::default();
        let document = registry.schema();
        let fields = document.object_fields("the schema").unwrap();
        let components = fields
            .into_iter()
            .find(|(name, _)| name == "components")
            .expect("the schema holds components")
            .1
            .array_items("the components")
            .unwrap();
        assert_eq!(components.len(), registry.components().len());
        let components = components
            .into_iter()
            .map(|component| component.object_fields("a component").unwrap())
            .collect::<Vec<_>>();
        let camera = components
            .into_iter()
            .find(|fields| {
                fields.iter().any(|(name, value)| {
                    name == "name"
                        && value.clone().string_value("the name").unwrap_or_default() == "camera"
                })
            })
            .expect("the schema holds the camera");
        let held = |key: &str| {
            camera
                .iter()
                .find(|(name, _)| name == key)
                .unwrap_or_else(|| panic!("the camera holds {key}"))
                .1
                .clone()
        };
        assert_eq!(
            held("fields").array_items("fields").unwrap().len(),
            3,
            "the camera lists its authored fields"
        );
        assert_eq!(
            held("runtime_fields")
                .array_items("runtime fields")
                .unwrap()
                .len(),
            3
        );
        assert_eq!(held("reach").string_value("reach").unwrap(), "none");
        assert!(!held("required").boolean_value("required").unwrap());
    }
}
