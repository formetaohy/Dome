use std::sync::LazyLock;

const ENCODE_STEPS: usize = 1 << 16;

pub(crate) fn decode(value: u8) -> f32 {
    static TABLE: LazyLock<[f32; 256]> = LazyLock::new(|| {
        let mut table = [0.0f32; 256];
        for (index, entry) in table.iter_mut().enumerate() {
            let value = index as f32 / 255.0;
            *entry = if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            };
        }
        table
    });
    TABLE[value as usize]
}

pub(crate) fn encode(value: f32) -> u8 {
    static TABLE: LazyLock<Vec<u8>> = LazyLock::new(|| {
        (0..ENCODE_STEPS)
            .map(|index| {
                let value = index as f32 / (ENCODE_STEPS - 1) as f32;
                let encoded = if value <= 0.003_130_8 {
                    value * 12.92
                } else {
                    1.055 * value.powf(1.0 / 2.4) - 0.055
                };
                (encoded * 255.0).round().clamp(0.0, 255.0) as u8
            })
            .collect()
    });
    let index = (value.clamp(0.0, 1.0) * (ENCODE_STEPS - 1) as f32).round() as usize;
    TABLE[index]
}
