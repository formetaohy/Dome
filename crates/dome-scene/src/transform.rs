use crate::field::{Axis, array_toml, euler, finite, with_axis};
use crate::field_schema::{FieldMetadata, FieldRange, FieldType, VectorSize};
use crate::object::{ObjectFields, ObjectSpec};
use crate::value::Value;
use dome_math::{Quat, Transform, Vec3};
use dome_toml::{Toml, floats};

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
    let translation = Vec3::from_array(floats::<3>(
        fields.take("translation")?,
        &format!("the translation of {what}"),
    )?);
    let [x, y, z, w] = floats(fields.take("rotation")?, &format!("the rotation of {what}"))?;
    let scale = Vec3::from_array(floats::<3>(
        fields.take("scale")?,
        &format!("the scale of {what}"),
    )?);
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
