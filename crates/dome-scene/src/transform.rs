use crate::field::{Axis, array_toml, euler, finite, with_axis};
use crate::field_schema::{FieldMetadata, FieldRange, FieldType, VectorSize};
use crate::object::{ObjectFields, ObjectSpec};
use crate::value::Value;
use dome_math::{Quat, Transform, Vec3};
use dome_toml::Toml;

static FIELDS: [FieldMetadata<'static>; 3] = [
    FieldMetadata {
        name: "translation",
        kind: FieldType::Vector(VectorSize::Three),
        range: Some(FieldRange::finite()),
        domain: None,
        references: &[],
        allow_empty: false,
    },
    FieldMetadata {
        name: "rotation",
        kind: FieldType::Vector(VectorSize::Four),
        range: Some(FieldRange::finite()),
        domain: None,
        references: &[],
        allow_empty: false,
    },
    FieldMetadata {
        name: "scale",
        kind: FieldType::Vector(VectorSize::Three),
        range: Some(FieldRange::finite()),
        domain: None,
        references: &[],
        allow_empty: false,
    },
];
static REQUIRED: [&str; 3] = ["translation", "rotation", "scale"];

pub fn defaults() -> Toml {
    Toml::object([
        ("translation", array_toml([0.0, 0.0, 0.0])),
        ("rotation", array_toml([0.0, 0.0, 0.0, 1.0])),
        ("scale", array_toml([1.0, 1.0, 1.0])),
    ])
}

static SPEC: ObjectSpec = ObjectSpec {
    fields: &FIELDS,
    required: &REQUIRED,
    defaults,
    domains: &[],
    format: None,
    one_of: &[],
    objects: &[],
    scene_section: None,
};

pub(crate) fn spec() -> &'static ObjectSpec {
    &SPEC
}

pub fn write(
    transform: &mut Transform,
    field: &str,
    axis: Option<Axis>,
    value: &Value,
) -> Result<(), String> {
    match field {
        "translation" => {
            let translation = with_axis(transform.translation, axis, value, "the translation")?;
            finite(translation, "the translation")?;
            transform.translation = translation;
        }
        "rotation" => {
            let angles = with_axis(euler(transform.rotation), axis, value, "the rotation")?;
            if !angles.x.is_finite() || !angles.y.is_finite() || !angles.z.is_finite() {
                return Err(format!("the rotation holds {angles:?}"));
            }
            transform.rotation = Quat::from_yaw_pitch_roll(
                angles.x.to_radians(),
                angles.y.to_radians(),
                angles.z.to_radians(),
            );
        }
        "scale" => {
            let scale = with_axis(transform.scale, axis, value, "the scale")?;
            finite(scale, "the scale")?;
            if scale.x == 0.0 || scale.y == 0.0 || scale.z == 0.0 {
                return Err(format!("the scale {scale:?} collapses the transform"));
            }
            transform.scale = scale;
        }
        _ => return Err(format!("the transform holds no property {field}")),
    }
    Ok(())
}

pub fn parse(value: Toml, what: &str) -> Result<Transform, String> {
    let mut fields = ObjectFields::of(&SPEC, value, what)?;
    let translation = Vec3::from_array(fields.take_vector::<3>("translation")?);
    let [x, y, z, w] = fields.take_vector::<4>("rotation")?;
    let scale = Vec3::from_array(fields.take_vector::<3>("scale")?);
    fields.done()?;
    if scale.x == 0.0 || scale.y == 0.0 || scale.z == 0.0 {
        return Err(format!("{what} holds the scale {scale:?}"));
    }
    let rotation = Quat::new(x, y, z, w);
    if (rotation.dot(rotation) - 1.0).abs() >= 1e-3 {
        return Err(format!(
            "{what} holds the rotation {rotation:?} of length {}",
            rotation.dot(rotation).sqrt(),
        ));
    }
    Ok(Transform {
        translation,
        rotation,
        scale,
    })
}

pub fn validate(transform: &Transform) -> Result<(), String> {
    finite(transform.translation, "the translation")?;
    finite(transform.scale, "the scale")?;
    if transform.scale.x == 0.0 || transform.scale.y == 0.0 || transform.scale.z == 0.0 {
        return Err(format!(
            "the scale {:?} collapses the transform",
            transform.scale
        ));
    }
    if (transform.rotation.dot(transform.rotation) - 1.0).abs() > 1e-3 {
        return Err(format!(
            "the rotation {:?} spans no unit length",
            transform.rotation
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transform_spec_declares_its_whole_field_set() {
        let names = FIELDS.iter().map(|field| field.name).collect::<Vec<_>>();
        assert_eq!(names, ["translation", "rotation", "scale"]);
        assert_eq!(REQUIRED, names.as_slice());
        let defaults = defaults().object_fields("the transform defaults").unwrap();
        assert_eq!(
            defaults
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            names
        );
        for field in FIELDS.iter() {
            let value = defaults
                .iter()
                .find(|(name, _)| name == field.name)
                .expect("the transform defaults hold every field")
                .1
                .clone();
            crate::check_field_value(field, &value, &[], "the transform default").unwrap();
        }
    }

    #[test]
    fn transform_parse_reads_metadata_fields() {
        let empty = Toml::object(std::iter::empty::<(&str, Toml)>());
        assert_eq!(parse(empty, "the transform").unwrap(), Transform::IDENTITY);
        let text = "translation = [1, 2, 3]\nrotation = [0, 0, 0, 1]\nscale = [2, 2, 2]\n";
        let parsed = parse(Toml::parse(text, "the transform").unwrap(), "the transform").unwrap();
        assert_eq!(parsed.translation, Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(parsed.scale, Vec3::splat(2.0));
        let unknown =
            "translation = [0, 0, 0]\nrotation = [0, 0, 0, 1]\nscale = [1, 1, 1]\nextra = 1\n";
        let error = parse(
            Toml::parse(unknown, "the transform").unwrap(),
            "the transform",
        )
        .unwrap_err();
        assert!(error.contains("extra"), "{error}");
        let wrong = "translation = [0, 0]\nrotation = [0, 0, 0, 1]\nscale = [1, 1, 1]\n";
        let error = parse(
            Toml::parse(wrong, "the transform").unwrap(),
            "the transform",
        )
        .unwrap_err();
        assert!(error.contains("translation"), "{error}");
        let collapsed = "translation = [0, 0, 0]\nrotation = [0, 0, 0, 1]\nscale = [1, 0, 1]\n";
        let error = parse(
            Toml::parse(collapsed, "the transform").unwrap(),
            "the transform",
        )
        .unwrap_err();
        assert!(error.contains("scale"), "{error}");
        let stretched = "translation = [0, 0, 0]\nrotation = [0, 0, 0, 2]\nscale = [1, 1, 1]\n";
        let error = parse(
            Toml::parse(stretched, "the transform").unwrap(),
            "the transform",
        )
        .unwrap_err();
        assert!(error.contains("rotation"), "{error}");
    }
}
